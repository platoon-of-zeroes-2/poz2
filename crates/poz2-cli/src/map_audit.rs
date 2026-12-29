//! `poz2 ranked-map-audit`: load every scenario of the retail ranked pool (50 maps,
//! 1v1 to 4v4) from the installed game and ask of each one what a match asks.
//!
//! Per map, with every start position seated:
//!
//! * **Spawns**: no HQ, starting squad or vehicle exit stands in a wall, a house, water or
//!   impassable ground.
//! * **Base exits and cross-map routes**: infantry, a light tank (T-70), a medium tank
//!   (T-34/76), a heavy tank (Tiger, IS-2) and a wheeled car get from every HQ to every
//!   other HQ, and the planner's route really ends there.
//! * **Capture points**: every victory, fuel, munitions and strategic point can be stood on
//!   by infantry from every HQ, and driven up to by a light tank.
//! * **Bridges**: every bridge span is open to every agent from bank to bank.
//! * **Garrisons**: every retail hold (`hold_ext`) has a real footprint and at least one
//!   door a squad can stand at, walk to and step out of.
//! * **Wall coverage**: every placed prop that retail makes impassable (`impass_ext/land`)
//!   is known to the sim as a wall piece, a cover prop, a house or a bridge.
//!
//! [`audit_map`] returns the findings; [`run`] prints them for the whole pool.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use poz2_map::{AutomatchBracket, ScenarioMap, automatch_brackets, scan_official_mp_maps};
use poz2_rgd::{RgdFile, RgdValue};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, NavAgent, NavReach, SimWorld};
use poz2_vfs::Vfs;

/// The agents every check runs for, with the unit each stands for.
pub const AGENTS: [(NavAgent, &str); 5] = [
    (NavAgent::Infantry, "infantry"),
    (NavAgent::Wheeled, "wheeled car"),
    (NavAgent::LightTracked, "light tank (T-70)"),
    (NavAgent::Tracked, "medium tank (T-34/76)"),
    (NavAgent::HeavyTracked, "heavy tank (Tiger / IS-2)"),
];

/// A squad captures a point from inside this radius of its flag (m).
const CAPTURE_STAND_M: f32 = 6.0;
/// A vehicle "reaches" a point when it can park this close to the flag (m).
const VEHICLE_POINT_REACH_M: f32 = 10.0;
/// A planned route "ends at" its goal within this distance (m).
const ROUTE_END_M: f32 = 4.0;

/// One thing the audit found wrong on a map.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Finding {
    /// Which check: `spawn`, `base-exit`, `point`, `route`, `bridge`, `garrison`,
    /// `wall-table`, `solid-table`, `walk`.
    pub check: &'static str,
    pub detail: String,
}

/// What the audit read and found on one map.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct MapAudit {
    pub stem: String,
    pub scenario_path: String,
    pub brackets: String,
    pub playable: (f32, f32),
    pub nav_cells: (usize, usize),
    pub players: usize,
    pub points: usize,
    pub victory_points: usize,
    pub wall_pieces: usize,
    /// Retail solid props standing on the nav grid ([`poz2_sim::NavSolid`], Milestone 64c).
    pub solid_pieces: usize,
    /// Those props by stem.
    pub solids_stamped: BTreeMap<String, usize>,
    /// Capture points and objective buildings (`strategic_point_ext`): retail closes the
    /// ground under them; the sim keeps units off the flag with its own ring instead.
    pub point_solids: usize,
    pub cover_props: usize,
    pub houses: usize,
    pub house_doors: usize,
    pub bridges: usize,
    /// Bridges that join no two walkable banks (they lead off the map).
    pub scenery_bridges: usize,
    pub routes_planned: usize,
    /// Legs real units walked and drove ([`walk_tours`]); 0 when the tours were not run.
    pub walk_legs: usize,
    /// Houses a real squad was sent into and out of ([`garrison_trials`]).
    pub houses_tried: usize,
    /// Houses no player can walk up to (set pieces ringed by water or cliffs).
    pub houses_cut_off: usize,
    /// Placed props retail makes impassable that the sim does not stop anyone at:
    /// stem -> (count on this map, simbox half extents x / y / z).
    pub open_solids: BTreeMap<String, (usize, [f32; 3], bool)>,
    /// Every such prop placed on the playable area, by stem, whether or not the sim
    /// blocks the ground under it (the baked terrain mask covers many of them).
    pub solids_placed: BTreeMap<String, usize>,
    pub findings: Vec<Finding>,
}

impl MapAudit {
    fn find(&mut self, check: &'static str, detail: String) {
        self.findings.push(Finding { check, detail });
    }
}

/// What the archive says about one entity blueprint.
#[derive(Debug, Clone, Default)]
pub struct EbpFacts {
    /// `impass_ext/land`: nothing on the ground passes it.
    pub impass_land: bool,
    pub wall: bool,
    pub vaultable: bool,
    /// `entity_blueprint_ext/simbox/scale` x / y / z (half extents, m).
    pub simbox: [f32; 3],
    /// `crush_ext` is present (a vehicle of some class drives it flat).
    pub crushable: bool,
    /// `strategic_point_ext`: a capture point or objective building.
    pub point: bool,
}

/// Blueprint facts for the placed props of the audited maps, read once per stem.
pub struct EbpIndex<'a> {
    vfs: &'a Vfs,
    by_stem: HashMap<String, Vec<String>>,
    cache: HashMap<String, Option<EbpFacts>>,
}

fn rgd_num(v: &RgdValue) -> Option<f32> {
    v.as_f32().or_else(|| v.as_i32().map(|n| n as f32))
}

impl<'a> EbpIndex<'a> {
    pub fn build(vfs: &'a Vfs) -> Self {
        let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
        for e in vfs.iter() {
            let p = e.vfs_path.as_str();
            if p.starts_with("attrib/ebps/") && p.ends_with(".rgd") {
                by_stem
                    .entry(poz2_map::walls::prop_stem(p))
                    .or_default()
                    .push(p.to_string());
            }
        }
        for paths in by_stem.values_mut() {
            paths.sort();
        }
        Self {
            vfs,
            by_stem,
            cache: HashMap::new(),
        }
    }

    /// Facts for a placed entity's blueprint name (a bare stem or an `ebps\...` path).
    pub fn facts(&mut self, ebp_name: &str) -> Option<EbpFacts> {
        let norm = ebp_name.replace('\\', "/").to_ascii_lowercase();
        if let Some(hit) = self.cache.get(&norm) {
            return hit.clone();
        }
        let stem = poz2_map::walls::prop_stem(&norm);
        let mut candidates: Vec<String> = Vec::new();
        if norm.contains('/') {
            let with_ext = if norm.ends_with(".rgd") {
                norm.clone()
            } else {
                format!("{norm}.rgd")
            };
            candidates.push(if with_ext.starts_with("attrib/") {
                with_ext
            } else if with_ext.starts_with("ebps/") {
                format!("attrib/{with_ext}")
            } else {
                format!("attrib/ebps/{with_ext}")
            });
        }
        candidates.extend(self.by_stem.get(&stem).cloned().unwrap_or_default());
        let mut out = None;
        for path in candidates {
            let Some(rgd) = self
                .vfs
                .read(&path)
                .ok()
                .and_then(|b| RgdFile::parse(&b).ok())
            else {
                continue;
            };
            let r = &rgd.root;
            let scale = |axis: &str| {
                r.get_path(&["entity_blueprint_ext", "simbox", "scale", axis])
                    .and_then(rgd_num)
                    .unwrap_or(0.0)
            };
            out = Some(EbpFacts {
                impass_land: r
                    .get_path(&["impass_ext", "land"])
                    .and_then(RgdValue::as_bool)
                    .unwrap_or(false),
                wall: r.get("wall_ext").is_some(),
                vaultable: r.get("vaultable_ext").is_some(),
                simbox: [scale("x"), scale("y"), scale("z")],
                crushable: r.get("crush_ext").is_some(),
                point: r.get("strategic_point_ext").is_some(),
            });
            break;
        }
        self.cache.insert(norm, out.clone());
        out
    }
}

/// The ranked pool as `(scenario path, file stem, brackets)`, in catalog order.
pub fn ranked_pool(vfs: &Vfs) -> Vec<(String, String, Vec<AutomatchBracket>)> {
    scan_official_mp_maps(vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .map(|m| {
            let stem = m
                .scenario_path
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".sgb")
                .to_string();
            let brackets = automatch_brackets(&m.scenario_path);
            (m.scenario_path, stem, brackets)
        })
        .collect()
}

/// Both teams, every start position seated, the five armies in turn.
pub fn full_setup(map: &ScenarioMap, seed: u64) -> MatchSetup {
    const T0: [Faction; 4] = [
        Faction::Soviet,
        Faction::UsForces,
        Faction::British,
        Faction::Soviet,
    ];
    const T1: [Faction; 4] = [
        Faction::Wehrmacht,
        Faction::Okw,
        Faction::Wehrmacht,
        Faction::Okw,
    ];
    let starts = map.team_starting_positions();
    let per_side = starts[0].len().min(starts[1].len()).clamp(1, 4);
    let mut players: Vec<(u8, Faction)> = (0..per_side).map(|i| (0u8, T0[i])).collect();
    players.extend((0..per_side).map(|i| (1u8, T1[i])));
    MatchSetup { seed, players }
}

/// A world on `map` as a match starts it: every slot seated and the houses read from the
/// archive, as the game client does.
pub fn audit_world(vfs: &Vfs, stats: &ArmyStatsDb, map: ScenarioMap) -> SimWorld {
    let setup = full_setup(&map, 62);
    let mut w = SimWorld::from_map_with_setup(map, stats.clone(), &setup);
    w.enrich_world_buildings_from_vfs(vfs);
    w.bake_house_nav();
    w
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

fn route_len(start: (f32, f32), path: &[(f32, f32)]) -> f32 {
    let mut at = start;
    let mut len = 0.0;
    for &p in path {
        len += dist(at, p);
        at = p;
    }
    len
}

/// Some spot within `radius` of `(x, z)` is in `reach` (1 m lattice).
fn reach_within(reach: &NavReach, x: f32, z: f32, radius: f32) -> Option<(f32, f32)> {
    let n = radius.ceil() as i32;
    let mut best: Option<(f32, (f32, f32))> = None;
    for dz in -n..=n {
        for dx in -n..=n {
            let d2 = (dx * dx + dz * dz) as f32;
            if d2 > radius * radius {
                continue;
            }
            let p = (x + dx as f32, z + dz as f32);
            if reach.contains(p.0, p.1) && best.is_none_or(|b| d2 < b.0) {
                best = Some((d2, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Where player `pid`'s units leave the HQ: the spot `spawn_blueprint` puts them, without
/// its sideways jitter.
fn hq_exit(w: &SimWorld, pid: usize) -> (f32, f32) {
    let p = &w.players[pid];
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner as usize == pid && b.kind == poz2_sim::BuildingKind::Hq);
    let yaw = hq.map_or(0.0, |b| b.yaw);
    let out = poz2_sim::building_obstacle_radius(poz2_sim::BuildingKind::Hq) + 2.4;
    (p.hq_x + yaw.sin() * out, p.hq_z + yaw.cos() * out)
}

/// Audit one loaded map. `ebps` answers what retail says about each placed prop.
pub fn audit_map(
    vfs: &Vfs,
    stats: &ArmyStatsDb,
    ebps: &mut EbpIndex<'_>,
    scenario_path: &str,
) -> anyhow::Result<MapAudit> {
    let map = ScenarioMap::load_from_vfs(vfs, scenario_path)?;
    let stem = scenario_path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_end_matches(".sgb")
        .to_string();
    let mut a = MapAudit {
        stem,
        scenario_path: scenario_path.to_string(),
        brackets: automatch_brackets(scenario_path)
            .iter()
            .map(|b| b.label())
            .collect::<Vec<_>>()
            .join(" "),
        playable: (map.info.playable_width, map.info.playable_height),
        ..Default::default()
    };
    let placed = map.placed_entities.clone();
    let w = audit_world(vfs, stats, map);
    a.nav_cells = w.nav_grid().dims();
    a.players = w.players.len();
    a.points = w.points.len();
    a.victory_points = w
        .points
        .iter()
        .filter(|p| p.kind == poz2_sim::PointKind::Victory)
        .count();
    a.solid_pieces = w.nav_grid().solids().len();
    // Each solid prop also keeps a piece in the wall list.
    a.wall_pieces = w.nav_grid().foot_walls().len() - a.solid_pieces;
    a.cover_props = w.map().cover.objects.len();
    a.houses = w.world_buildings.len();
    a.bridges = w.bridges.len();
    let half = (w.playable_width * 0.5, w.playable_height * 0.5);

    // ---- spawns ------------------------------------------------------------------------
    for sq in w.squads.values() {
        let agent = sq.nav_agent();
        let mut spots = vec![("centre", (sq.x, sq.z))];
        spots.extend(
            sq.slot_offsets
                .iter()
                .take(sq.models as usize)
                .map(|o| ("man", (sq.x + o.0, sq.z + o.1))),
        );
        for (what, (x, z)) in spots {
            let off_map = x.abs() > half.0 || z.abs() > half.1;
            let in_house = w
                .world_buildings
                .iter()
                .any(|b| !b.destroyed && b.footprint_contains(x, z, 0.0));
            // A man's slot may sit on a wall's far side until the first step seats him;
            // the squad centre may not.
            let in_wall = what == "centre" && w.nav_grid().is_foot_wall_world(x, z);
            if off_map
                || in_house
                || in_wall
                || (what == "centre" && w.nav_grid().is_blocked_world_for(x, z, agent))
            {
                a.find(
                    "spawn",
                    format!(
                        "player {} {} ({what}) starts at ({x:.1}, {z:.1}): off map {off_map}, in a house {in_house}, in a wall {in_wall}, blocked {}",
                        sq.owner,
                        sq.display_name,
                        w.nav_grid().is_blocked_world_for(x, z, agent)
                    ),
                );
            }
        }
    }
    let exits: Vec<(f32, f32)> = (0..w.players.len()).map(|pid| hq_exit(&w, pid)).collect();
    for (pid, &(x, z)) in exits.iter().enumerate() {
        for (agent, name) in AGENTS {
            // `spawn_blueprint` shifts each unit up to 2.5 m sideways of the exit.
            let blocked = (-2..=2).filter(|k| {
                let p = &w.players[pid];
                let hq = w
                    .buildings
                    .iter()
                    .find(|b| b.owner as usize == pid && b.kind == poz2_sim::BuildingKind::Hq);
                let yaw = hq.map_or(0.0, |b| b.yaw);
                let side = *k as f32 * 1.25;
                let (sx, sz) = (x + yaw.cos() * side, z - yaw.sin() * side);
                let _ = p;
                w.nav_grid().is_blocked_world_for(sx, sz, agent)
                    || (agent.is_infantry() && w.nav_grid().is_foot_wall_world(sx, sz))
            });
            let n = blocked.count();
            if n > 0 {
                a.find("spawn", format!("player {pid}: {n} of 5 HQ exit spots round ({x:.1}, {z:.1}) are blocked for {name}"));
            }
        }
    }

    // ---- reach per player and agent ----------------------------------------------------
    let reach: Vec<Vec<NavReach>> = exits
        .iter()
        .map(|&(x, z)| {
            AGENTS
                .iter()
                .map(|&(agent, _)| w.nav_grid().reach_from_for(x, z, agent))
                .collect()
        })
        .collect();

    // Base exits and cross-map entry: every HQ exit lies in every other player's reach.
    for (ai, (_, name)) in AGENTS.iter().enumerate() {
        for pid in 0..exits.len() {
            let cut: Vec<usize> = (0..exits.len())
                .filter(|&q| {
                    q != pid && reach_within(&reach[pid][ai], exits[q].0, exits[q].1, 3.0).is_none()
                })
                .collect();
            if !cut.is_empty() {
                a.find(
                    "base-exit",
                    format!("{name} from player {pid}'s HQ at ({:.0}, {:.0}) cannot reach the HQ of player(s) {cut:?}", exits[pid].0, exits[pid].1),
                );
            }
        }
    }

    // Capture points: infantry stand in the capture circle, a light tank parks beside it.
    for pt in &w.points {
        for (pid, reach_p) in reach.iter().enumerate() {
            if reach_within(&reach_p[0], pt.x, pt.z, CAPTURE_STAND_M).is_none() {
                a.find(
                    "point",
                    format!("{:?} point {} at ({:.0}, {:.0}) cannot be captured on foot from player {pid}'s HQ", pt.kind, pt.id, pt.x, pt.z),
                );
            }
            for ai in [1usize, 2, 3, 4] {
                if reach_within(&reach_p[ai], pt.x, pt.z, VEHICLE_POINT_REACH_M).is_none() {
                    a.find(
                        "point",
                        format!("{:?} point {} at ({:.0}, {:.0}) cannot be driven to by a {} from player {pid}'s HQ", pt.kind, pt.id, pt.x, pt.z, AGENTS[ai].1),
                    );
                }
            }
        }
    }

    // Planned routes: the planner must end where the flood says it can.
    let first_enemy = w
        .players
        .iter()
        .position(|p| p.team != w.players[0].team)
        .unwrap_or(0);
    let mut goals: Vec<(String, (f32, f32), f32)> = Vec::new();
    for pt in &w.points {
        goals.push((
            format!("{:?} point {}", pt.kind, pt.id),
            (pt.x, pt.z),
            VEHICLE_POINT_REACH_M + 2.0,
        ));
    }
    for (q, &e) in exits.iter().enumerate() {
        goals.push((format!("player {q}'s HQ exit"), e, ROUTE_END_M));
    }
    for pid in [0, first_enemy] {
        for ai in [0usize, 2, 4] {
            let (agent, name) = AGENTS[ai];
            for (label, goal, slack) in &goals {
                if dist(exits[pid], *goal) < 2.0 {
                    continue;
                }
                let near = if ai == 0 { CAPTURE_STAND_M } else { *slack };
                let Some(target) = reach_within(&reach[pid][ai], goal.0, goal.1, near.min(*slack))
                else {
                    continue;
                };
                a.routes_planned += 1;
                let path = w.nav_grid().find_path_for(
                    exits[pid].0,
                    exits[pid].1,
                    target.0,
                    target.1,
                    agent,
                );
                let end = path.last().copied().unwrap_or(exits[pid]);
                if dist(end, target) > ROUTE_END_M {
                    a.find(
                        "route",
                        format!(
                            "{name} from player {pid}'s HQ to {label}: the planned route ends at ({:.0}, {:.0}), {:.0} m short of ({:.0}, {:.0})",
                            end.0,
                            end.1,
                            dist(end, target),
                            target.0,
                            target.1
                        ),
                    );
                    continue;
                }
                // No leg of the route may cut a blocked cell.
                let mut at = exits[pid];
                for &p in &path {
                    let steps = (dist(at, p) / 0.75).ceil().max(1.0) as usize;
                    let hit = (1..=steps).find_map(|k| {
                        let t = k as f32 / steps as f32;
                        let s = (at.0 + (p.0 - at.0) * t, at.1 + (p.1 - at.1) * t);
                        w.nav_grid()
                            .is_blocked_world_for(s.0, s.1, agent)
                            .then_some(s)
                    });
                    if let Some(s) = hit {
                        a.find("route", format!("{name} from player {pid}'s HQ to {label}: the route crosses blocked ground at ({:.1}, {:.1})", s.0, s.1));
                        break;
                    }
                    at = p;
                }
                let _ = route_len(exits[pid], &path);
            }
        }
    }

    // ---- bridges ----------------------------------------------------------------------
    let bank_walkable = |x: f32, z: f32, r: f32| {
        reach
            .iter()
            .any(|per| reach_within(&per[0], x, z, r).is_some())
    };
    for b in &w.bridges {
        let [e0, e1] = b.ends();
        let (s, c) = b.yaw.sin_cos();
        // A little way onto each bank.
        let bank = |e: (f32, f32), sign: f32| (e.0 + s * 3.0 * sign, e.1 + c * 3.0 * sign);
        let (b0, b1) = (bank(e0, 1.0), bank(e1, -1.0));
        // A bridge that does not join two banks someone can walk to is scenery (the spans
        // that lead off the edge of Ettelbruck, City 17, Stalingrad, Faymonville).
        if !(bank_walkable(b0.0, b0.1, 5.0) && bank_walkable(b1.0, b1.1, 5.0)) {
            a.scenery_bridges += 1;
            continue;
        }
        // Footbridges and the single-track rail bridge (3 m wide) carry no vehicles.
        let foot_bridge = poz2_sim::construction::bridges::is_foot_bridge(&b.ebp) || b.half_width < 1.6;
        for (agent, name) in AGENTS {
            // The deck centre line, end to end.
            let n = (b.half_len * 2.0).ceil() as i32;
            let closed = (0..=n)
                .filter(|&k| {
                    let t = k as f32 / n as f32 * 2.0 - 1.0;
                    w.nav_grid().is_blocked_world_for(
                        b.x + s * b.half_len * t,
                        b.z + c * b.half_len * t,
                        agent,
                    )
                })
                .count();
            // A footbridge carries nobody on tracks or wheels.
            if foot_bridge && !agent.is_infantry() {
                continue;
            }
            if closed > 0 {
                a.find(
                    "bridge",
                    format!(
                        "{} at ({:.0}, {:.0}): {closed} of {} deck samples are blocked for {name}",
                        b.ebp,
                        b.x,
                        b.z,
                        n + 1
                    ),
                );
                continue;
            }
            let from = w
                .nav_grid()
                .nearest_reachable_world(b0, b0, agent, 3)
                .unwrap_or(b0);
            let to = w
                .nav_grid()
                .nearest_reachable_world(b1, b1, agent, 3)
                .unwrap_or(b1);
            let path = w
                .nav_grid()
                .find_path_for(from.0, from.1, to.0, to.1, agent);
            let end = path.last().copied().unwrap_or(from);
            let len = route_len(from, &path);
            let span = dist(from, to);
            if dist(end, to) > ROUTE_END_M || len > span * 1.6 + 8.0 {
                a.find(
                    "bridge",
                    format!(
                        "{} at ({:.0}, {:.0}): {name} crossing bank to bank plans {len:.0} m for a {span:.0} m span and ends {:.0} m off",
                        b.ebp,
                        b.x,
                        b.z,
                        dist(end, to)
                    ),
                );
            }
        }
    }

    // ---- garrisons --------------------------------------------------------------------
    // Infantry ground any player can walk to.
    for b in &w.world_buildings {
        let (hw, hd) = b.footprint_half_extents();
        if b.half_w < 0.5 || b.half_d < 0.5 || b.num_slots == 0 || b.max_hp <= 0.0 {
            a.find(
                "garrison",
                format!("house {} at ({:.0}, {:.0}) has footprint {hw:.1} x {hd:.1} m, {} slots, {:.0} hp", b.id, b.x, b.z, b.num_slots, b.max_hp),
            );
        }
        let doors = w.garrison_doors(b.id);
        a.house_doors += doors.len();
        // A house no team can walk up to (a set piece ringed by water or cliffs) is not a
        // trap: nobody gets in, so nobody has to get out.
        let reachable: Vec<usize> = (0..exits.len())
            .filter(|&pid| w.garrison_reachable_from(b.id, exits[pid]))
            .collect();
        if reachable.is_empty() {
            a.houses_cut_off += 1;
            continue;
        }
        // Stepping out toward each HQ that can reach the house must land on ground that
        // HQ's team walks on.
        for pid in reachable {
            let e = exits[pid];
            match w.garrison_exit_spot(b.id, e) {
                Some((x, z))
                    if reach[pid][0].contains(x, z) && !w.nav_grid().is_foot_wall_world(x, z) => {}
                spot => {
                    a.find(
                        "garrison",
                        format!(
                            "house {} at ({:.0}, {:.0}) ({hw:.1} x {hd:.1} m): a squad leaving toward player {pid}'s HQ is put at {spot:?}, ground that player cannot walk on",
                            b.id, b.x, b.z
                        ),
                    );
                    break;
                }
            }
        }
    }

    // ---- wall and solid-prop coverage -------------------------------------------------
    let cover_ids: BTreeSet<u32> = w.map().cover.objects.iter().map(|o| o.entity_id).collect();
    let house_ids: BTreeSet<u32> = w.world_buildings.iter().map(|b| b.entity_id).collect();
    let bridge_ids: BTreeSet<u32> = w.bridges.iter().map(|b| b.entity_id).collect();
    let mut missing_walls: BTreeMap<String, usize> = BTreeMap::new();
    let stamped: BTreeMap<u32, poz2_sim::NavSolid> = w
        .nav_grid()
        .solids()
        .iter()
        .map(|s| (s.entity_id, *s))
        .collect();
    let mut unstamped: BTreeMap<String, Vec<(f32, f32)>> = BTreeMap::new();
    for ent in &placed {
        let Some(facts) = ebps.facts(&ent.ebp_name) else {
            continue;
        };
        let stem = poz2_map::walls::prop_stem(&ent.ebp_name);
        // A wall piece that is no cover (a pipe, a container) stands as a solid prop.
        let is_wall = poz2_map::retail_wall_prop(&ent.ebp_name).is_some()
            && (cover_ids.contains(&ent.id) || poz2_map::standing_solid_prop(&ent.ebp_name).is_none());
        if (facts.wall || facts.vaultable)
            && facts.impass_land
            && !is_wall
            && !stamped.contains_key(&ent.id)
        {
            *missing_walls.entry(stem.clone()).or_default() += 1;
        }
        if !facts.impass_land
            || is_wall
            || cover_ids.contains(&ent.id)
            || house_ids.contains(&ent.id)
            || bridge_ids.contains(&ent.id)
        {
            continue;
        }
        // Retail blocks this prop and the sim knows nothing of it: does its centre stand
        // on ground the sim lets a soldier walk?
        let (x, z) = (ent.pos[0], ent.pos[2]);
        if x.abs() > half.0 || z.abs() > half.1 {
            continue;
        }
        *a.solids_placed.entry(stem.clone()).or_default() += 1;
        // Milestone 64c: a prop of the solid table stands on the grid as its own box.
        if let Some(solid) = stamped.get(&ent.id) {
            *a.solids_stamped.entry(stem.clone()).or_default() += 1;
            if !w
                .nav_grid()
                .is_blocked_world_for(solid.x, solid.z, NavAgent::Infantry)
            {
                unstamped.entry(stem).or_default().push((solid.x, solid.z));
            }
            continue;
        }
        if facts.point {
            a.point_solids += 1;
            continue;
        }
        if w.nav_grid().is_blocked_world_for(x, z, NavAgent::Infantry) {
            continue;
        }
        let e = a
            .open_solids
            .entry(stem)
            .or_insert((0, facts.simbox, facts.crushable));
        e.0 += 1;
    }
    for (stem, at) in unstamped {
        a.find("solid-table", format!("{stem}: {} stamped piece(s) leave their own centre walkable, first at ({:.0}, {:.0})", at.len(), at[0].0, at[0].1));
    }
    let open: Vec<(String, usize)> = a
        .open_solids
        .iter()
        .map(|(stem, v)| (stem.clone(), v.0))
        .collect();
    for (stem, n) in open {
        a.find("solid-table", format!("{stem} ({n} placed on walkable ground) is a retail solid prop missing from RETAIL_SOLID_PROPS"));
    }
    for (stem, n) in missing_walls {
        a.find(
            "wall-table",
            format!("{stem} ({n} placed) is a retail wall piece missing from RETAIL_WALL_PROPS"),
        );
    }
    Ok(a)
}

/// Every house of one map, tried by a real squad: set down a few metres off, ordered in,
/// ordered out, and walked back to where it started. Returns `(houses tried, failures)`.
/// A house fails when the squad never gets in (within 40 s), comes out on ground it
/// cannot stand on, or cannot walk away afterwards. Houses no squad can walk up to (an
/// island set piece) are not tried. `M62_TRACE_HOUSE=<house id>` prints that trial.
fn garrison_trials(
    vfs: &Vfs,
    stats: &ArmyStatsDb,
    scenario_path: &str,
) -> anyhow::Result<(usize, Vec<String>)> {
    use poz2_sim::{SIM_TICK_HZ, SimCommand, SquadRole};
    let map = ScenarioMap::load_from_vfs(vfs, scenario_path)?;
    let mut w = audit_world(vfs, stats, map);
    w.continue_after_victory = true;
    w.squads.clear();
    let me = 0usize;
    let home = hq_exit(&w, me);
    let reach = w
        .nav_grid()
        .reach_from_for(home.0, home.1, NavAgent::Infantry);
    let hz = SIM_TICK_HZ as u64;
    let trace: Option<u32> = std::env::var("M62_TRACE_HOUSE")
        .ok()
        .and_then(|t| t.parse().ok());
    let men = w
        .stats
        .get_for_faction(w.players[me].faction, SquadRole::LineInfantry)
        .models;
    let houses: Vec<(u32, f32, f32, f32)> = w
        .world_buildings
        .iter()
        // A hold smaller than the squad on trial turns it away, as it should.
        .filter(|b| !b.destroyed && b.num_slots > 0 && b.holds_men(men))
        .map(|b| {
            let (hw, hd) = b.footprint_half_extents();
            (b.id, b.x, b.z, hw.hypot(hd))
        })
        .collect();
    let mut tried = 0usize;
    let mut fails = Vec::new();
    for (bid, bx, bz, r) in houses {
        // The nearest ground the home team can walk to, 5 to 9 m off the walls.
        let start = (0..48)
            .map(|k| {
                let ang = (k % 16) as f32 * std::f32::consts::TAU / 16.0;
                let d = r + 5.0 + (k / 16) as f32 * 2.0;
                (bx + ang.sin() * d, bz + ang.cos() * d)
            })
            .find(|p| {
                reach.contains(p.0, p.1)
                    && !w
                        .nav_grid()
                        .is_blocked_world_for(p.0, p.1, NavAgent::Infantry)
                    && !w.nav_grid().is_foot_wall_world(p.0, p.1)
            });
        let Some(start) = start else { continue };
        if !w.garrison_reachable_from(bid, start) {
            if trace.is_some() {
                println!(
                    "house {bid} at ({bx:.1}, {bz:.1}) cannot be reached from ({:.1}, {:.1})",
                    start.0, start.1
                );
            }
            continue;
        }
        tried += 1;
        // One squad at a time: the last one leaves the field and gives its population back.
        w.squads.clear();
        w.players[me].popcap_used = 0;
        for b in w.world_buildings.iter_mut() {
            b.occupants.clear();
        }
        let bp = w
            .stats
            .get_for_faction(w.players[me].faction, SquadRole::LineInfantry)
            .clone();
        let Some(id) = w.spawn_blueprint(me as u8, bp) else {
            anyhow::bail!(
                "{scenario_path}: no squad could be fielded for the trial of house {bid}"
            );
        };
        if let Some(sq) = w.squads.get_mut(&id) {
            sq.x = start.0;
            sq.z = start.1;
        }
        let show = trace == Some(bid);
        let heal = |w: &mut SimWorld| {
            if let Some(sq) = w.squads.get_mut(&id) {
                let hp = sq.hp_per_model;
                sq.model_hps.iter_mut().for_each(|h| *h = hp);
                sq.current_model_hp = hp;
                sq.suppression = 0.0;
            }
        };
        w.apply_commands(
            me as u8,
            &[SimCommand::Garrison {
                squad_id: id,
                building_id: bid,
            }],
        );
        let mut inside = false;
        for _ in 0..40 * hz {
            w.step();
            heal(&mut w);
            let Some(sq) = w.squads.get(&id) else { break };
            if show {
                println!(
                    "in  t{} at ({:.2}, {:.2}) garrisoned {:?} waypoints {:?}",
                    w.tick, sq.x, sq.z, sq.garrisoned_in, sq.waypoints
                );
            }
            if sq.garrisoned_in == Some(bid) {
                inside = true;
                break;
            }
        }
        let Some(sq) = w.squads.get(&id) else {
            fails.push(format!(
                "house {bid} at ({bx:.0}, {bz:.0}): the squad sent in from ({:.0}, {:.0}) is gone",
                start.0, start.1
            ));
            continue;
        };
        if !inside {
            fails.push(format!(
                "house {bid} at ({bx:.0}, {bz:.0}): a squad sent in from ({:.1}, {:.1}) is not inside after 40 s; it stands at ({:.1}, {:.1}), next waypoint {:?}, doors {:?}",
                start.0,
                start.1,
                sq.x,
                sq.z,
                sq.target_pos,
                w.garrison_doors(bid)
            ));
            continue;
        }
        w.apply_commands(me as u8, &[SimCommand::Ungarrison { squad_id: id }]);
        for _ in 0..2 * hz {
            w.step();
            heal(&mut w);
            if w.squads.get(&id).is_none_or(|s| s.garrisoned_in.is_none()) {
                break;
            }
        }
        let Some(sq) = w.squads.get(&id) else {
            continue;
        };
        let out = (sq.x, sq.z);
        let nav = w.nav_grid();
        if sq.garrisoned_in.is_some()
            || !w.can_stand_beside_houses(out.0, out.1)
            || nav.is_foot_wall_world(out.0, out.1)
        {
            fails.push(format!(
                "house {bid} at ({bx:.0}, {bz:.0}): a squad ordered out is {} at ({:.1}, {:.1}), on ground it cannot stand on",
                if sq.garrisoned_in.is_some() { "still inside" } else { "put" },
                out.0,
                out.1
            ));
            continue;
        }
        let planned = route_len(
            out,
            &nav.find_path_for(out.0, out.1, start.0, start.1, NavAgent::Infantry),
        );
        w.apply_commands(
            me as u8,
            &[SimCommand::Move {
                squad_id: id,
                x: start.0,
                z: start.1,
                facing: None,
            }],
        );
        let limit = ((planned / 3.0 * 2.0 + 20.0) as u64) * hz;
        let mut back = false;
        for _ in 0..limit {
            w.step();
            heal(&mut w);
            let Some(sq) = w.squads.get(&id) else { break };
            if show {
                println!(
                    "out t{} at ({:.2}, {:.2}) waypoints {:?}",
                    w.tick, sq.x, sq.z, sq.waypoints
                );
            }
            if dist((sq.x, sq.z), start) <= 3.0 {
                back = true;
                break;
            }
        }
        if !back {
            let here = w.squads.get(&id).map_or(out, |s| (s.x, s.z));
            fails.push(format!(
                "house {bid} at ({bx:.0}, {bz:.0}): a squad that came out at ({:.1}, {:.1}) cannot walk the {planned:.0} m back to ({:.1}, {:.1}); it stands at ({:.1}, {:.1})",
                out.0, out.1, start.0, start.1, here.0, here.1
            ));
        }
    }
    Ok((tried, fails))
}

/// The units that walk and drive each map's tour ([`walk_tours`]).
const WALKERS: [&str; 4] = [
    "infantry",
    "light tank (T-70)",
    "medium tank (T-34/76)",
    "heavy tank",
];
/// A walker has arrived within this distance of where it was sent (m). A squad's centre
/// may settle a little way off its goal when its men take cover there.
const WALK_ARRIVE_M: f32 = 5.0;

/// One leg a walker failed.
#[derive(Debug, Clone)]
struct WalkFail {
    detail: String,
}

/// Drive real units over the map: from each team's first HQ an infantry squad, a T-70, a
/// T-34/76 and a heavy tank (IS-2 for team 0, Tiger for team 1) tour every capture point,
/// drive into the enemy's base and come home, one leg after another, on the live sim
/// (movement, formations, wall holds, crush, vehicle steering). A leg fails when the unit
/// has not arrived after twice the time its planned route takes plus 30 s: a stuck squad,
/// a stuck vehicle or a route that leads nowhere. Returns `(legs walked, failures)`.
fn walk_tours(
    vfs: &Vfs,
    stats: &ArmyStatsDb,
    scenario_path: &str,
) -> anyhow::Result<(usize, Vec<String>)> {
    use poz2_sim::{SIM_TICK_HZ, SimCommand, SquadRole, UnitVariant};
    let mut legs = 0usize;
    let mut fails: Vec<WalkFail> = Vec::new();
    let map = ScenarioMap::load_from_vfs(vfs, scenario_path)?;
    // Each unit has the map to itself: one world per team and unit, so a tank parked on
    // a point never stands in the next one's way.
    for (side, k) in (0..2usize).flat_map(|side| (0..WALKERS.len()).map(move |k| (side, k))) {
        let mut w = audit_world(vfs, stats, map.clone());
        w.continue_after_victory = true;
        let Some(me) = w.players.iter().position(|p| p.team as usize == side) else {
            continue;
        };
        let Some(foe) = w.players.iter().position(|p| p.team as usize != side) else {
            continue;
        };
        // Nobody else on the field: the tour is about the ground, not a fight.
        w.squads.clear();
        let home = hq_exit(&w, me);
        let away = hq_exit(&w, foe);
        let bp = match k {
            0 => w
                .stats
                .get_for_faction(w.players[me].faction, SquadRole::LineInfantry)
                .clone(),
            1 => poz2_sim::variant_blueprint(&w.stats, UnitVariant::T70),
            2 => w.stats.soviet_t34.clone(),
            _ if side == 0 => w.stats.soviet_is2.clone(),
            _ => w.stats.german_tiger.clone(),
        };
        struct Walker {
            id: u32,
            name: &'static str,
            agent: NavAgent,
            goals: Vec<(String, (f32, f32))>,
            next: usize,
            from: (f32, f32),
            deadline: u64,
            planned: f32,
        }
        let mut walkers: Vec<Walker> = Vec::new();
        {
            let Some(id) = w.spawn_blueprint(me as u8, bp) else {
                continue;
            };
            let agent = w.squads[&id].nav_agent();
            let start = (w.squads[&id].x, w.squads[&id].z);
            let reach = w.nav_grid().reach_from_for(start.0, start.1, agent);
            // Nearest point first, then the next nearest to that, and so on.
            let mut todo: Vec<(String, (f32, f32))> = w
                .points
                .iter()
                .map(|p| (format!("{:?} point {}", p.kind, p.id), (p.x, p.z)))
                .collect();
            let mut at = start;
            let mut goals = Vec::new();
            while !todo.is_empty() {
                let i = (0..todo.len())
                    .min_by(|&a, &b| dist(at, todo[a].1).total_cmp(&dist(at, todo[b].1)))
                    .unwrap_or(0);
                let (label, p) = todo.remove(i);
                let near = if agent.is_infantry() {
                    CAPTURE_STAND_M - 1.0
                } else {
                    VEHICLE_POINT_REACH_M
                };
                if let Some(spot) = reach_within(&reach, p.0, p.1, near) {
                    goals.push((label, spot));
                    at = spot;
                }
            }
            for (label, p) in [
                ("the enemy HQ exit".to_string(), away),
                ("its own HQ exit".to_string(), home),
            ] {
                if let Some(spot) = reach_within(&reach, p.0, p.1, 4.0) {
                    goals.push((label, spot));
                }
            }
            walkers.push(Walker {
                id,
                name: WALKERS[k],
                agent,
                goals,
                next: 0,
                from: start,
                deadline: 0,
                planned: 0.0,
            });
        }
        let hz = SIM_TICK_HZ as f32;
        let mut trace_last: Option<(Option<(f32, f32)>, usize)> = None;
        loop {
            // Hand out the next leg to every walker that is between legs.
            let mut busy = false;
            for wk in &mut walkers {
                if wk.next >= wk.goals.len() {
                    continue;
                }
                busy = true;
                if wk.deadline != 0 {
                    continue;
                }
                let goal = wk.goals[wk.next].1;
                let Some(sq) = w.squads.get(&wk.id) else {
                    continue;
                };
                wk.from = (sq.x, sq.z);
                let speed = sq.speed.max(1.0);
                let path = w
                    .nav_grid()
                    .find_path_for(wk.from.0, wk.from.1, goal.0, goal.1, wk.agent);
                wk.planned = route_len(wk.from, &path);
                wk.deadline = w.tick + ((wk.planned / speed * 2.0 + 30.0) * hz) as u64;
                w.apply_commands(
                    me as u8,
                    &[SimCommand::Move {
                        squad_id: wk.id,
                        x: goal.0,
                        z: goal.1,
                        facing: None,
                    }],
                );
            }
            if !busy {
                break;
            }
            w.step();
            for wk in &mut walkers {
                if wk.next >= wk.goals.len() || wk.deadline == 0 {
                    continue;
                }
                let goal = wk.goals[wk.next].1;
                // Debug: `M62_TRACE_WALK=<side>:<walker>:<goal label>` prints that leg.
                if let Ok(t) = std::env::var("M62_TRACE_WALK") {
                    let want: Vec<&str> = t.splitn(3, ':').collect();
                    if want.len() == 3
                        && want[0] == side.to_string()
                        && want[1] == k.to_string()
                        && wk.goals[wk.next].0.contains(want[2])
                        && let Some(sq) = w.squads.get(&wk.id)
                    {
                        let state = (sq.target_pos, sq.waypoints.len());
                        if trace_last != Some(state) || w.tick.is_multiple_of(40) {
                            println!(
                                "t{} at ({:.2}, {:.2}) speed {:.2} target {:?} waypoints {:?} order {:?}",
                                w.tick,
                                sq.x,
                                sq.z,
                                sq.cur_speed,
                                sq.target_pos,
                                sq.waypoints,
                                sq.order
                            );
                            trace_last = Some(state);
                            if let Some((tx, tz)) = sq.target_pos {
                                let nav = w.nav_grid();
                                let (dx, dz) = (tx - sq.x, tz - sq.z);
                                let d = (dx * dx + dz * dz).sqrt().max(1e-3);
                                let step = (sq.cur_speed.max(1.0)) / 20.0;
                                let n = (sq.x + dx / d * step, sq.z + dz / d * step);
                                let agent = sq.nav_agent();
                                println!(
                                    "    here blocked {} next ({:.2},{:.2}) blocked {} crosses {} house {} wallcell here {} next {}",
                                    nav.is_blocked_world_for(sq.x, sq.z, agent),
                                    n.0,
                                    n.1,
                                    nav.is_blocked_world_for(n.0, n.1, agent),
                                    nav.foot_step_crosses((sq.x, sq.z), n),
                                    nav.is_house_world(n.0, n.1),
                                    nav.is_foot_wall_world(sq.x, sq.z),
                                    nav.is_foot_wall_world(n.0, n.1),
                                );
                                let ahead = (sq.x + dx / d * 1.0, sq.z + dz / d * 1.0);
                                println!(
                                    "    1 m ahead ({:.2},{:.2}) probe {:?}; waypoint cell blocked {}; leg clear {}",
                                    ahead.0,
                                    ahead.1,
                                    w.motion_probe(wk.id, ahead.0, ahead.1),
                                    nav.is_blocked_world_for(tx, tz, agent),
                                    nav.leg_clear_for((sq.x, sq.z), (tx, tz), agent),
                                );
                            }
                        }
                    }
                }
                let Some(sq) = w.squads.get_mut(&wk.id) else {
                    fails.push(WalkFail {
                        detail: format!("{} of team {side} died on its tour", wk.name),
                    });
                    wk.next = wk.goals.len();
                    continue;
                };
                // The enemy base's bunkers shoot; the tour is about the ground.
                let hp = sq.hp_per_model;
                sq.model_hps.iter_mut().for_each(|h| *h = hp);
                sq.current_model_hp = hp;
                sq.suppression = 0.0;
                sq.suppression_status = poz2_sim::SuppressionStatus::Normal;
                let here = (sq.x, sq.z);
                if !(here.0.is_finite() && here.1.is_finite()) {
                    fails.push(WalkFail {
                        detail: format!(
                            "{} of team {side} has a position that is no number",
                            wk.name
                        ),
                    });
                    wk.next = wk.goals.len();
                    continue;
                }
                let arrived = dist(here, goal) <= WALK_ARRIVE_M;
                if !arrived && w.tick < wk.deadline {
                    continue;
                }
                legs += 1;
                if !arrived {
                    let next = sq.target_pos;
                    let rest: Vec<(f32, f32)> = sq.waypoints.iter().take(3).copied().collect();
                    let order = format!("{:?}", sq.order);
                    let speed = sq.cur_speed;
                    let nav = w.nav_grid();
                    let why = match next {
                        None => "it has no next waypoint".to_string(),
                        Some(t) => format!(
                            "next waypoint ({:.1}, {:.1}) then {rest:?}; that step is blocked {}, crosses a wall {}; it stands in a wall {}, on blocked ground {}; order {order}, speed {speed:.1}",
                            t.0,
                            t.1,
                            nav.step_blocked_for(here.0, here.1, t.0, t.1, wk.agent),
                            nav.foot_step_crosses(here, t),
                            nav.is_foot_wall_world(here.0, here.1),
                            nav.is_blocked_world_for(here.0, here.1, wk.agent),
                        ),
                    };
                    fails.push(WalkFail {
                        detail: format!(
                            "{} of team {side} sent from ({:.0}, {:.0}) to {} at ({:.0}, {:.0}), a planned {:.0} m, stands at ({:.1}, {:.1}) {:.0} m short: {why}",
                            wk.name,
                            wk.from.0,
                            wk.from.1,
                            wk.goals[wk.next].0,
                            goal.0,
                            goal.1,
                            wk.planned,
                            here.0,
                            here.1,
                            dist(here, goal)
                        ),
                    });
                    let Some(sq) = w.squads.get_mut(&wk.id) else {
                        continue;
                    };
                    // Carry on from the goal, so one bad leg does not fail the rest.
                    sq.x = goal.0;
                    sq.z = goal.1;
                    sq.waypoints.clear();
                    sq.target_pos = None;
                }
                wk.next += 1;
                wk.deadline = 0;
            }
        }
    }
    Ok((legs, fails.into_iter().map(|f| f.detail).collect()))
}

/// A text picture of the nav grid round `(cx, cz)`, north (+z) up, one character per cell:
/// `~` terrain the scenario itself blocks, `H` a house, `#` a blocked prop cell, `h` a cell
/// that stops infantry only (hedgerow), `v` one that stops a light tank only, `|` a wall
/// piece, `=` a bridge deck, `.` open ground. Debug aid for audit findings.
pub fn nav_picture(w: &SimWorld, cx: f32, cz: f32, radius: f32) -> String {
    let nav = w.nav_grid();
    let (nw, nh) = nav.dims();
    let (cw, ch) = (w.playable_width / nw as f32, w.playable_height / nh as f32);
    let n = (radius / cw.min(ch)).ceil() as i32;
    let mut out = String::new();
    for dz in (-n..=n).rev() {
        for dx in -n..=n {
            let (x, z) = (cx + dx as f32 * cw, cz + dz as f32 * ch);
            let terrain =
                w.map().impass.as_ref().is_some_and(|im| {
                    !im.is_passable_world(x, z, w.playable_width, w.playable_height)
                });
            let on_bridge = w.bridges.iter().any(|b| !b.destroyed && b.contains(x, z));
            let c = if dx == 0 && dz == 0 {
                '+'
            } else if nav.is_house_world(x, z) {
                'H'
            } else if on_bridge {
                if !nav.is_blocked_world_for(x, z, NavAgent::Infantry) {
                    '='
                } else if terrain {
                    'X'
                } else {
                    'x'
                }
            } else if terrain {
                '~'
            } else if nav.is_blocked_world_for(x, z, NavAgent::HeavyTracked)
                && nav.is_blocked_world_for(x, z, NavAgent::Infantry)
            {
                '#'
            } else if nav.is_blocked_world_for(x, z, NavAgent::Infantry) {
                'h'
            } else if nav.is_foot_wall_world(x, z) {
                '|'
            } else if nav.is_blocked_world_for(x, z, NavAgent::LightTracked) {
                'v'
            } else {
                '.'
            };
            out.push(c);
        }
        out.push('\n');
    }
    out
}

/// Debug: for every bridge prop placed on any multiplayer scenario, how much of its box
/// lies on ground the scenario leaves passable when the span is taken along the prop's
/// local z axis and along its local x axis, with the blueprint's simbox.
pub fn bridge_axes(vfs: &Vfs) -> anyhow::Result<()> {
    let mut ebps = EbpIndex::build(vfs);
    let mut rows: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in poz2_map::scan_all_mp_maps(vfs, None) {
        let Ok(map) = ScenarioMap::load_from_vfs(vfs, &m.scenario_path) else {
            continue;
        };
        let Some(im) = map.impass.as_ref() else {
            continue;
        };
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        for ent in &map.placed_entities {
            let Some((stem, half_width, half_len, _)) = poz2_sim::retail_bridge(&ent.ebp_name)
            else {
                continue;
            };
            let facts = ebps.facts(&ent.ebp_name).unwrap_or_default();
            let unit = |v: [f32; 3]| {
                let l = (v[0] * v[0] + v[2] * v[2]).sqrt().max(1e-3);
                (v[0] / l, v[2] / l, l)
            };
            let (zx, zz, zl) = unit(ent.basis_z);
            let (xx, xz, xl) = unit(ent.basis_x);
            let open = |ax: (f32, f32), hl: f32, hw: f32| {
                let (mut n, mut ok) = (0, 0);
                for i in -10..=10 {
                    for j in -2..=2 {
                        let (a, c) = (i as f32 / 10.0 * hl, j as f32 / 2.0 * hw * 0.6);
                        let (x, z) = (
                            ent.pos[0] + ax.0 * a - ax.1 * c,
                            ent.pos[2] + ax.1 * a + ax.0 * c,
                        );
                        n += 1;
                        ok += usize::from(im.is_passable_world(x, z, pw, ph));
                    }
                }
                ok as f32 / n as f32
            };
            let stem_short = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
            rows.entry(stem.to_string()).or_default().push(format!(
                "{stem_short:<44} at ({:>6.0}, {:>6.0}) |x| {xl:.2} |z| {zl:.2}  open along z {:.2}, along x {:.2}  simbox {:.2} x {:.2} x {:.2}",
                ent.pos[0],
                ent.pos[2],
                open((zx, zz), half_len, half_width),
                open((xx, xz), half_len, half_width),
                facts.simbox[0],
                facts.simbox[1],
                facts.simbox[2]
            ));
        }
    }
    for (stem, list) in rows {
        println!("{stem}: {} placed", list.len());
        for l in list {
            println!("    {l}");
        }
    }
    Ok(())
}

/// Print the source rows of [`poz2_map::RETAIL_SOLID_PROPS`] as the installed game has
/// them ([`poz2_sim::movement::solid_props::retail_solid_verdict`]), sorted by stem; what was left out and
/// why goes to stderr.
fn solid_table(vfs: &Vfs) {
    use poz2_sim::movement::solid_props::{
        in_solid_table_scope, retail_solid_verdict, solid_row_source, SolidVerdict,
    };
    let folders = poz2_map::EbpFolderIndex::build(vfs);
    let mut rows: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    for e in vfs.iter() {
        let p = e.vfs_path.as_str();
        if !in_solid_table_scope(p) {
            continue;
        }
        let Some(rgd) = vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let stem = poz2_map::walls::prop_stem(p);
        let line = match retail_solid_verdict(&stem, &rgd.root, folders.folder_of(&stem)) {
            None => continue,
            Some(SolidVerdict::Row(facts)) => solid_row_source(&stem, &facts),
            Some(SolidVerdict::Covered(skip)) => {
                *skipped.entry(skip.label()).or_default() += 1;
                format!("SKIP {}", skip.label())
            }
            Some(SolidVerdict::OddFlags(flags)) => format!("ODD crush flags {flags:?}"),
        };
        rows.entry(stem).or_default().insert(line);
    }
    let mut n = 0;
    for (stem, lines) in &rows {
        // Maps name a prop by its file stem: two blueprints that share one must agree.
        if lines.len() > 1 || lines.iter().any(|l| l.starts_with("ODD")) {
            eprintln!("CONFLICT {stem}: {lines:?}");
        }
        if let Some(row) = lines.iter().find(|l| l.starts_with("    (")) {
            println!("{row}");
            n += 1;
        }
    }
    eprintln!("{n} rows; left to other rules: {skipped:?}");
}

/// Print the source rows of [`poz2_map::RETAIL_PROP_CRUSH`] as the installed game has them
/// ([`poz2_sim::movement::prop_durability::retail_prop_facts`]), sorted by stem.
fn prop_crush_table(vfs: &Vfs) {
    use poz2_sim::movement::prop_durability::{
        in_prop_table_scope, prop_row_source, retail_prop_facts,
    };
    let folders = poz2_map::EbpFolderIndex::build(vfs);
    // Maps name a prop by its file stem: of blueprints that share one, the first path counts.
    let mut rows: BTreeMap<String, (String, String)> = BTreeMap::new();
    for e in vfs.iter() {
        let p = e.vfs_path.as_str();
        if !in_prop_table_scope(p) {
            continue;
        }
        let Some(rgd) = vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let stem = poz2_map::walls::prop_stem(p);
        let Some(facts) = retail_prop_facts(&stem, &rgd.root, folders.folder_of(&stem)) else {
            continue;
        };
        let row = (p.to_string(), prop_row_source(&stem, &facts));
        match rows.get_mut(&stem) {
            Some(old) if old.0 <= row.0 => {}
            Some(old) => *old = row,
            None => {
                rows.insert(stem, row);
            }
        }
    }
    for (_, row) in rows.values() {
        println!("{row}");
    }
    eprintln!("{} rows", rows.len());
}

/// Audit the whole ranked pool, or the maps whose stem contains `only`.
pub fn run(
    vfs: &Vfs,
    stats: &ArmyStatsDb,
    only: Option<&str>,
    verbose: bool,
    json_out: Option<&std::path::Path>,
    picture: Option<(f32, f32, f32)>,
    walk: bool,
) -> anyhow::Result<bool> {
    let pool = ranked_pool(vfs);
    // `M62_BRIDGE_AXES=1`: list every bridge prop with its span axis instead of auditing.
    if std::env::var_os("M62_BRIDGE_AXES").is_some() {
        bridge_axes(vfs)?;
        return Ok(true);
    }
    // `M64C_SOLID_TABLE=1`: print the rows of `poz2_map::RETAIL_SOLID_PROPS` from the
    // installed game instead of auditing.
    if std::env::var_os("M64C_SOLID_TABLE").is_some() {
        solid_table(vfs);
        return Ok(true);
    }
    // `PROP_CRUSH_TABLE=1`: the same for `poz2_map::RETAIL_PROP_CRUSH`.
    if std::env::var_os("PROP_CRUSH_TABLE").is_some() {
        prop_crush_table(vfs);
        return Ok(true);
    }
    // `VEHICLE_CRUSH_TABLE=1`: the same for `RETAIL_VEHICLE_CRUSH` of the simulation.
    if std::env::var_os("VEHICLE_CRUSH_TABLE").is_some() {
        poz2_sim::vehicles::vehicle_crush_table::print_vehicle_crush_table(vfs);
        return Ok(true);
    }
    // `WALK_DECK_TABLE=1`: the same for `poz2_map::decks_table::RETAIL_WALK_DECKS`.
    if std::env::var_os("WALK_DECK_TABLE").is_some() {
        crate::walk_decks::print_table(vfs);
        return Ok(true);
    }
    if let Some((x, z, r)) = picture {
        for (path, stem, _) in &pool {
            if only.is_some_and(|q| !stem.contains(q)) {
                continue;
            }
            let w = audit_world(vfs, stats, ScenarioMap::load_from_vfs(vfs, path)?);
            println!("{stem}: nav round ({x:.0}, {z:.0}), north up");
            print!("{}", nav_picture(&w, x, z, r));
            // `M62_PROBE=x0,z0,x1,z1[,retreat]`: one rifle squad of player `M62_PROBE_PLAYER`
            // (default 0) set down at the first point and sent to the second, tick by tick.
            if let Ok(p) = std::env::var("M62_PROBE") {
                let parts: Vec<&str> = p.split(',').collect();
                let v: Vec<f32> = parts.iter().filter_map(|t| t.trim().parse().ok()).collect();
                if v.len() >= 4 {
                    let retreat = parts.last().is_some_and(|t| t.trim() == "retreat");
                    let me: usize = std::env::var("M62_PROBE_PLAYER")
                        .ok()
                        .and_then(|t| t.parse().ok())
                        .unwrap_or(0);
                    let mut w = audit_world(vfs, stats, ScenarioMap::load_from_vfs(vfs, path)?);
                    w.continue_after_victory = true;
                    w.squads.clear();
                    let bp = w
                        .stats
                        .get_for_faction(w.players[me].faction, poz2_sim::SquadRole::LineInfantry)
                        .clone();
                    if let Some(id) = w.spawn_blueprint(me as u8, bp) {
                        if let Some(sq) = w.squads.get_mut(&id) {
                            sq.x = v[0];
                            sq.z = v[1];
                        }
                        let plan =
                            w.nav_grid()
                                .find_path_for(v[0], v[1], v[2], v[3], NavAgent::Infantry);
                        println!("probe plan {plan:?}");
                        let cmd = if retreat {
                            poz2_sim::SimCommand::Retreat { squad_id: id }
                        } else {
                            poz2_sim::SimCommand::Move {
                                squad_id: id,
                                x: v[2],
                                z: v[3],
                                facing: None,
                            }
                        };
                        w.apply_commands(me as u8, &[cmd]);
                        let mut last = None;
                        for _ in 0..600 {
                            w.step();
                            let Some(sq) = w.squads.get(&id) else { break };
                            let state = (sq.target_pos, sq.waypoints.len());
                            if last != Some(state)
                                || w.tick.is_multiple_of(40)
                                || std::env::var("M62_PROBE_ALL").is_ok()
                            {
                                println!(
                                    "t{} at ({:.2}, {:.2}) speed {:.2} retreating {} waypoints {:?}",
                                    w.tick, sq.x, sq.z, sq.cur_speed, sq.retreating, sq.waypoints
                                );
                                last = Some(state);
                            }
                            if sq.target_pos.is_none() {
                                break;
                            }
                        }
                        // Where it ended: what holds it there.
                        if let Some(sq) = w.squads.get(&id) {
                            let (x, z) = (sq.x, sq.z);
                            for (dx, dz) in
                                [(0.0, 0.0), (0.0, 0.5), (0.5, 0.0), (0.0, -0.5), (-0.5, 0.0)]
                            {
                                println!(
                                    "probe end ({:.2}, {:.2}): motion {:?}",
                                    x + dx,
                                    z + dz,
                                    w.motion_probe(id, x + dx, z + dz)
                                );
                            }
                            for (dx, dz, r) in w.foot_keep_out_discs(id) {
                                if dist((x, z), (dx, dz)) < r + 6.0 {
                                    println!(
                                        "probe keep-out disc ({dx:.2}, {dz:.2}) radius {r:.2}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if let Ok(c) = std::env::var("M62_CELL") {
                let v: Vec<f32> = c.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                if v.len() >= 2 {
                    let nav = w.nav_grid();
                    for (agent, name) in AGENTS {
                        println!(
                            "cell ({}, {}) {name}: blocked {}; path from picture centre {:?}",
                            v[0],
                            v[1],
                            nav.is_blocked_world_for(v[0], v[1], agent),
                            nav.find_path_for(x, z, v[0], v[1], agent)
                        );
                    }
                }
            }
            for pt in &w.points {
                if dist((pt.x, pt.z), (x, z)) < r * 1.5 {
                    println!(
                        "point {} {:?} at ({:.2}, {:.2})",
                        pt.id, pt.kind, pt.x, pt.z
                    );
                }
            }
            for b in &w.bridges {
                if dist((b.x, b.z), (x, z)) < r * 1.5 {
                    let cover = w
                        .map()
                        .cover
                        .objects
                        .iter()
                        .find(|o| o.entity_id == b.entity_id);
                    println!(
                        "bridge {} {} at ({:.1}, {:.1}) yaw {:.2} half_len {:.1} half_width {:.1}; cover prop {:?}",
                        b.id,
                        b.ebp,
                        b.x,
                        b.z,
                        b.yaw,
                        b.half_len,
                        b.half_width,
                        cover.map(|o| (o.destructible, o.half_len, o.half_depth, o.level))
                    );
                }
            }
            for fw in w.nav_grid().foot_walls() {
                if dist((fw.x, fw.z), (x, z)) < r {
                    let name = w
                        .map()
                        .placed_entities
                        .iter()
                        .find(|e| e.id == fw.entity_id)
                        .map_or("?", |e| e.ebp_name.as_str());
                    println!(
                        "wall {} at ({:.1}, {:.1}) along ({:.2}, {:.2}) half {:.2} x {:.2} vaultable {} {}",
                        fw.entity_id,
                        fw.x,
                        fw.z,
                        fw.tangent_x,
                        fw.tangent_z,
                        fw.half_len,
                        fw.half_depth,
                        fw.vaultable,
                        name
                    );
                }
            }
            for b in &w.world_buildings {
                if dist((b.x, b.z), (x, z)) < r * 1.5 {
                    let (hw, hd) = b.footprint_half_extents();
                    println!(
                        "house {} at ({:.1}, {:.1}) {hw:.1} x {hd:.1} yaw {:.2} doors {:?}",
                        b.id,
                        b.x,
                        b.z,
                        b.footprint_yaw,
                        w.garrison_doors(b.id)
                    );
                }
            }
        }
        return Ok(true);
    }
    let mut ebps = EbpIndex::build(vfs);
    let mut audits = Vec::new();
    for (path, stem, _) in &pool {
        if only.is_some_and(|q| !stem.contains(q)) {
            continue;
        }
        audits.push(audit_map(vfs, stats, &mut ebps, path)?);
    }
    if walk {
        // Each map's tours run on their own world: one thread per map, a dozen at a time.
        let paths: Vec<String> = audits.iter().map(|a| a.scenario_path.clone()).collect();
        let mut results: Vec<anyhow::Result<(usize, Vec<String>)>> = Vec::new();
        for chunk in paths.chunks(12) {
            let part: Vec<_> = std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|p| s.spawn(move || walk_tours(vfs, stats, p)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("walk tour panicked"))
                    .collect()
            });
            results.extend(part);
        }
        for (a, r) in audits.iter_mut().zip(results) {
            let (legs, fails) = r?;
            a.walk_legs = legs;
            for f in fails {
                a.find("walk", f);
            }
        }
        // And a squad goes into and out of every house.
        let mut results: Vec<anyhow::Result<(usize, Vec<String>)>> = Vec::new();
        for chunk in paths.chunks(12) {
            let part: Vec<_> = std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|p| s.spawn(move || garrison_trials(vfs, stats, p)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("garrison trial panicked"))
                    .collect()
            });
            results.extend(part);
        }
        for (a, r) in audits.iter_mut().zip(results) {
            let (tried, fails) = r?;
            a.houses_tried = tried;
            for f in fails {
                a.find("house", f);
            }
        }
    }
    println!(
        "Ranked map audit: {} of {} ranked maps",
        audits.len(),
        pool.len()
    );
    println!(
        "{:<40} {:<12} {:>9} {:>2} {:>3} {:>5} {:>5} {:>4} {:>3} {:>5}  findings",
        "map", "brackets", "size", "pl", "pts", "walls", "props", "hold", "br", "route"
    );
    let mut solids: BTreeMap<String, (usize, usize, [f32; 3], bool)> = BTreeMap::new();
    for a in &audits {
        let kinds: BTreeMap<&str, usize> = a.findings.iter().fold(BTreeMap::new(), |mut m, f| {
            *m.entry(f.check).or_default() += 1;
            m
        });
        println!(
            "{:<40} {:<12} {:>4.0}x{:<4.0} {:>2} {:>3} {:>5} {:>5} {:>4} {:>3} {:>5}  {}",
            a.stem,
            a.brackets,
            a.playable.0,
            a.playable.1,
            a.players,
            a.points,
            a.wall_pieces,
            a.cover_props,
            a.houses,
            a.bridges,
            a.routes_planned,
            if kinds.is_empty() {
                "clean".to_string()
            } else {
                kinds
                    .iter()
                    .map(|(k, n)| format!("{k} {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        );
        let shown = if verbose { a.findings.len() } else { 6 };
        for f in a.findings.iter().take(shown) {
            println!("    [{}] {}", f.check, f.detail);
        }
        if a.findings.len() > shown {
            println!("    ... {} more (--verbose)", a.findings.len() - shown);
        }
        for (stem, (n, simbox, crushable)) in &a.open_solids {
            let e = solids
                .entry(stem.clone())
                .or_insert((0, 0, *simbox, *crushable));
            e.0 += n;
            e.1 += 1;
        }
    }
    if !solids.is_empty() {
        let total: usize = solids.values().map(|v| v.0).sum();
        println!(
            "\nRetail-impassable props the sim lets infantry walk through: {} stems, {total} placed",
            solids.len()
        );
        let mut rows: Vec<_> = solids.iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.0));
        for (stem, (n, maps, sb, crushable)) in
            rows.iter().take(if verbose { usize::MAX } else { 25 })
        {
            println!(
                "    {stem:<48} {n:>5} placed on {maps:>2} maps, simbox {:.2} x {:.2} x {:.2}{}",
                sb[0],
                sb[1],
                sb[2],
                if *crushable { ", crushable" } else { "" }
            );
        }
    }
    let stamped_stems: BTreeSet<&String> = audits
        .iter()
        .flat_map(|a| a.solids_stamped.keys())
        .collect();
    println!(
        "\nRetail solid props standing on the nav grid: {} pieces of {} stems; {} capture points and objective buildings are left to the flag ring",
        audits.iter().map(|a| a.solid_pieces).sum::<usize>(),
        stamped_stems.len(),
        audits.iter().map(|a| a.point_solids).sum::<usize>(),
    );
    if verbose {
        let mut by_stem: BTreeMap<&String, (usize, usize)> = BTreeMap::new();
        for a in &audits {
            for (stem, n) in &a.solids_stamped {
                let e = by_stem.entry(stem).or_default();
                e.0 += n;
                e.1 += 1;
            }
        }
        let mut rows: Vec<_> = by_stem.into_iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.0));
        for (stem, (n, maps)) in rows {
            let tier = poz2_map::retail_solid_prop(stem).map(|p| p.tier);
            println!("    {stem:<48} {n:>5} stamped on {maps:>2} maps, {tier:?}");
        }
    }
    let total: usize = audits.iter().map(|a| a.findings.len()).sum();
    println!(
        "\nRanked map audit: {} maps, {} players seated, {} points, {} wall pieces, {} holds ({} doors), {} bridges, {} routes planned, {} legs walked, {} houses entered and left ({} cut off by water or cliffs); {} finding(s) on {} map(s)",
        audits.len(),
        audits.iter().map(|a| a.players).sum::<usize>(),
        audits.iter().map(|a| a.points).sum::<usize>(),
        audits.iter().map(|a| a.wall_pieces).sum::<usize>(),
        audits.iter().map(|a| a.houses).sum::<usize>(),
        audits.iter().map(|a| a.house_doors).sum::<usize>(),
        audits.iter().map(|a| a.bridges).sum::<usize>(),
        audits.iter().map(|a| a.routes_planned).sum::<usize>(),
        audits.iter().map(|a| a.walk_legs).sum::<usize>(),
        audits.iter().map(|a| a.houses_tried).sum::<usize>(),
        audits.iter().map(|a| a.houses_cut_off).sum::<usize>(),
        total,
        audits.iter().filter(|a| !a.findings.is_empty()).count()
    );
    if let Some(path) = json_out {
        std::fs::write(path, serde_json::to_string_pretty(&audits)?)?;
        println!("wrote {}", path.display());
    }
    Ok(total == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Milestone 62: the static audit of every retail ranked map (spawns, base exits, capture
    /// points, cross-map routes, bridges, garrison doors, wall coverage) finds nothing.
    /// Skipped (with a note) on a machine without the game. `M62_AUDIT_ONLY=<stem>` narrows
    /// it to the maps whose file stem contains that text.
    #[test]
    fn live_ranked_pool_audit_is_clean() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|d| Vfs::mount(&d, "english").ok())
        else {
            eprintln!("no local Company of Heroes 2 install: ranked map audit skipped");
            return;
        };
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        let only = std::env::var("M62_AUDIT_ONLY").ok();
        assert_eq!(
            ranked_pool(&vfs).len(),
            poz2_map::RETAIL_AUTOMATCH_LINEUP.len(),
            "every map of the ranked pool is installed"
        );
        let clean =
            run(&vfs, &stats, only.as_deref(), true, None, None, false).expect("the audit ran");
        assert!(clean, "the ranked map audit has findings (printed above)");
    }
}
