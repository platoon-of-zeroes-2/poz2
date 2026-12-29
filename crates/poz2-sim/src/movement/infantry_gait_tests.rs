//! Milestone 85 gates: how men walk (BUG-483 to BUG-496), measured on four retail maps, and
//! that every squad finds its way home.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::match_play::match_metrics::{
    ai_with_terrain, homecoming_audit, march_audit_with, FlowCounts, FlowProbe,
};

/// The retail maps the walking is measured on, as in `poz2 movement-bench`.
const WALKED_MAPS: [&str; 4] = [
    "(2-4)_langres/langres",
    "2p_crossing_in_the_woods",
    "4p_minsk_pocket_frontline",
    "8p_coh2_thesteppes_frontline",
];

pub(crate) fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

pub(crate) fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 85,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 50_000.0;
        p.resources.munitions = 5_000.0;
        p.resources.fuel = 5_000.0;
        p.popcap_max = 500;
    }
    w.step();
    w
}

/// Retail map `query` with every seat of both teams taken by `army`.
pub(crate) fn live_world(
    lv: &combat::veterancy_and_ballistics_tests::Live,
    query: &str,
    seed: u64,
    army: impl Fn(usize) -> Faction,
) -> SimWorld {
    let map = ScenarioMap::load_from_vfs(&lv.vfs, query).expect(query);
    let starts = map.team_starting_positions();
    let side = starts[0].len().min(starts[1].len()).clamp(1, 4);
    let players = (0..2 * side)
        .map(|i| (u8::from(i >= side), army(i)))
        .collect();
    let mut w = SimWorld::from_map_with_setup(map, lv.db.clone(), &MatchSetup { seed, players });
    w.enrich_world_buildings_from_vfs(&lv.vfs);
    w.bake_house_nav();
    w
}

/// A squad of `role` standing at `at`, looking along `yaw`, its men in their places.
pub(crate) fn stand(
    w: &mut SimWorld,
    pid: PlayerId,
    role: SquadRole,
    at: (f32, f32),
    yaw: f32,
) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawn");
    set_down(w, id, at, yaw);
    id
}

pub(crate) fn set_down(w: &mut SimWorld, id: SquadId, at: (f32, f32), yaw: f32) {
    gameplay_tests::place(w, id, at.0, at.1);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
    sq.facing_yaw = yaw;
    sq.turret_yaw = yaw;
}

pub(crate) fn men(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect()
}

pub(crate) fn gap(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).phypot(a.1 - b.1)
}

pub(crate) fn go(w: &mut SimWorld, id: SquadId, x: f32, z: f32, facing: Option<f32>) {
    let owner = w.squads[&id].owner;
    let order = SimCommand::Move {
        squad_id: id,
        x,
        z,
        facing,
    };
    w.apply_commands(owner, &[order]);
}

/// Step until `id` stands still (its men too) or `limit` ticks are over, handing every
/// tick's positions of its men, before and after, to `see`.
fn follow(
    w: &mut SimWorld,
    id: SquadId,
    limit: usize,
    mut see: impl FnMut(&SimWorld, &[(f32, f32)], &[(f32, f32)]),
) -> usize {
    let mut still = 0;
    for t in 0..limit {
        let was = men(w, id);
        w.step();
        let now = men(w, id);
        see(w, &was, &now);
        let moved = was.iter().zip(&now).any(|(a, b)| gap(*a, *b) > 0.01);
        still = if moved || w.squads[&id].target_pos.is_some() {
            0
        } else {
            still + 1
        };
        if still > 16 {
            return t + 1 - still;
        }
    }
    limit
}

// ---- how smoothly the men walk ---------------------------------------------------------------

/// `got` counts of `what`, against the most the milestone lets through.
fn at_most(map: &str, what: &str, got: f32, most: f32) {
    assert!(got <= most, "{map}: {what} {got:.3}, at most {most}");
}

/// Everything a player sees as jerky walking, per 1000 man-ticks. Before Milestone 85 the
/// marches showed, all four maps together: jerk 0.27, turning back 1.8, swerves 7.0, surges
/// 11.5, sprints 46, 35 men put elsewhere in one tick.
fn assert_smooth(map: &str, f: &FlowCounts, slack: f32) {
    eprintln!("{}", f.line(map));
    at_most(map, "jerk", f.jerk(), 0.15 * slack);
    at_most(map, "reversals", f.per_1000_walk(f.reversals), 0.6 * slack);
    at_most(map, "swerves", f.per_1000_walk(f.swerves), 0.9 * slack);
    at_most(map, "surges", f.per_1000_walk(f.surges), 0.25 * slack);
    at_most(map, "sprints", f.per_1000_walk(f.spikes), 5.0 * slack);
    at_most(
        map,
        "one-tick halts",
        f.per_1000_walk(f.micro_halts),
        0.5 * slack,
    );
    at_most(
        map,
        "men in one spot",
        f.per_1000_settled(f.stacked),
        1.5 * slack,
    );
    assert_eq!(f.warps, 0, "{map}: men put elsewhere in one tick");
    assert_eq!(f.strays, 0, "{map}: men who joined far from their squad");
    assert_eq!(f.centre_reversals, 0, "{map}: squads turning back unasked");
}

fn marches_are_smooth(query: &str) {
    marches_are_smooth_with(query, false);
}

fn marches_are_smooth_with(query: &str, auto_vault: bool) {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut w = live_world(&lv, query, 42, |i| {
        [Faction::Soviet, Faction::Wehrmacht][usize::from(i >= 4) ^ (i % 2)]
    });
    if auto_vault {
        w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    }
    // BUG-562: no man's place is dragged away from where his squad was sent.
    let (mut hops, mut farthest) = (0, 0.0f32);
    let r = march_audit_with(&mut w, 3200, 0, &mut |w| {
        for sq in w.squads.values() {
            hops += u32::from(w.is_vaulting(sq.id));
            let places = sq.slot_goal_offsets.iter().take(sq.models as usize);
            farthest = places.map(|o| o.0.phypot(o.1)).fold(farthest, f32::max);
        }
    });
    assert!(r.orders >= 30, "{query}: only {} orders walked", r.orders);
    assert_eq!(r.bounced, 0, "{query}: squads running on the spot");
    assert_eq!(hops > 100, auto_vault, "{query}: {hops} ticks over walls");
    assert!(farthest < 9.0, "{query}: a place {farthest:.1} m off");
    assert_smooth(query, &r.flow, 1.0);
}

#[test]
fn live_m85_marches_are_smooth_on_langres() {
    marches_are_smooth(WALKED_MAPS[0]);
}

#[test]
fn live_m85_marches_are_smooth_on_crossing_in_the_woods() {
    marches_are_smooth(WALKED_MAPS[1]);
}

#[test]
fn live_m85_marches_are_smooth_on_minsk_pocket() {
    marches_are_smooth(WALKED_MAPS[2]);
}

#[test]
fn live_m85_marches_are_smooth_on_the_steppes() {
    marches_are_smooth(WALKED_MAPS[3]);
}

/// The same under fire: two AIs fight for three minutes. Retreats, cover, reinforcements,
/// wrecks and foxholes all shove men about.
#[test]
fn live_m85_men_walk_smoothly_in_a_fight() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut w = live_world(&lv, WALKED_MAPS[0], 7, |i| {
        [Faction::Soviet, Faction::British][i.min(1)]
    });
    w.continue_after_victory = true;
    let mut ais: Vec<TacticalAiController> = (0..2u8)
        .map(|i| ai_with_terrain(TacticalAiController::new_with_level(i, 10), &w))
        .collect();
    let mut probe = FlowProbe::default();
    for _ in 0..1440 {
        for (i, ai) in ais.iter_mut().enumerate() {
            let orders = ai.decide(&w.observe(i as PlayerId));
            w.apply_commands(i as PlayerId, &orders);
        }
        w.step();
        probe.on_tick(&w);
    }
    assert!(probe.counts.walk_ticks > 10_000, "nobody walked");
    // Orders come thick and fast here: twice what a march shows.
    assert_smooth("Langres under fire", &probe.counts, 2.0);
}

/// A gun crew told to move holds its places while it packs up, and gives them away once it
/// walks: another squad sent to the same cover is not seated on men who are still there.
#[test]
fn a_crew_packing_up_keeps_its_places_until_it_walks() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let id = stand(&mut w, 0, SquadRole::MachineGun, (0.0, -20.0), 0.0);
    steps(&mut w, 60);
    assert!(
        w.m79.seats.contains_key(&id),
        "a crew that stands has places"
    );
    go(&mut w, id, 0.0, 20.0, None);
    let (mut packing, mut walking) = (0, 0);
    for _ in 0..200 {
        w.step();
        let sq = &w.squads[&id];
        if sq.packup_timer_secs > 0.0 {
            packing += 1;
            assert!(
                w.m79.seats.contains_key(&id),
                "its places are given away early"
            );
        } else if packing > 0 && sq.cur_speed > 0.0 {
            walking += 1;
            if walking > 2 {
                break;
            }
        }
    }
    assert!(
        packing > 2 && walking > 2,
        "{packing} ticks packing, {walking} walking"
    );
    assert!(
        !w.m79.seats.contains_key(&id),
        "a crew that left holds no places"
    );
}

// ---- BUG-483 ---------------------------------------------------------------------------------

/// A gun crew walks to its places round the gun; it is not put there.
#[test]
fn bug483_a_gun_crew_walks_to_its_places() {
    for role in [SquadRole::MachineGun, SquadRole::Mortar, SquadRole::AtGun] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let id = stand(&mut w, 0, role, (0.0, -20.0), 0.0);
        steps(&mut w, 40);
        let stride = w.squads[&id].speed * SIM_DT;
        for (x, z, yaw) in [(12.0, 0.0, 1.5), (12.0, 0.0, -1.5), (-6.0, -8.0, 0.0)] {
            go(&mut w, id, x, z, Some(yaw));
            follow(&mut w, id, 400, |_, was, now| {
                for (a, b) in was.iter().zip(now) {
                    let s = gap(*a, *b);
                    assert!(
                        s <= stride * movement::infantry_gait::RUN_STRIDES + 0.05,
                        "{role:?}: a man covers {s:.2} m in one tick"
                    );
                }
            });
        }
    }
}

// ---- BUG-485 ---------------------------------------------------------------------------------

/// A man whose slot lies straight behind a long wall stops at it; one whose slot lies behind
/// and to the side slides along it that way and never back.
#[test]
fn bug485_a_man_at_a_wall_does_not_hop_to_and_fro() {
    let wall = |_x: f32, z: f32| (4.0..5.0).contains(&z);
    let walk = |slot: (f32, f32)| {
        let (mut at, mut last, mut turns) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32), 0);
        for _ in 0..80 {
            let (dx, dz) = (slot.0 - at.0, slot.1 - at.1);
            let d = dx.phypot(dz);
            let s = 0.375f32.min(d);
            let to = (at.0 + dx / d * s, at.1 + dz / d * s);
            let next = formation::soldier_step(at, to, last, &wall).unwrap_or(at);
            let step = (next.0 - at.0, next.1 - at.1);
            turns += i32::from(step.0 * last.0 < -1e-4);
            (at, last) = (next, step);
        }
        (at, turns)
    };
    let (at, turns) = walk((0.0, 9.0));
    assert_eq!(turns, 0, "straight behind the wall: to and fro");
    assert!(at.0.abs() < 0.6 && at.1 < 4.0, "stands at the wall: {at:?}");
    let (at, turns) = walk((12.0, 9.0));
    assert_eq!(turns, 0, "behind and beside: to and fro");
    assert!(at.0 > 9.0, "slides along: {at:?}");
}

/// A squad that has begun to pass a unit on one side keeps to it while its line swings a
/// little across the unit, and changes sides when the unit is well over on that side.
#[test]
fn bug485_a_squad_keeps_to_the_side_it_passes_on() {
    let heading = |x: f32, veer: f32| {
        let ahead = formation::SteerObstacle {
            id: 9,
            x,
            z: 3.5,
            radius: 1.5,
        };
        // Walking along +z, its right hand is +x.
        let ((right, _), veer) =
            formation::sidestep_dir(1, (0.0, 0.0), 1.5, (0.0, 1.0), 10.0, &[ahead], veer);
        (right, veer)
    };
    let (right, veer) = heading(0.2, 0.0);
    assert!(
        right > 0.1 && veer == 1.0,
        "passes a unit dead ahead on the right"
    );
    let (right, veer) = heading(0.6, veer);
    assert!(right > 0.1 && veer == 1.0, "and stays there: {right}");
    let (right, veer) = heading(1.5, veer);
    assert!(
        right < -0.1 && veer == -1.0,
        "goes left of one on its right"
    );
    let (right, _) = heading(0.0, veer);
    assert!(right < -0.1, "and stays there: {right}");
    assert_eq!(heading(8.0, 1.0), (0.0, 0.0), "nobody in the way, no side");
}

// ---- BUG-486, BUG-490, BUG-495, BUG-496 --------------------------------------------------------

/// Two walls of closed ground with a gate in between, `gate` metres wide.
fn gate_world(gate: f32) -> SimWorld {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (ix, iz) = w.nav.cell_at(0.1, 0.1);
    let cell = w.nav.cell_center(ix + 1, iz).0 - w.nav.cell_center(ix, iz).0;
    let mut x = -60.0;
    while x <= 60.0 {
        if f32::abs(x) > gate * 0.5 + cell * 0.5 {
            w.nav.set_obstacle_disc(x, 0.0, cell * 0.75, true);
        }
        x += cell * 0.5;
    }
    w
}

/// How a rifle squad got from one place to another.
struct Passage {
    /// Man-ticks more than six metres from the middle of the squad.
    lost: usize,
    /// Man-ticks at a run.
    ran: usize,
    /// Ticks between the first and the last man past the line z = 2.
    apart: usize,
    /// How much farther than the straight way the worst of them walked (m).
    detour: f32,
    took: usize,
}

fn march_through(w: &mut SimWorld, from: (f32, f32), to: (f32, f32)) -> Passage {
    let id = stand(w, 0, SquadRole::LineInfantry, from, 0.0);
    steps(w, 8);
    go(w, id, to.0, to.1, None);
    let stride = w.squads[&id].speed * SIM_DT;
    let n = men(w, id).len();
    let (mut lost, mut ran, mut t) = (0, 0, 0);
    let mut through: Vec<Option<usize>> = vec![None; n];
    let mut path = vec![0.0f32; n];
    let took = follow(w, id, 480, |w, was, now| {
        t += 1;
        let sq = &w.squads[&id];
        for (i, (a, b)) in was.iter().zip(now).enumerate() {
            lost += usize::from(gap(*b, (sq.x, sq.z)) > 6.0);
            ran += usize::from(gap(*a, *b) > 1.3 * stride);
            path[i] += gap(*a, *b);
            if b.1 > 2.0 {
                through[i].get_or_insert(t);
            }
        }
    });
    let sq = &w.squads[&id];
    assert!(gap((sq.x, sq.z), to) < 2.0, "the squad is through");
    assert!(men(w, id).iter().all(|m| m.1 > 10.0), "and all its men");
    let at: Vec<usize> = through.iter().map(|t| t.expect("through")).collect();
    Passage {
        lost,
        ran,
        apart: at.iter().max().unwrap() - at.iter().min().unwrap(),
        detour: path.iter().fold(0.0f32, |a, b| a.max(*b)) - gap(from, to),
        took,
    }
}

/// A squad closes to a file before a narrow gate, goes through it together and opens out
/// again. Its outer men used to follow the wrong side of the wall to its end.
#[test]
fn bug486_a_squad_files_through_a_gate() {
    let mut w = gate_world(3.0);
    let p = march_through(&mut w, (0.0, -24.0), (0.0, 24.0));
    assert_eq!(p.lost, 0, "man-ticks more than 6 m from the squad");
    assert!(p.ran < 24, "{} man-ticks at a run", p.ran);
    assert!(
        p.apart <= 10,
        "the last man is {} ticks behind the first",
        p.apart
    );
    assert!(p.detour < 5.0, "one man walked {:.1} m more", p.detour);
    assert!(p.took < 170, "took {} ticks", p.took);
}

/// The same where hedges line the way to the gate: a man whose own lane is open, but on the
/// far side of the hedge from his squad, walked down it to its dead end and had 18 m to run.
#[test]
fn bug486_no_man_walks_down_the_wrong_side_of_a_hedge() {
    let gate = 3.0;
    let mut w = gate_world(gate);
    let (ix, iz) = w.nav.cell_at(0.1, 0.1);
    let cell = w.nav.cell_center(ix + 1, iz).0 - w.nav.cell_center(ix, iz).0;
    let mut z = 0.0;
    while z < 12.0 {
        for side in [-1.0f32, 1.0] {
            let x = side * (gate * 0.5 + cell * 0.5 + 0.1);
            w.nav.set_obstacle_disc(x, -z, cell * 0.3, true);
        }
        z += cell * 0.5;
    }
    let p = march_through(&mut w, (0.0, -30.0), (0.0, 24.0));
    assert_eq!(p.lost, 0, "man-ticks more than 6 m from the squad");
    assert!(p.ran < 30, "{} man-ticks at a run", p.ran);
    assert!(p.detour < 7.0, "one man walked {:.1} m more", p.detour);
}

/// The middle of a squad goes along the face of what stops it, not to and fro before it.
#[test]
fn bug490_a_squad_goes_straight_along_an_obstacle() {
    let mut w = gate_world(0.0);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (-50.0, -3.0), 1.57);
    let mut sq = w.squads[&id].clone();
    let to = (40.0f32, 30.0f32);
    let mut sideways = 0.0;
    for _ in 0..200 {
        let (dx, dz) = (to.0 - sq.x, to.1 - sq.z);
        let d = dx.phypot(dz);
        let (fx, fz) = (dx / d, dz / d);
        let was = (sq.x, sq.z);
        let next = (sq.x + fx * 0.375, sq.z + fz * 0.375);
        try_slide_commit(&mut sq, &w.nav, &[], next.0, next.1, to.0, to.1, fx, fz);
        sideways += (sq.z - was.1).abs();
    }
    // It was 45 m.
    assert!(sideways < 8.0, "{sideways:.1} m to and fro");
    assert!(sq.x > 10.0, "and it gets along: {:.1}", sq.x);
}

#[test]
fn bug495_a_squads_middle_passes_where_its_men_do() {
    let pair = |gap: f32| {
        [
            (0.0f32, 0.0f32, 2.6f32),
            (5.2 + gap, 0.0, 2.6),
            (40.0, 0.0, 2.6),
        ]
    };
    // Wide apart: nothing changes. 2.2 m: both give way enough for a middle line.
    assert_eq!(movement::infantry_gait::centre_discs(&pair(4.0)), pair(4.0).to_vec());
    let near = movement::infantry_gait::centre_discs(&pair(2.2));
    let room = |d: &[(f32, f32, f32)]| {
        (d[1].0 - d[0].0) - d[0].2 - d[1].2 - 2.0 * STRUCTURE_INFANTRY_CLEARANCE
    };
    assert!(room(&pair(2.2)) < 0.0 && room(&near) > 0.4, "{near:?}");
    assert_eq!(near[2], pair(2.2)[2], "the third is nowhere near");
    assert!(movement::infantry_gait::shut_gaps(&pair(2.2)).is_empty());
    // 0.9 m: no way through, for the planner either.
    let shut = pair(0.9);
    assert_eq!(movement::infantry_gait::centre_discs(&shut), shut.to_vec());
    assert_eq!(movement::infantry_gait::shut_gaps(&shut).len(), 1);

    // Two bunkers 0.9 m apart as they stand on Minsk Pocket: a diagonal of cells between them
    // is open.
    let mut nav = NavGrid::from_map(&gameplay_tests::test_map(false));
    let discs = [(1.228f32, -1.665f32, 2.6f32), (4.332, 3.6, 2.6)];
    for (x, z, r) in discs {
        nav.set_obstacle_disc(x, z, r, true);
    }
    // Closed ground on both sides of the pair, so that the gap is the only way.
    let (ux, uz) = (0.5079, 0.8614);
    for k in 1..90 {
        let far = k as f32 * 2.0;
        nav.set_obstacle_disc(1.228 - ux * far, -1.665 - uz * far, 2.6, true);
        nav.set_obstacle_disc(4.332 + ux * far, 3.6 + uz * far, 2.6, true);
    }
    let through = |nav: &NavGrid| {
        nav.reach_from_for(-14.0, 11.0, NavAgent::Infantry)
            .contains(20.0, -9.0)
    };
    assert!(through(&nav), "the grid sees a way between the two");
    nav.set_foot_gaps(&movement::infantry_gait::shut_gaps(&discs));
    assert!(!through(&nav), "and the planner knows there is none");
    nav.set_foot_gaps(&[]);
    assert!(through(&nav));
}

/// Send a rifle squad of `player` home from `from`; the seconds it takes, if it gets there.
pub(crate) fn homeward(w: &mut SimWorld, player: PlayerId, from: (f32, f32)) -> Option<f32> {
    let hq = (
        w.players[player as usize].hq_x,
        w.players[player as usize].hq_z,
    );
    w.players[player as usize].resources.manpower = 5_000.0;
    let id = stand(w, player, SquadRole::LineInfantry, from, 0.0);
    w.apply_commands(player, &[SimCommand::Retreat { squad_id: id }]);
    for t in 0..480 {
        w.step();
        let sq = &w.squads[&id];
        if !sq.retreating {
            let home = gap((sq.x, sq.z), hq) < 32.0;
            return home.then_some(t as f32 * SIM_DT);
        }
    }
    None
}

/// The pocket M84b left open: between two pillboxes of a British base on The Steppes, 2.2 m
/// apart, a retreating squad ran on the spot until its retreat was called off. And its
/// opposite, two of Minsk Pocket 0.9 m apart, which it must go round.
#[test]
fn live_bug495_squads_get_home_past_two_pillboxes() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut w = live_world(&lv, "8p_coh2_thesteppes_frontline", 84, |_| {
        Faction::British
    });
    w.squads.clear();
    w.step();
    let near = |w: &SimWorld, at: (f32, f32)| {
        let n = |b: &&Building| b.kind == BuildingKind::BaseBunker && gap((b.x, b.z), at) < 6.0;
        w.buildings.iter().filter(n).count()
    };
    let at = (92.5, 146.2);
    let Some(pid) = (0..8u8).find(|&p| {
        let hq = &w.players[p as usize];
        gap((hq.hq_x, hq.hq_z), (116.6, 184.2)) < 5.0
    }) else {
        panic!("the south-east start of The Steppes moved");
    };
    assert!(near(&w, at) >= 2, "two pillboxes stand there");
    let took = homeward(&mut w, pid, at).expect("home between the pillboxes");
    assert!(took < 14.0, "{took:.1} s");

    let mut w = live_world(&lv, "4p_minsk_pocket_frontline", 42, |_| Faction::Okw);
    w.squads.clear();
    w.step();
    let took = homeward(&mut w, 0, (45.4, -128.3)).expect("home round the bunkers");
    assert!(took < 14.0, "{took:.1} s");
}

/// Spots beside a house or a base building, with a fence or a hedge on the other side, that
/// no retreating squad came out of.
#[test]
fn live_bug496_squads_squeeze_past_a_house_and_a_fence() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (map, pid, from, most) in [
        ("nexus.sgb", 1, (40.3, 130.2), 20.0),
        ("8p_whiteball_express", 3, (-168.1, 75.1), 24.0),
        (
            "8p_coh2_city_17_winter_battlefield",
            2,
            (-135.8, 182.6),
            20.0,
        ),
        ("4p_coh2_okariver_frontline", 1, (169.9, -217.3), 24.0),
    ] {
        let mut w = live_world(&lv, map, 42, |_| Faction::UsForces);
        w.squads.clear();
        w.step();
        // Whoever starts nearest: seats are dealt by map, not by number.
        let near = |p: &PlayerState| gap((p.hq_x, p.hq_z), from);
        let pid = w
            .players
            .iter()
            .enumerate()
            .min_by(|a, b| near(a.1).total_cmp(&near(b.1)))
            .map_or(pid, |p| p.0 as PlayerId);
        let took = homeward(&mut w, pid, from).unwrap_or_else(|| panic!("{map}: lost"));
        assert!(took < most, "{map}: {took:.1} s");
    }
}

/// From everywhere in and round their bases squads get home (a sample; the whole of all 44
/// ranked maps: `poz2 movement-bench --homecoming <army>`).
#[test]
fn live_m85_every_squad_gets_home() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (map, army) in [
        ("8p_coh2_thesteppes_frontline", Faction::British),
        ("4p_minsk_pocket_frontline", Faction::UsForces),
    ] {
        let mut w = live_world(&lv, map, 42, |_| army);
        for pid in 0..w.players.len() {
            let r = homecoming_audit(&mut w, pid as PlayerId, 23);
            assert!(r.tried >= 25, "{map}: {} squads", r.tried);
            assert_eq!((r.home, r.late), (r.tried, 0), "{map}: {:?}", r.cases);
        }
    }
}

// ---- BUG-487, BUG-492 --------------------------------------------------------------------------

/// The AI holds its guns with a move order onto the spot they stand on, every second. The
/// crew stays where it is, its men never far from the gun, and goes round once with a gun
/// that is told to look elsewhere. Beside a wall it used to run to and fro between the seats
/// of the order and those of the idle squad for as long as the order came.
#[test]
fn bug487_a_gun_told_to_stay_stays() {
    for (x, z) in [(60.0, 60.0), (5.0, 3.0), (0.0, 1.5)] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.map_mut().cover.objects.push(CoverObject {
            entity_id: 9001,
            destructible: true,
            x,
            z,
            tangent_x: 1.0,
            tangent_z: 0.0,
            normal_x: 0.0,
            normal_z: 1.0,
            half_len: 2.8,
            half_depth: 0.4,
            level: 2,
            crush_tier: CrushTier::Heavy,
            hp: 600.0,
            max_hp: 600.0,
            blocks_infantry: false,
            ..Default::default()
        });
        let id = stand(&mut w, 0, SquadRole::MachineGun, (0.0, 0.0), 0.4);
        go(&mut w, id, 0.0, 0.0, Some(0.4));
        steps(&mut w, 80);
        let at = (w.squads[&id].x, w.squads[&id].z);
        for turn in [0.0, 0.5, 1.2, 2.4, 3.1] {
            let mut walked = 0.0;
            for t in 0..160 {
                if t % 8 == 0 {
                    go(&mut w, id, at.0, at.1, Some(0.4 + turn));
                }
                let was = men(&w, id);
                w.step();
                if turn == 0.0 || t >= 60 {
                    walked += was
                        .iter()
                        .zip(&men(&w, id))
                        .map(|(a, b)| gap(*a, *b))
                        .sum::<f32>();
                }
            }
            let case = format!("wall at ({x}, {z}), turned by {turn}");
            assert!(
                walked < 0.5,
                "{case}: the crew trod {walked:.1} m on the spot"
            );
            let sq = &w.squads[&id];
            assert!(
                sq.setup_progress >= 0.99,
                "{case}: and the gun stands set up"
            );
            assert!(
                wrap_angle(sq.facing_yaw - 0.4 - turn).abs() < 0.3,
                "{case}: it looks there"
            );
            for m in men(&w, id) {
                let far = gap(m, at);
                assert!(
                    far <= movement::infantry_gait::CREW_REACH_M + 0.3,
                    "{case}: a man {far:.1} m away"
                );
                let (sin, cos) = sq.facing_yaw.psin_cos();
                let ahead = (m.0 - at.0) * sin + (m.1 - at.1) * cos;
                assert!(
                    x < 50.0 || turn == 0.5 || ahead < 1.5,
                    "{case}: a man {ahead:.1} m before the muzzle"
                );
            }
        }
    }
}

/// Ordered again and again onto ground it cannot get to, a squad that already stands at the
/// edge of it stays there.
#[test]
fn bug492_an_order_that_leads_nowhere_moves_nobody() {
    for role in [SquadRole::MachineGun, SquadRole::LineInfantry] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        for (x, z) in [(0.0, 12.0), (4.0, 12.0), (-4.0, 12.0), (0.0, 16.0)] {
            w.nav.set_obstacle_disc(x, z, 5.0, true);
        }
        let id = stand(&mut w, 0, role, (0.0, -6.0), 0.0);
        steps(&mut w, 8);
        go(&mut w, id, 0.0, 13.0, None);
        follow(&mut w, id, 200, |_, _, _| {});
        let mut walked = 0.0;
        for t in 0..120 {
            if t % 8 == 0 {
                go(&mut w, id, 0.0, 13.0, None);
            }
            let was = men(&w, id);
            w.step();
            walked += was
                .iter()
                .zip(&men(&w, id))
                .map(|(a, b)| gap(*a, *b))
                .sum::<f32>();
        }
        assert!(walked < 1.0, "{role:?}: {walked:.1} m to and fro");
    }
}

// ---- BUG-488 ---------------------------------------------------------------------------------

/// A man falls thirty metres from his squad: whoever takes his place joins the squad where it
/// stands, not there. A Conscript once joined 112 m away.
/// BUG-526: the middle of a squad keeps off a flag, and an attack-move only ended within
/// 1.2 m of its spot. Whoever attack-moved onto a flag had a squad that was never done:
/// queued orders waited for ever behind it.
#[test]
fn bug526_an_attack_move_onto_a_flag_ends() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let flag = w
        .points
        .iter()
        .map(|p| (p.x, p.z))
        .min_by(|a, b| gap(*a, (0.0, 0.0)).total_cmp(&gap(*b, (0.0, 0.0))))
        .expect("a point");
    for role in [SquadRole::LineInfantry, SquadRole::MachineGun] {
        let id = stand(&mut w, 0, role, (flag.0 - 20.0, flag.1 - 6.0), 0.0);
        let next = (flag.0 - 14.0, flag.1 + 16.0);
        let onto = SimCommand::AttackMove {
            squad_id: id,
            x: flag.0,
            z: flag.1,
        };
        let then = SimCommand::Queued(Box::new(SimCommand::Move {
            squad_id: id,
            x: next.0,
            z: next.1,
            facing: None,
        }));
        w.apply_commands(0, &[onto, then]);
        steps(&mut w, 8 * 12);
        let sq = &w.squads[&id];
        assert!(gap((sq.x, sq.z), flag) < 24.0, "{role:?} set out");
        steps(&mut w, 8 * 30);
        let sq = &w.squads[&id];
        assert!(
            gap((sq.x, sq.z), next) < 2.0 && sq.order == OrderKind::None,
            "{role:?} went on to its next order: at ({:.1}, {:.1}), {:?}",
            sq.x,
            sq.z,
            sq.order
        );
        w.squads.remove(&id);
    }
}

/// BUG-529: an attack on a squad that slips out of sight ended only with that squad's death.
/// The attackers stood for minutes where they had last seen it and shot at nobody else.
#[test]
fn bug529_an_attack_ends_where_its_target_was_last_seen() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (from, seen_at) = ((-46.0, -40.0), (-18.0, -40.0));
    for role in [SquadRole::LineInfantry, SquadRole::LightTank] {
        let east = std::f32::consts::FRAC_PI_2;
        let id = stand(&mut w, 0, role, from, east);
        let foe = stand(&mut w, 1, SquadRole::LineInfantry, seen_at, -east);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        steps(&mut w, 2);
        let attack = SimCommand::AttackSquad {
            squad_id: id,
            target_id: foe,
        };
        w.apply_commands(0, &[attack]);
        steps(&mut w, 2);
        let sq = &w.squads[&id];
        assert_eq!(sq.order, OrderKind::AttackSquad(foe), "{role:?} attacks");
        set_down(&mut w, foe, (88.0, 60.0), 0.0);
        assert!(!w.is_squad_visible_to_team(foe, 0), "it is gone");
        steps(&mut w, 8 * 25);
        let sq = &w.squads[&id];
        assert!(
            gap((sq.x, sq.z), seen_at) < 6.0,
            "{role:?} went to look: at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
        assert_eq!(
            (sq.order, sq.focus_target),
            (OrderKind::None, None),
            "{role:?}"
        );
        assert!(
            !SimWorld::squad_has_active_order(sq),
            "{role:?} is free again"
        );
        w.squads.remove(&id);
        w.squads.remove(&foe);
    }
}

/// BUG-530: an attack-moving squad stopped for good for an enemy in reach that its side does
/// not see, and beside a tank whose crew has left it: neither ever draws a shot.
#[test]
fn bug530_an_attack_move_passes_what_it_cannot_shoot_at() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (from, to) = ((-60.0, -40.0), (0.0, -40.0));
    let hidden = stand(&mut w, 1, SquadRole::Sniper, (-28.0, -16.0), 0.0);
    w.squads.get_mut(&hidden).unwrap().hold_fire = true;
    let wreck = stand(&mut w, 1, SquadRole::LightTank, (-30.0, -58.0), 0.0);
    w.squads.get_mut(&wreck).unwrap().abandoned_vehicle = true;
    steps(&mut w, 8);
    assert!(!w.is_squad_visible_to_team(hidden, 0), "in camouflage");
    let id = stand(&mut w, 0, SquadRole::LineInfantry, from, 0.0);
    let onward = SimCommand::AttackMove {
        squad_id: id,
        x: to.0,
        z: to.1,
    };
    w.apply_commands(0, &[onward]);
    steps(&mut w, 8 * 40);
    let sq = &w.squads[&id];
    assert!(
        gap((sq.x, sq.z), to) < 3.0 && sq.order == OrderKind::None,
        "it stopped at ({:.1}, {:.1}): {:?}",
        sq.x,
        sq.z,
        sq.order
    );
}

/// BUG-618: nor does a mortar stop for one inside its least range, or a rocket launcher, which
/// fires at nothing unless it is told to, for anybody: neither got under way again.
#[test]
fn bug618_an_attack_move_passes_what_its_weapon_does_not_fire_at() {
    for (role, stops_at) in [
        (SquadRole::Mortar, Some(70.0)),
        (SquadRole::RocketArtillery, None),
    ] {
        for away in [8.0f32, 70.0] {
            let mut w = world(Faction::Soviet, Faction::Wehrmacht);
            let from = (-60.0, -40.0);
            let foe = stand(
                &mut w,
                1,
                SquadRole::LineInfantry,
                (from.0, from.1 - away),
                0.0,
            );
            let beside = (from.0 - 20.0, from.1 - away);
            let scout = stand(&mut w, 0, SquadRole::Sniper, beside, 0.0);
            for quiet in [foe, scout] {
                w.squads.get_mut(&quiet).unwrap().hold_fire = true;
            }
            let id = stand(&mut w, 0, role, from, 0.0);
            steps(&mut w, 8);
            assert!(w.is_squad_visible_to_team(foe, 0), "{role:?} at {away} m");
            let onward = SimCommand::AttackMove {
                squad_id: id,
                x: from.0 + 50.0,
                z: from.1,
            };
            w.apply_commands(0, &[onward]);
            steps(&mut w, 8 * 12);
            let gone = gap((w.squads[&id].x, w.squads[&id].z), from);
            assert_eq!(
                gone < 3.0,
                stops_at == Some(away),
                "{role:?}, an enemy at {away} m: it went {gone:.1} m"
            );
        }
    }
}

/// BUG-618: but one with a machine gun stops where that fires, and one that holds its fire
/// stops for nobody.
#[test]
fn bug618_machine_guns_count_and_held_fire_does_not() {
    let arrives = |role: SquadRole, gun: Option<f32>, held: bool| {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let from = (-60.0, -40.0);
        let ahead = (from.0 + 20.0, from.1);
        let foe = stand(
            &mut w,
            1,
            SquadRole::LineInfantry,
            (ahead.0, ahead.1 - 9.0),
            0.0,
        );
        let id = stand(&mut w, 0, role, from, std::f32::consts::FRAC_PI_2);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        w.squads.get_mut(&foe).unwrap().model_hps.fill(9000.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.hold_fire = held;
        if let Some(range) = gun {
            let mut weapon = sq.weapon.clone();
            (weapon.range_far, weapon.is_mortar, weapon.is_cannon) = (range, false, false);
            sq.secondary_weapons = vec![crate::vehicles::vehicle_secondary_weapons::VehicleSecondaryWeapon {
                hardpoint: 2,
                mount: crate::vehicles::vehicle_secondary_weapons::SecondaryMount::Pintle,
                weapon_stem: String::new(),
                weapon,
                required_upgrade: None,
                cooldown_secs: 0.0,
                mag_remaining: 30,
                parent: None,
                laid_yaw: None,
            }];
        }
        steps(&mut w, 8);
        let onward = SimCommand::AttackMove {
            squad_id: id,
            x: from.0 + 50.0,
            z: from.1,
        };
        w.apply_commands(0, &[onward]);
        steps(&mut w, 8 * 14);
        gap((w.squads[&id].x, w.squads[&id].z), from) > 40.0
    };
    let rockets = SquadRole::RocketArtillery;
    assert!(arrives(rockets, None, false));
    assert!(
        !arrives(rockets, Some(35.0), false),
        "past its own machine gun's target"
    );
    assert!(arrives(rockets, Some(5.0), false), "out of the gun's reach");
    assert!(arrives(rockets, Some(35.0), true));
    assert!(!arrives(SquadRole::LineInfantry, None, false));
    assert!(arrives(SquadRole::LineInfantry, None, true));
}

/// BUG-618: a machine gun does not fire through smoke, whatever the weapon beside it can do.
#[test]
fn bug618_nobody_stops_for_an_enemy_behind_smoke() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let from = (-60.0, -40.0);
    let foe = stand(&mut w, 1, SquadRole::LineInfantry, (-36.0, -40.0), 0.0);
    let scout = stand(&mut w, 0, SquadRole::LineInfantry, (-36.0, -52.0), 0.0);
    let id = stand(&mut w, 0, SquadRole::RocketArtillery, from, 0.0);
    for quiet in [foe, scout] {
        w.squads.get_mut(&quiet).unwrap().hold_fire = true;
    }
    let sq = w.squads.get_mut(&id).unwrap();
    let mut weapon = sq.weapon.clone();
    (weapon.range_far, weapon.is_mortar, weapon.is_cannon) = (35.0, false, false);
    sq.secondary_weapons = vec![crate::vehicles::vehicle_secondary_weapons::VehicleSecondaryWeapon {
        hardpoint: 2,
        mount: crate::vehicles::vehicle_secondary_weapons::SecondaryMount::Pintle,
        weapon_stem: String::new(),
        weapon,
        required_upgrade: None,
        cooldown_secs: 0.0,
        mag_remaining: 30,
        parent: None,
        laid_yaw: None,
    }];
    sq.order = OrderKind::AttackMove { x: 0.0, z: -40.0 };
    steps(&mut w, 2);
    assert!(w.is_squad_visible_to_team(foe, 0));
    assert!(w.attack_move_holds().contains(&id));
    w.smoke_clouds.push(SmokeCloud {
        id: 99,
        x: -48.0,
        z: -40.0,
        radius: 4.0,
        remaining_secs: 60.0,
    });
    assert!(w.is_squad_visible_to_team(foe, 0));
    assert!(!w.attack_move_holds().contains(&id));
}

/// BUG-618: a squad with submachine guns walks at the infantry it meets on an attack-move. Told
/// to hold its fire it goes on to its spot at once, not to him first.
#[test]
fn bug618_who_is_told_to_hold_his_fire_takes_up_his_way() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (from, to) = ((-60.0, -40.0), (0.0, -40.0));
    let foe = stand(&mut w, 1, SquadRole::LineInfantry, (-40.0, -58.0), 0.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let shock = w.stats.soviet_shocks.clone();
    let id = w.spawn_blueprint(0, shock).expect("shock troops");
    set_down(&mut w, id, from, 0.0);
    steps(&mut w, 8);
    let onward = SimCommand::AttackMove {
        squad_id: id,
        x: to.0,
        z: to.1,
    };
    w.apply_commands(0, &[onward]);
    steps(&mut w, 8);
    let goal = |w: &SimWorld| w.squads[&id].waypoints.last().copied();
    assert!(
        goal(&w).is_some_and(|g| gap(g, (-40.0, -58.0)) < 4.0),
        "at him"
    );
    w.apply_commands(0, &[SimCommand::ToggleHoldFire { squad_id: id }]);
    steps(&mut w, 2);
    assert!(goal(&w).is_some_and(|g| gap(g, to) < 2.0), "{:?}", goal(&w));
}

/// BUG-619: who falls takes his own place in the marching wedge with him, not the last man's.
#[test]
fn bug619_the_others_keep_their_places_in_the_wedge() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (-60.0, -40.0), 0.0);
    let onward = SimCommand::Move {
        squad_id: id,
        x: 0.0,
        z: -40.0,
        facing: None,
    };
    w.apply_commands(0, &[onward]);
    steps(&mut w, 8 * 4);
    let sq = w.squads.get_mut(&id).unwrap();
    let n = sq.models as usize;
    assert!(n >= 5 && sq.march.wedge.len() == n && sq.gait.reach.len() == n);
    sq.gait.reach = (0..n).map(|i| i as f32 / n as f32).collect();
    let (places, reach) = (sq.march.wedge.clone(), sq.gait.reach.clone());
    kill_model_at(sq, 1);
    for i in 0..n - 1 {
        let was = if i < 1 { i } else { i + 1 };
        assert_eq!(sq.march.wedge[i], places[was], "man {i}");
        assert_eq!(sq.gait.reach[i], reach[was], "man {i}");
    }
}

/// BUG-531: a tank takes no flag. Ordered to, it stood there "capturing" until somebody gave
/// it another order, and whatever was queued behind the capture never came.
#[test]
fn bug531_a_tank_sent_to_take_a_flag_drives_there_and_is_done() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (flag, point) = {
        let p = &w.points[0];
        ((p.x, p.z), p.id)
    };
    let id = stand(
        &mut w,
        0,
        SquadRole::LightTank,
        (flag.0 - 24.0, flag.1),
        0.0,
    );
    let take = SimCommand::Capture {
        squad_id: id,
        point_id: point,
    };
    w.apply_commands(0, &[take]);
    let sq = &w.squads[&id];
    assert!(
        sq.target_pos.is_some() && sq.capturing_point.is_none(),
        "a drive"
    );
    steps(&mut w, 8 * 25);
    let sq = &w.squads[&id];
    assert!(gap((sq.x, sq.z), flag) < 8.0, "it drove to the flag");
    assert!(
        !SimWorld::squad_has_active_order(sq),
        "{:?}",
        sq.capturing_point
    );
}

/// BUG-532: a squad sent to take a flag was seated behind a wall beyond the capture circle:
/// its middle at the flag, all its men outside, and the flag never fell.
#[test]
fn bug532_who_takes_a_flag_stands_in_its_circle() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let (flag, point) = {
        let p = &w.points[0];
        ((p.x, p.z), p.id)
    };
    let mut id = stand(&mut w, 0, SquadRole::LineInfantry, flag, 0.0);
    if id % 2 == 1 {
        w.squads.remove(&id);
        id = stand(&mut w, 0, SquadRole::LineInfantry, flag, 0.0);
    }
    let spot = movement_rules::fan_out_slot(flag.0, flag.1, id, CAPTURE_FAN_RADIUS_M);
    let out = (
        (spot.0 - flag.0) / CAPTURE_FAN_RADIUS_M,
        (spot.1 - flag.1) / CAPTURE_FAN_RADIUS_M,
    );
    for (k, (at, half_len, level)) in [(6.6, 5.0, 2), (2.6, 0.3, 1)].into_iter().enumerate() {
        w.map_mut().cover.objects.push(poz2_map::CoverObject {
            entity_id: 900 + k as u32,
            x: spot.0 + out.0 * at,
            z: spot.1 + out.1 * at,
            tangent_x: out.1,
            tangent_z: -out.0,
            normal_x: out.0,
            normal_z: out.1,
            half_len,
            half_depth: 0.4,
            level,
            ..Default::default()
        });
    }
    let yaw = out.0.patan2(out.1);
    let seats = w.preview_formation(spot.0, spot.1, yaw, false, 4);
    assert!(
        seats
            .iter()
            .all(|s| gap((s.x, s.z), flag) > POINT_CAPTURE_RADIUS_M),
        "the wall draws everybody out of the circle: {:?}",
        seats
            .iter()
            .map(|s| (gap((s.x, s.z), flag), gap((s.x, s.z), spot), s.level))
            .collect::<Vec<_>>()
    );
    set_down(
        &mut w,
        id,
        (flag.0 - out.0 * 20.0, flag.1 - out.1 * 20.0),
        yaw,
    );
    let take = SimCommand::Capture {
        squad_id: id,
        point_id: point,
    };
    w.apply_commands(0, &[take]);
    steps(&mut w, 8 * 45);
    let p = &w.points[0];
    assert!(
        p.owner_team == Some(0) || p.capture_progress > 0.5,
        "nobody took it: {:?} {}",
        p.owner_team,
        p.capture_progress
    );
}

#[test]
fn bug488_replacements_join_their_squad() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let home = (w.players[0].hq_x, w.players[0].hq_z);
    let id = stand(
        &mut w,
        0,
        SquadRole::LineInfantry,
        (home.0 + 16.0, home.1),
        0.0,
    );
    steps(&mut w, 8);
    let sq = w.squads.get_mut(&id).unwrap();
    for i in [2, 3] {
        sq.slot_offsets[i] = (5.0 * i as f32, 28.0);
    }
    kill_model_at(sq, 3);
    kill_model_at(sq, 2);
    let left = w.squads[&id].models;
    for t in 0..400 {
        if t % 40 == 0 {
            w.apply_commands(0, &[SimCommand::Reinforce { squad_id: id }]);
        }
        w.step();
        let sq = &w.squads[&id];
        for (i, o) in sq.slot_offsets.iter().enumerate() {
            let far = o.0.phypot(o.1);
            assert!(
                far < 9.0,
                "tick {t}: place {i} lies {far:.0} m from the squad"
            );
        }
    }
    assert_eq!(w.squads[&id].models, left + 2, "both men joined");
}

// ---- BUG-489 ---------------------------------------------------------------------------------

/// The way to a spot in a fence goes to the fence, not through everything before it.
#[test]
fn live_bug489_the_way_to_a_fence_is_a_way() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut asked = 0;
    for query in WALKED_MAPS {
        let w = live_world(&lv, query, 42, |_| Faction::Soviet);
        let home = (w.players[0].hq_x, w.players[0].hq_z);
        let start = w.nav.find_path(home.0, home.1, 0.0, 0.0);
        let Some(&start) = start.first() else {
            continue;
        };
        for wall in w.nav.foot_walls().iter().step_by(9) {
            if wall.x.abs() > w.playable_width * 0.45 || wall.z.abs() > w.playable_height * 0.45 {
                continue;
            }
            let way = w.nav.find_path(start.0, start.1, wall.x, wall.z);
            asked += 1;
            let mut at = start;
            for (k, p) in way.iter().enumerate() {
                assert!(
                    way.len() > 1
                        || gap(start, *p) < 4.0
                        || w.nav.leg_clear_for(at, *p, NavAgent::Infantry),
                    "{query}: {start:?} to the fence at ({:.0}, {:.0}): leg {k} of {} runs through closed ground",
                    wall.x,
                    wall.z,
                    way.len()
                );
                at = *p;
            }
        }
    }
    assert!(asked > 100, "{asked} fences");
}

// ---- BUG-491 ---------------------------------------------------------------------------------

/// Men walk round a wreck: nobody through it, nobody lifted out of it, nobody marching on
/// the spot before it.
#[test]
fn bug491_a_squad_walks_round_a_wreck() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let wreck = w.next_fx_id;
    w.next_fx_id += 1;
    w.wrecks.push(TankWreck {
        id: wreck,
        faction: Faction::Wehrmacht,
        role: SquadRole::TankDestroyer,
        display_name: "Panther".into(),
        x: 0.0,
        z: 0.0,
        yaw: 0.8,
        retail_squad: "panther_squad_mp".into(),
    });
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -22.0), 0.0);
    steps(&mut w, 8);
    let stride = w.squads[&id].speed * SIM_DT;
    go(&mut w, id, 0.0, 22.0, None);
    let mut inside = 0;
    follow(&mut w, id, 500, |w, was, now| {
        for (a, b) in was.iter().zip(now) {
            let s = gap(*a, *b);
            assert!(
                s <= stride * movement::infantry_gait::RUN_STRIDES + 0.05,
                "moved {s:.2} m at once"
            );
        }
        let hulls = w.m84_wreck_hulls_near(0.0, 0.0, 30.0);
        assert!(!hulls.is_empty(), "the wreck stands");
        inside += now
            .iter()
            .filter(|m| hulls.iter().any(|h| h.clips(m.0, m.1, 0.0)))
            .count();
    });
    assert_eq!(inside, 0, "man-ticks in the wreck");
    assert!(
        men(&w, id).iter().all(|m| m.1 > 12.0),
        "all of them past it"
    );
}

// ---- BUG-493 ---------------------------------------------------------------------------------

/// Seats pulled back to the same last spot in front of a wall are spread out again.
#[test]
fn bug493_no_two_men_take_one_place() {
    let mut places = vec![(2.0f32, 1.0f32); 5];
    movement::infantry_gait::elbow_room(&mut places, 5, &|_, p| p.1 <= 1.0);
    for i in 0..places.len() {
        assert!(places[i].1 <= 1.0, "on open ground");
        for k in 0..i {
            let g = gap(places[i], places[k]);
            assert!(g > 0.65, "men {k} and {i} stand {g:.2} m apart");
        }
    }
    // Nowhere free: they stay together rather than in the wall.
    let mut boxed = vec![(0.0f32, 0.0f32); 2];
    movement::infantry_gait::elbow_room(&mut boxed, 2, &|_, _| false);
    assert_eq!(boxed, vec![(0.0, 0.0); 2]);
}

// ---- BUG-494 ---------------------------------------------------------------------------------

/// Engineers laying S-mines go along with the row they lay: their squad's middle used to
/// stay at the first square while they worked up to 21 m from it.
#[test]
fn bug494_mine_layers_move_along_their_field() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let id = stand(&mut w, 0, SquadRole::Pioneer, (0.0, 0.0), 0.0);
    w.players[0].resources.munitions = 5_000.0;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: id,
            kind: FieldDefenseKind::SMineField,
            x: 0.0,
            z: 8.0,
            yaw: 1.57,
        }],
    );
    let mut farthest = 0.0f32;
    for _ in 0..1600 {
        w.step();
        let sq = &w.squads[&id];
        for m in men(&w, id) {
            farthest = farthest.max(gap(m, (sq.x, sq.z)));
        }
        if w.field_defenses.iter().any(|d| d.build_progress >= 0.999) {
            break;
        }
    }
    let laid = w
        .field_defenses
        .iter()
        .find(|d| d.kind == FieldDefenseKind::SMineField);
    assert!(
        laid.is_some_and(|d| d.build_progress >= 0.999),
        "the field is laid"
    );
    assert!(
        farthest < 9.0,
        "a man works {farthest:.0} m from his squad's middle"
    );
}

// ---- routes round structures ---------------------------------------------------------------

/// A flag at the origin and, 1.2 m behind it, the end of a fence: a squad that goes along the
/// fence has 0.7 m between the two.
fn flag_and_fence() -> (SimWorld, [(f32, f32, f32); 1]) {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_foot_walls(vec![crate::pathing::FootWall {
        entity_id: 1,
        x: 3.9,
        z: 2.3,
        tangent_x: 1.0,
        tangent_z: 0.0,
        half_len: 3.1,
        half_depth: 0.1,
        vaultable: false,
        breakable: false,
    }]);
    (w, [(0.0, 0.0, 1.0)])
}

/// The route leads past the flag at arm's length. Pushed out to the full clearance its corner
/// would lie behind the end of the fence (BUG-496); and a leg that ends inside the ring got a
/// corner of its own every tick, which the squad reached and got back (BUG-554: Pathfinders
/// on Langreskaya took a step this way and a step that way until the stall guard freed them).
#[test]
fn bug554_a_corner_between_a_flag_and_a_fence_stays_where_it_is() {
    let (mut w, discs) = flag_and_fence();
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (-8.0, 1.4), 1.57);
    let mut sq = w.squads[&id].clone();
    sq.waypoints = vec![(0.0, 1.6), (8.0, 1.4)];
    sq.target_pos = sq.waypoints.first().copied();
    let nav = &w.nav;
    // Along the route, a third of a metre a tick.
    for tick in 0..60 {
        crate::route_squad_around_discs(&mut sq, nav, &discs, 256.0, 256.0);
        let Some(to) = sq.target_pos else { break };
        assert!(
            sq.waypoints.len() <= 2 && sq.waypoints.iter().all(|p| p.1 < 1.75),
            "tick {tick}, at ({:.1}, {:.1}): {:?}",
            sq.x,
            sq.z,
            sq.waypoints
        );
        let d = gap(to, (sq.x, sq.z));
        if d <= 0.35 {
            (sq.x, sq.z) = to;
            sq.waypoints.remove(0);
            sq.target_pos = sq.waypoints.first().copied();
        } else {
            sq.x += (to.0 - sq.x) / d * 0.35;
            sq.z += (to.1 - sq.z) / d * 0.35;
        }
    }
    assert_eq!(
        sq.target_pos, None,
        "it got there: ({:.1}, {:.1})",
        sq.x, sq.z
    );

    // Without the fence there is room, and the corner keeps the full clearance.
    let open = world(Faction::Soviet, Faction::Wehrmacht);
    let mut sq = w.squads[&id].clone();
    sq.waypoints = vec![(0.0, 1.6), (8.0, 1.4)];
    sq.target_pos = sq.waypoints.first().copied();
    assert!(crate::route_squad_around_discs(
        &mut sq, &open.nav, &discs, 256.0, 256.0
    ));
    assert!(
        sq.waypoints.iter().all(|p| gap(*p, (0.0, 0.0)) >= 2.2),
        "{:?}",
        sq.waypoints
    );
}

// ---- US weapon racks -----------------------------------------------------------------------

/// BUG-558: the old order for a flamethrower (the AI's) fits what the card sells, one man's own
/// retail weapon. It used to arm the whole squad and keep the firing cycle of the gun it
/// replaced: in 30 s at 14 m Pioneers burnt 2,156 HP, Combat Engineers 168.
#[test]
fn bug558_the_old_order_fits_the_flamethrower_of_the_card() {
    for (army, foe, squad, weapon) in [
        (
            Faction::Soviet,
            Faction::Wehrmacht,
            "combat_engineer_squad_mp",
            "flamethrower_roks3_mp",
        ),
        (
            Faction::Wehrmacht,
            Faction::Soviet,
            "pioneer_squad_mp",
            "pioneer_flamethrower_mp",
        ),
    ] {
        let mut w = world(army, foe);
        steps(&mut w, 2);
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let id = stand(&mut w, 0, SquadRole::Pioneer, (hx + 14.0, hz), 0.0);
        w.squads.get_mut(&id).unwrap().retail_squad = squad.into();
        w.players[0].resources.munitions = 100.0;
        let gun = w.squads[&id].weapon.name.clone();
        w.apply_commands(
            0,
            &[SimCommand::UpgradeSquad {
                squad_id: id,
                upgrade: SquadUpgrade::Flamethrower,
            }],
        );
        assert!(w.players[0].resources.munitions < 45.0, "{squad}: paid");
        assert_eq!(w.observe(0).m85.flamers, vec![id], "{squad}: being fitted");
        steps(&mut w, 21 * 8);
        let sq = &w.squads[&id];
        assert!(
            sq.has_flamethrower && sq.pending_upgrade.is_none(),
            "{squad}"
        );
        assert_eq!(sq.weapon.name, gun, "{squad}: the others keep their guns");
        let carried: Vec<_> = sq
            .slot_weapons
            .iter()
            .map(|s| (s.weapon.weapon_stem.as_str(), s.carriers))
            .collect();
        assert_eq!(carried, vec![(weapon, 1)], "{squad}");
        assert_eq!(w.observe(0).m85.flamers, vec![id], "{squad}: fitted");
    }
}

/// BUG-548: all US infantry has two weapon slots and the racks give out any number of BARs
/// and Bazookas; a squad got one of each kind at most.
#[test]
fn bug548_us_riflemen_take_a_second_bar_while_a_slot_is_free() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    w.players[0]
        .faction_techs
        .insert(FactionTech::UsfWeaponRacks);
    steps(&mut w, 2);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let spot = (0..16)
        .flat_map(|k| (2..8).map(move |r| (k as f32 * 0.4, 3.0 * r as f32)))
        .map(|(a, r)| (hx + r * a.psin(), hz + r * a.pcos()))
        .find(|s| w.weapon_racks_in_reach(0, s.0, s.1))
        .expect("racks in the yard");
    let fetch = |w: &mut SimWorld, id: SquadId, up: SquadUpgrade| {
        w.apply_commands(
            0,
            &[SimCommand::UpgradeSquad {
                squad_id: id,
                upgrade: up,
            }],
        );
        for _ in 0..60 * SIM_TICK_HZ {
            w.step();
            if w.squads[&id].pending_upgrade.is_none() {
                break;
            }
        }
    };
    let carried = |w: &SimWorld, id: SquadId, up: SquadUpgrade| -> u32 {
        let slots = &w.squads[&id].slot_weapons;
        slots
            .iter()
            .filter(|s| s.upgrade == Some(up))
            .map(|s| s.carriers)
            .sum()
    };
    for (role, up) in [
        (SquadRole::LineInfantry, SquadUpgrade::Bar),
        (SquadRole::LineInfantry, SquadUpgrade::Bazooka),
        (SquadRole::Pioneer, SquadUpgrade::Bazooka),
    ] {
        let id = stand(&mut w, 0, role, spot, 0.0);
        for n in 1..=2u32 {
            assert!(
                w.squad_available_upgrades(id).contains(&up),
                "{role:?}: {up:?} number {n} is offered"
            );
            fetch(&mut w, id, up);
            assert_eq!(carried(&w, id, up), n, "{role:?}: {up:?}");
            set_down(&mut w, id, spot, 0.0);
        }
        let sq = &w.squads[&id];
        assert_eq!(
            (sq.weapon_slots_used, sq.has_free_weapon_slot()),
            (2, false)
        );
        let mun = w.players[0].resources.munitions;
        assert!(
            !w.squad_available_upgrades(id).contains(&up),
            "both hands full"
        );
        fetch(&mut w, id, up);
        assert_eq!(carried(&w, id, up), 2);
        assert!(w.players[0].resources.munitions >= mun, "nothing paid");
        w.squads.remove(&id);
    }
    // One of each: a squad's two slots, not two of a kind.
    let id = stand(&mut w, 0, SquadRole::LineInfantry, spot, 0.0);
    fetch(&mut w, id, SquadUpgrade::Bar);
    set_down(&mut w, id, spot, 0.0);
    fetch(&mut w, id, SquadUpgrade::Bazooka);
    assert_eq!(carried(&w, id, SquadUpgrade::Bar), 1);
    assert_eq!(carried(&w, id, SquadUpgrade::Bazooka), 1);
    assert!(!w.squads[&id].has_free_weapon_slot());
}

// ---- BUG-559: orders over a wall ----------------------------------------------------------------

/// An order given while the men are on their way over a wall used to be wiped by the vault:
/// they landed and stood there.
#[test]
fn bug559_an_order_given_over_a_wall_is_carried_out() {
    // On along the wall's far side, straight on, and back to where they came from.
    for goal in [(14.0, 9.0), (3.0, 20.0), (8.0, -12.0)] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.nav.set_foot_walls(vec![wall(0.0, 0.0, 30.0)]);
        w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
        let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -8.0), 0.0);
        w.step();
        go(&mut w, id, 0.0, 12.0, None);
        let mut waited = 0;
        while !w.is_vaulting(id) {
            w.step();
            waited += 1;
            assert!(waited < 10 * SIM_TICK_HZ, "never came to the wall");
        }
        w.step();
        assert!(w.is_vaulting(id), "still in the air");
        go(&mut w, id, goal.0, goal.1, None);
        let mut idle = 0;
        for _ in 0..15 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            let there = gap((sq.x, sq.z), goal) < 1.5;
            idle += u32::from(!there && !w.is_vaulting(id) && sq.target_pos.is_none());
        }
        let sq = &w.squads[&id];
        assert!(
            gap((sq.x, sq.z), goal) < 1.5,
            "sent to {goal:?}, stands at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
        assert!(
            idle <= 1,
            "stood about for {idle} ticks on the way to {goal:?}"
        );
    }
}

/// A squad on its way over a wall counted as one that had arrived, so its next Shift order
/// began, was wiped in the air, and the one after it began.
#[test]
fn bug559_shift_orders_wait_for_the_landing() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_foot_walls(vec![wall(0.0, 0.0, 30.0)]);
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -8.0), 0.0);
    w.step();
    let legs = [(0.0, 10.0), (12.0, 10.0), (12.0, 24.0)];
    go(&mut w, id, legs[0].0, legs[0].1, None);
    for &(x, z) in &legs[1..] {
        let order = SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        };
        w.apply_commands(0, &[SimCommand::Queued(Box::new(order))]);
    }
    let (mut nearest, mut over) = ([f32::MAX; 3], 0);
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        let sq = &w.squads[&id];
        for (n, &leg) in nearest.iter_mut().zip(&legs) {
            *n = n.min(gap((sq.x, sq.z), leg));
        }
        if w.is_vaulting(id) {
            over += 1;
            assert!(sq.vault_timer > 0.0, "the renderer hears of it");
            assert!(sq.target_pos.is_some(), "and nobody takes it for arrived");
        }
    }
    assert!((4..=7).contains(&over), "one vault, {over} ticks");
    assert!(
        nearest.iter().all(|&n| n < 1.5),
        "missed a leg: {nearest:?}"
    );
    let sq = &w.squads[&id];
    assert!(gap((sq.x, sq.z), legs[2]) < 1.5);
    assert_eq!(sq.vault_timer, 0.0);
}

/// Without Auto-Vault: over the wall by hand, and an order given on the way.
#[test]
fn bug559_an_order_given_in_an_ordered_vault_is_carried_out() {
    for goal in [(10.0, 8.0), (6.0, -9.0)] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.nav.set_foot_walls(vec![wall(0.0, 0.0, 8.0)]);
        let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -2.0), 0.0);
        w.apply_commands(
            0,
            &[SimCommand::VaultCover {
                squad_id: id,
                x: 0.0,
                z: 2.0,
            }],
        );
        w.step();
        w.step();
        assert!(w.is_vaulting(id));
        go(&mut w, id, goal.0, goal.1, None);
        steps(&mut w, 20 * SIM_TICK_HZ as usize);
        let sq = &w.squads[&id];
        assert!(
            gap((sq.x, sq.z), goal) < 1.5,
            "sent to {goal:?}, stands at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
    }
}

/// Auto-Vault holds from the order after it on, in the same tick too, and for squads that come
/// out of a building; off again, the next order leads round the wall.
#[test]
fn bug560_auto_vault_holds_from_the_next_order_on() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_foot_walls(vec![wall(0.0, 0.0, 30.0)]);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -8.0), 0.0);
    let widest = |w: &SimWorld| {
        let way = &w.squads[&id].waypoints;
        way.iter().map(|p| p.0.abs()).fold(0.0, f32::max)
    };
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    go(&mut w, id, 0.0, 12.0, None);
    assert!(widest(&w) < 5.0, "round the wall: {}", widest(&w));
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: false }]);
    go(&mut w, id, 0.0, 15.0, None);
    assert!(widest(&w) > 29.0, "through the wall: {}", widest(&w));
    // The enemy's squads are his own business.
    let foe = stand(&mut w, 1, SquadRole::LineInfantry, (4.0, -8.0), 0.0);
    w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
    assert!(w.squad_hops_walls(id) && !w.squad_hops_walls(foe));
    let fresh = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(w.squad_hops_walls(fresh), "a new squad's first walk too");
    let gun = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    assert!(!w.squad_hops_walls(gun), "nobody carries a gun over a wall");
}

/// The AI plays with Auto-Vault on, at every level: a second fence is no reason to walk half
/// round the map.
#[test]
fn bug560_the_ai_switches_auto_vault_on() {
    use crate::{PlayerController, ai::TacticalAiController};
    for level in [1u8, 5, 10, 20] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let mut ai = TacticalAiController::new_with_level(0, level);
        let mut sent = 0;
        for _ in 0..20 * SIM_TICK_HZ {
            if ai.thinks_at(w.tick) {
                let cmds = ai.decide(&w.observe(0));
                sent += cmds
                    .iter()
                    .filter(|c| matches!(c, SimCommand::SetAutoVault { enabled: true }))
                    .count();
                w.apply_commands(0, &cmds);
            }
            w.step();
        }
        assert!(w.auto_vault(0), "level {level}");
        assert_eq!(sent, 1, "level {level}: once is enough");
        assert!(!w.auto_vault(1), "level {level}: nobody else's option");
    }
}

// ---- BUG-561: over a wall, man by man ----------------------------------------------------------

/// A squad marches over a wall that lies `slant` across its way. Every man climbs it himself,
/// where it stands, at a walk. The whole squad used to be lifted over in three quarters of a
/// second, wherever its men were, and mimed the climb out in the open.
#[test]
fn bug561_every_man_climbs_the_wall_himself() {
    for (army, role) in [
        (Faction::Soviet, SquadRole::LineInfantry),
        (Faction::Wehrmacht, SquadRole::LineInfantry),
        (Faction::British, SquadRole::Pioneer),
        (Faction::UsForces, SquadRole::EliteInfantry),
    ] {
        for slant in [0.0f32, 0.5, -0.7] {
            let what = format!("{army:?} {role:?}, {slant}");
            let mut w = world(army, Faction::Wehrmacht);
            let mut fence = wall(0.0, 0.0, 30.0);
            (fence.tangent_x, fence.tangent_z) = (slant.pcos(), slant.psin());
            w.nav.set_foot_walls(vec![fence]);
            w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
            let id = stand(&mut w, 0, role, (0.0, -14.0), 0.0);
            w.step();
            go(&mut w, id, 0.0, 14.0, None);
            let stride = w.squads[&id].speed * SIM_DT;
            let n = w.squads[&id].models as usize;
            let across = |p: (f32, f32)| fence.local(p.0, p.1).1;
            // When each man was over it, and how far up he was in the ticks round that.
            let (mut over, mut climb) = (vec![None; n], vec![Vec::new(); n]);
            let mut mid = (0.0, -14.0);
            for t in 0..14 * SIM_TICK_HZ {
                let was = men(&w, id);
                w.step();
                let sq = &w.squads[&id];
                let step = gap(mid, (sq.x, sq.z)) / stride;
                mid = (sq.x, sq.z);
                if mid.1.abs() < 8.0 {
                    assert!((0.85..1.15).contains(&step), "{what}: middle at {step:.2}");
                    assert!(mid.0.abs() < 0.3, "{what}: {mid:?} is off its way");
                }
                for (i, (a, b)) in was.iter().zip(men(&w, id)).enumerate() {
                    let pace = gap(*a, b) / stride;
                    assert!(pace < 1.35, "{what}: man {i} at {pace:.2} strides");
                    let up = w.model_vault_progress(id, i).unwrap_or(0.0);
                    if up > 0.0 && up < 1.0 {
                        climb[i].push(up);
                        let far = across(b).abs();
                        assert!(far < 1.2, "{what}: man {i} climbs {far:.1} m from it");
                    }
                    if across(*a) * across(b) < 0.0 {
                        assert!(over[i].is_none(), "{what}: man {i} went back");
                        assert!((0.25..0.95).contains(&up), "{what}: man {i} at {up:.2}");
                        over[i] = Some(t);
                    }
                }
            }
            assert!(gap(mid, (0.0, 14.0)) < 0.5, "{what}: ended at {mid:?}");
            assert!(over.iter().all(Option::is_some), "{what}: {over:?}");
            let ticks: std::collections::BTreeSet<_> = over.iter().flatten().collect();
            assert!(ticks.len() >= n.min(4) - 1, "{what}: all at once, {over:?}");
            for (i, up) in climb.iter().enumerate() {
                assert!(up.len() >= 4, "{what}: man {i} flits over, {up:?}");
                let rising = up.windows(2).all(|p| p[0] < p[1]);
                assert!(rising, "{what}: man {i} climbs up and down, {up:?}");
            }
        }
    }
}

/// Two walls with a lane between them: one step a tick, and no man stops in between. A squad
/// that landed behind the first wall took off over the second in the same tick and went two
/// steps in it.
#[test]
fn bug561_two_walls_in_a_row() {
    for lane in [2.2f32, 2.6, 3.0, 4.0] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let mut second = wall(0.0, lane, 30.0);
        second.entity_id = 2;
        w.nav.set_foot_walls(vec![wall(0.0, 0.0, 30.0), second]);
        w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
        let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -12.0), 0.0);
        w.step();
        go(&mut w, id, 0.0, 14.0, None);
        let stride = w.squads[&id].speed * SIM_DT;
        let mut hops = 0;
        for _ in 0..12 * SIM_TICK_HZ {
            let (was, up) = ((w.squads[&id].x, w.squads[&id].z), w.is_vaulting(id));
            w.step();
            let sq = &w.squads[&id];
            hops += u32::from(w.is_vaulting(id) && !up);
            let step = gap(was, (sq.x, sq.z)) / stride;
            assert!(step < 1.2, "lane {lane}: {step:.2} strides at {:.1}", sq.z);
        }
        assert!(hops >= 1, "lane {lane}: never went over");
        let sq = &w.squads[&id];
        assert!(gap((sq.x, sq.z), (0.0, 14.0)) < 0.5, "lane {lane}");
    }
}

/// Men under machine-gun fire crawl over a wall as they crawl everywhere else.
#[test]
fn bug561_suppressed_men_crawl_over() {
    let ticks_over = |suppressed: bool| {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        w.nav.set_foot_walls(vec![wall(0.0, 0.0, 30.0)]);
        w.apply_commands(0, &[SimCommand::SetAutoVault { enabled: true }]);
        let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, -3.0), 0.0);
        w.step();
        go(&mut w, id, 0.0, 12.0, None);
        let mut ticks = 0;
        for _ in 0..20 * SIM_TICK_HZ {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.suppression = if suppressed { 0.5 } else { 0.0 };
            w.step();
            ticks += u32::from(w.is_vaulting(id));
        }
        assert!(w.squads[&id].z > 2.0, "never came over");
        ticks
    };
    let (walk, crawl) = (ticks_over(false), ticks_over(true));
    assert!(
        crawl >= 2 * walk,
        "{walk} ticks at a walk, {crawl} under fire"
    );
}

/// The marches of [`marches_are_smooth`] with Auto-Vault on, on three maps full of low walls.
/// All eight maps measured: 7 to 13 times as many surges as this lets through before BUG-561,
/// and up to twice the jerk.
#[test]
fn live_bug561_marches_over_walls_are_smooth() {
    for query in [
        "(2-4)_langres/langres",
        "vilshanka",
        "4p_moscow_outskirts_frontline",
    ] {
        marches_are_smooth_with(query, true);
    }
}

// ---- BUG-562: places the houses dragged along ----------------------------------------------------

/// A squad walks past a building. Its men's places at the end of the way used to be looked for
/// round its marching middle, and one that fell into the building was pushed out of it, tick
/// after tick: the men ran to a spot metres off on arrival, and back.
#[test]
fn bug562_a_building_on_the_way_moves_no_place() {
    for (army, role) in [
        (Faction::Soviet, SquadRole::LineInfantry),
        (Faction::Soviet, SquadRole::MachineGun),
        (Faction::Wehrmacht, SquadRole::LineInfantry),
    ] {
        for side in [-1.0f32, 1.0] {
            let mut w = world(army, Faction::Wehrmacht);
            let depot = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
            let (id, mut site) = (900, depot);
            (site.id, site.x, site.z) = (id, side * 6.5, 0.0);
            w.buildings.push(site);
            let id = stand(&mut w, 0, role, (0.0, -26.0), 0.0);
            w.step();
            go(&mut w, id, 0.0, 26.0, None);
            w.step();
            let ordered = w.squads[&id].slot_goal_offsets.clone();
            assert!(ordered.len() >= 4, "{army:?} {role:?}");
            for _ in 0..30 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&id];
                if sq.target_pos.is_none() {
                    break;
                }
                for (i, (a, b)) in ordered.iter().zip(&sq.slot_goal_offsets).enumerate() {
                    // Who takes which place is settled near the end; the places stay.
                    let kept = ordered.iter().any(|a| gap(*a, *b) < 0.05);
                    assert!(
                        kept,
                        "{army:?} {role:?}: place {i} {a:?} lies at {b:?} with the squad at {:.1}",
                        sq.z
                    );
                }
            }
            let sq = &w.squads[&id];
            assert!(gap((sq.x, sq.z), (0.0, 26.0)) < 2.0, "{army:?} {role:?}");
        }
    }
}

// ---- BUG-549: founding a building --------------------------------------------------------------

/// A wall piece of `half_len` along x at `(x, z)`.
fn wall(x: f32, z: f32, half_len: f32) -> crate::pathing::FootWall {
    crate::pathing::FootWall {
        entity_id: 1,
        x,
        z,
        tangent_x: 1.0,
        tangent_z: 0.0,
        half_len,
        half_depth: 0.15,
        vaultable: true,
        breakable: false,
    }
}

/// Retail walls, fences and trees are `impass_ext/cant_build`: nothing is founded on them.
#[test]
fn bug549_nothing_is_founded_on_a_wall() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let kind = BuildingKind::SupportDepot;
    let (x, z) = crate::base::base_territory::base_site(&w, 0, kind);
    assert!(w.can_place_building(x, z, kind) && !w.build_site_obstructed(x, z, kind));
    let order = SimCommand::BuildStructure { kind, x, z };
    for (dx, dz, shut) in [
        (0.0, 0.0, true),
        (2.0, 3.5, true),
        (0.0, 4.2, false),
        (12.0, 0.0, false),
    ] {
        w.nav.set_foot_walls(vec![wall(x + dx, z + dz, 4.0)]);
        assert_eq!(
            w.build_site_obstructed(x, z, kind),
            shut,
            "a wall at ({dx}, {dz})"
        );
        assert_eq!(w.base_building_placement_ok(0, kind, x, z), !shut);
        let mut w = w.clone();
        let had = w.buildings.len();
        w.apply_commands(0, std::slice::from_ref(&order));
        assert_eq!(w.buildings.len() > had, !shut, "a wall at ({dx}, {dz})");
    }
}

/// Every seat of Red Ball Express gets its four buildings where the AI puts them. One seat
/// lost its Barracks in every match: founded across a low wall, with the builders' places
/// behind it, it never rose, and the army stood in its base with a full bank.
#[test]
fn live_bug549_every_base_on_red_ball_express_gets_built() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let army = |i: usize| [Faction::Soviet, Faction::Wehrmacht][i % 2];
    for shift in 0..2 {
        let mut w = live_world(&lv, "8p_redball_express", 42, |i| army(i + shift));
        for p in &mut w.players {
            p.resources.manpower = 5_000.0;
            p.resources.fuel = 2_000.0;
            for tech in FactionTech::ALL {
                p.faction_techs.insert(tech);
            }
        }
        steps(&mut w, 8);
        for kind in [
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ] {
            let mut sites = Vec::new();
            for pid in 0..w.players.len() as PlayerId {
                // As the AI does it: a site the sim refuses is passed over the next time.
                let mut refused = Vec::new();
                let had = w.buildings.len();
                while w.buildings.len() == had {
                    let site = ai::structure_site_avoiding(&w.observe(pid), kind, &refused);
                    let (x, z) = site.unwrap_or_else(|| panic!("P{pid}: no room for {kind:?}"));
                    w.apply_commands(pid, &[SimCommand::BuildStructure { kind, x, z }]);
                    refused.push((x, z));
                    assert!(
                        refused.len() <= 10,
                        "P{pid} {kind:?}: refused at {refused:?}"
                    );
                }
                sites.push((pid, w.buildings.last().expect("founded").id));
            }
            for b in &mut w.buildings {
                b.build_time_secs = b.build_time_secs.min(8.0);
            }
            let left = |w: &SimWorld| -> Vec<PlayerId> {
                let done = |id| w.buildings.iter().any(|b| b.id == id && b.is_complete());
                sites.iter().filter(|s| !done(s.1)).map(|s| s.0).collect()
            };
            for _ in 0..60 {
                if left(&w).is_empty() {
                    break;
                }
                steps(&mut w, SIM_TICK_HZ as usize);
            }
            let left = left(&w);
            assert!(
                left.is_empty(),
                "{kind:?}, seats dealt from {shift}: {left:?} not built"
            );
        }
    }
}

// ---- BUG-544: what the running match and a loaded one see --------------------------------------

/// A house gets its retail outline after the match has begun. The list of what blocks sight was
/// built before and stayed as it was: a loaded game built it anew and saw other things.
#[test]
fn bug544_a_house_that_gets_its_outline_late_hides_no_more_than_it_covers() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(WorldBuilding {
        id: 77,
        entity_id: 900_077,
        x: 0.0,
        z: 0.0,
        radius: 6.0,
        hp: 1000.0,
        max_hp: 1000.0,
        ..Default::default()
    });
    w.step();
    // Along the wall of the hut, three metres from its middle.
    let past = |w: &SimWorld| w.sight_blocker_between(-20.0, 3.0, 20.0, 3.0);
    let through = |w: &SimWorld| w.sight_blocker_between(-20.0, 0.0, 20.0, 0.0);
    assert!(past(&w) && through(&w), "a square of 8.5 m");
    let before = w.sight_blockers_revision();
    let house = w.world_buildings.last_mut().unwrap();
    (house.half_w, house.half_d) = (4.0, 1.5);
    w.step();
    assert_ne!(
        w.sight_blockers_revision(),
        before,
        "the shroud is drawn anew"
    );
    assert!(!past(&w) && through(&w), "a hut of 8 x 3 m");
    let loaded = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(w.sight_blockers(), loaded.sight_blockers());
}

/// The hash two machines compare covers where every single man stands and how he walks.
#[test]
fn the_state_hash_covers_every_mans_place() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
    go(&mut w, id, 30.0, 0.0, None);
    steps(&mut w, 12);
    let hash = w.state_hash();
    let changed = |f: fn(&mut Squad)| {
        let mut other = w.clone();
        f(other.squads.get_mut(&id).unwrap());
        other.state_hash() != hash
    };
    assert!(!changed(|_| {}));
    assert!(changed(|sq| sq.slot_offsets[3].0 += 0.01), "a man's place");
    assert!(changed(|sq| sq.gait.steps[3].1 += 0.001), "his pace");
    assert!(
        changed(|sq| sq.facing_yaw += 0.001),
        "where the squad looks"
    );
}

/// On a retail map with its houses and hedges: a match loaded in its first second and one
/// loaded on the way to the first flags are the running match in every field, not only in those
/// the state hash covers. (`poz2 tournament --torture` does this over twenty minutes.)
#[test]
fn live_bug544_a_loaded_match_is_the_running_one() {
    use crate::{PlayerController, ai::TacticalAiController};
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (seed, armies) in [
        (45u64, [Faction::Okw, Faction::Soviet]),
        (46, [Faction::British, Faction::UsForces]),
    ] {
        let mut w = live_world(&lv, "langres", seed, |i| armies[i]);
        let mut ais: Vec<_> = (0..2)
            .map(|p| {
                Some(ai_with_terrain(
                    TacticalAiController::new_with_level(p, 12),
                    &w,
                ))
            })
            .collect();
        for tick in [6u64, 160] {
            while w.tick < tick {
                crate::construction::emplacements_and_repair_tests::drive_ai(&mut w, &mut ais);
                w.step();
            }
            let mut loaded = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
            // The match goes on from here; the copy takes the same orders.
            let (mut run, mut heads) = (w.clone(), ais.clone());
            for n in 1..=48 {
                let mut orders = Vec::new();
                for (pid, ai) in heads.iter_mut().enumerate() {
                    let ai = ai.as_mut().unwrap();
                    if ai.thinks_at(run.tick) {
                        let obs = run.observe(pid as PlayerId);
                        orders.push((pid as PlayerId, ai.decide(&obs)));
                    }
                }
                for (pid, cmds) in &orders {
                    run.apply_commands(*pid, cmds);
                    loaded.apply_commands(*pid, cmds);
                }
                run.step();
                loaded.step();
                if n % 12 != 0 {
                    continue;
                }
                let (a, b) = (
                    run.snapshot_field_digests().unwrap(),
                    loaded.snapshot_field_digests().unwrap(),
                );
                let drift: Vec<_> = a.iter().zip(&b).filter(|(a, b)| a != b).collect();
                assert!(drift.is_empty(), "seed {seed} tick {}: {drift:?}", run.tick);
            }
            assert_eq!(run.sight_blockers(), loaded.sight_blockers(), "seed {seed}");
        }
    }
}

/// BUG-612: the Katyusha's Creeping Barrage costs its 40 munitions once, and with 40 in the
/// bank it is fired. It was paid with the order and again with the first rocket; with less than
/// 80 the first payment was lost and nothing came.
#[test]
fn bug612_a_creeping_barrage_is_paid_once() {
    for bank in [40.0f32, 79.0, 100.0] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let id = stand(&mut w, 0, SquadRole::RocketArtillery, (0.0, -60.0), 0.0);
        w.squads.get_mut(&id).unwrap().vet_level = 1;
        w.players[0].resources.munitions = bank;
        w.apply_commands(
            0,
            &[SimCommand::CreepingBarrage {
                squad_id: id,
                start_x: 0.0,
                start_z: 0.0,
                end_x: 0.0,
                end_z: 30.0,
            }],
        );
        let income = |w: &mut SimWorld| w.players[0].resources.munitions;
        let mut paid = bank - income(&mut w);
        let mut rockets = BTreeSet::new();
        for _ in 0..25 * SIM_TICK_HZ {
            let was = income(&mut w);
            w.step();
            paid += (was - income(&mut w)).max(0.0);
            let own = w.grenades.iter().filter(|g| g.source_squad == Some(id));
            rockets.extend(own.map(|g| g.id));
        }
        assert!((paid - 40.0).abs() < 0.5, "{bank} in the bank, {paid} paid");
        assert_eq!(rockets.len(), 24, "{bank} in the bank");
    }
}

/// BUG-614: a gun swings round onto the target of its barrage at its own pace. The order put
/// it there in one tick, set up as it was, and turned a howitzer's turret onto its hull.
#[test]
fn bug614_a_gun_is_not_laid_in_one_tick() {
    use SquadRole as R;
    let mut fired = 0;
    for role in [R::AtGun, R::AssaultGun, R::RocketArtillery] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let id = stand(&mut w, 0, role, (0.0, 0.0), 0.0);
        steps(&mut w, 10 * SIM_TICK_HZ as usize);
        w.apply_commands(
            0,
            &[SimCommand::Barrage {
                squad_id: id,
                x: 0.0,
                z: -60.0,
            }],
        );
        let sq = &w.squads[&id];
        let mut was = (sq.facing_yaw, sq.turret_yaw);
        for t in 0..30 * SIM_TICK_HZ {
            w.step();
            let sq = &w.squads[&id];
            let turned = wrap_angle(sq.facing_yaw - was.0).abs();
            let laid = wrap_angle(sq.turret_yaw - was.1).abs();
            assert!(
                turned < 0.6 && laid < 0.6,
                "{role:?}, tick {t}: {turned:.2}, {laid:.2}"
            );
            was = (sq.facing_yaw, sq.turret_yaw);
            if w.grenades.iter().any(|g| g.source_squad == Some(id)) {
                let off = wrap_angle(std::f32::consts::PI - sq.turret_yaw).abs();
                assert!(off < 0.4, "{role:?} fires {off:.2} rad off");
                fired += 1;
                break;
            }
        }
    }
    assert!(fired >= 2, "{fired} of them have a barrage");
}

/// BUG-614: nor does a machine gun that is sent onto ground it cannot reach turn set up.
#[test]
fn bug614_a_gun_that_goes_nowhere_packs_before_it_turns() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = stand(&mut w, 0, SquadRole::MachineGun, (0.0, 0.0), 0.0);
    steps(&mut w, 10 * SIM_TICK_HZ as usize);
    let sq = w.squads.get_mut(&id).unwrap();
    assert!(sq.setup_progress >= 0.99);
    let here = (sq.x, sq.z);
    assert!(movement::infantry_gait::goes_nowhere(sq, here, Some(0.1)));
    w.step();
    assert!(w.squads[&id].setup_progress >= 0.99, "hardly a turn");
    let sq = w.squads.get_mut(&id).unwrap();
    assert!(movement::infantry_gait::goes_nowhere(sq, here, Some(2.5)));
    steps(&mut w, 4);
    assert!(w.squads[&id].setup_progress < 0.99, "it lifts its tripod");
    // The same order every second does not keep it down.
    for _ in 0..12 {
        let sq = w.squads.get_mut(&id).unwrap();
        movement::infantry_gait::goes_nowhere(sq, here, Some(2.5));
        steps(&mut w, SIM_TICK_HZ as usize);
    }
    let sq = &w.squads[&id];
    assert!(sq.setup_progress >= 0.99 && wrap_angle(sq.facing_yaw - 2.5).abs() < 0.3);
}

/// BUG-615: a rack told to shoot at a tank trap stops its salvo. The rest of it left at another
/// pace, as rockets nobody had ordered.
#[test]
fn bug615_an_attack_on_a_defense_ends_the_salvo() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = stand(&mut w, 0, SquadRole::RocketArtillery, (0.0, -40.0), 0.0);
    let (trap, kind) = (600, FieldDefenseKind::TankTrap);
    w.field_defenses.push(FieldDefense {
        id: trap,
        owner: 1,
        team: 1,
        faction: Faction::Wehrmacht,
        kind,
        x: 0.0,
        z: -10.0,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: kind.build_secs(),
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    let order = SimCommand::Barrage {
        squad_id: id,
        x: 0.0,
        z: 40.0,
    };
    w.apply_commands(0, &[order]);
    let mut rockets = BTreeSet::new();
    // The rockets of the barrage: it may well fire some at the trap.
    let mut watch = |w: &mut SimWorld| {
        w.step();
        let own = |g: &&ActiveGrenade| g.source_squad == Some(id) && g.target_z > 10.0;
        rockets.extend(w.grenades.iter().filter(own).map(|g| g.id));
        rockets.len()
    };
    let begun = (0..20 * SIM_TICK_HZ).any(|_| watch(&mut w) >= 4);
    assert!(begun, "a salvo");
    assert!(w.squads[&id].active_barrage.is_some());
    assert!(
        w.order_attack_field_defense(0, id, trap),
        "it shoots at the trap"
    );
    assert!(w.squads[&id].active_barrage.is_none());
    let before = watch(&mut w);
    let after = (0..10 * SIM_TICK_HZ).map(|_| watch(&mut w)).last();
    assert_eq!(after, Some(before), "rockets go on leaving");
}
