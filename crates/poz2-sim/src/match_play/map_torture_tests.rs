//! M73 Lane A: every shipped multiplayer map, checked for flooded bases and points, live
//! garrison hitpoints, doors a squad can walk to from a headquarters, a territory graph
//! whose supply actually cuts, and a legal base build for all five armies at every start.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_map::walls::prop_stem;

use crate::*;

const FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::UsForces,
    Faction::Okw,
    Faction::British,
];

/// Structures each army places in its own base: Soviet and Wehrmacht tier buildings,
/// US Forces officer posts, OKW headquarters trucks, British command posts.
fn base_kinds(faction: Faction) -> &'static [BuildingKind] {
    match faction {
        Faction::Soviet | Faction::Wehrmacht => &[
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ],
        Faction::UsForces | Faction::Okw => &[
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
        ],
        Faction::British => &[BuildingKind::Barracks, BuildingKind::MotorPool],
    }
}

fn point_label(kind: PointKind) -> &'static str {
    match kind {
        PointKind::Victory => "victory",
        PointKind::Fuel => "fuel",
        PointKind::Munition => "munitions",
        PointKind::Strategic => "strategic",
    }
}

/// Sectors `team` supplies when `owner` says who holds each sector, walking out from its HQs.
fn graph_supplied(
    team: u8,
    hqs: &[(u8, u8)],
    adj: &BTreeMap<u8, Vec<u8>>,
    owner: &impl Fn(u8) -> Option<u8>,
) -> BTreeSet<u8> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    for &(t, sector) in hqs {
        if t == team && sector != 0 && owner(sector) == Some(team) && seen.insert(sector) {
            queue.push_back(sector);
        }
    }
    while let Some(sector) = queue.pop_front() {
        let Some(next) = adj.get(&sector) else {
            continue;
        };
        for &nb in next {
            if owner(nb) == Some(team) && seen.insert(nb) {
                queue.push_back(nb);
            }
        }
    }
    seen
}

fn undirected(starts: &[u8], adj: &BTreeMap<u8, Vec<u8>>) -> BTreeSet<u8> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    for &sector in starts {
        if sector != 0 && seen.insert(sector) {
            queue.push_back(sector);
        }
    }
    while let Some(sector) = queue.pop_front() {
        let Some(next) = adj.get(&sector) else {
            continue;
        };
        for &nb in next {
            if nb != 0 && seen.insert(nb) {
                queue.push_back(nb);
            }
        }
    }
    seen
}

struct Tally {
    maps: usize,
    starts: usize,
    houses: usize,
    sectors: usize,
    points: usize,
    /// Headquarters the nearest water plane would call flooded, and the basin does not.
    plane_false: usize,
    base_sites: usize,
    cutoffs: usize,
    /// Garrison buildings the retail nav does not join to any headquarters (set pieces).
    cutoff_houses: usize,
    faults: Vec<String>,
}

fn audit_supply(stem: &str, w: &mut SimWorld, tally: &mut Tally) {
    let Some(terr) = w.map().territory.clone() else {
        tally.faults.push(format!("{stem}: no territory grid"));
        return;
    };
    let seats: Vec<(u8, f32, f32)> = w.players.iter().map(|p| (p.team, p.hq_x, p.hq_z)).collect();
    let (pw, ph) = (w.playable_width, w.playable_height);
    let hqs: Vec<(u8, u8)> = seats
        .iter()
        .map(|&(team, x, z)| (team, terr.sector_at_world(x, z, pw, ph)))
        .collect();
    let adj = terr.adjacency();
    tally.sectors += adj.len();
    let hq_set: BTreeSet<u8> = hqs.iter().map(|&(_, s)| s).filter(|&s| s != 0).collect();
    let reach = undirected(&hq_set.iter().copied().collect::<Vec<_>>(), &adj);
    for pt in &w.points {
        if pt.sector_id != 0 && !reach.contains(&pt.sector_id) {
            tally.faults.push(format!(
                "{stem}: {} point {} at ({:.0}, {:.0}) is in sector {} cut off from every HQ",
                point_label(pt.kind),
                pt.id,
                pt.x,
                pt.z,
                pt.sector_id
            ));
        }
    }
    for &sector in adj.keys() {
        if !reach.contains(&sector) {
            tally.faults.push(format!(
                "{stem}: territory sector {sector} is orphaned from every HQ"
            ));
        }
    }
    for pt in &mut w.points {
        pt.owner_team = Some(0);
        pt.capture_progress = 1.0;
        pt.capturing_team = None;
        pt.contested = false;
    }
    w.recompute_supply();
    let owner = |sector: u8| w.sector_owner(sector);
    for team in [0u8, 1] {
        let want = graph_supplied(team, &hqs, &adj, &owner);
        let got: BTreeSet<u8> = adj
            .keys()
            .copied()
            .filter(|&s| w.is_sector_supplied(team, s))
            .collect();
        if want != got {
            tally.faults.push(format!(
                "{stem}: team {team} supply {got:?} does not match the sector graph {want:?}"
            ));
        }
    }
    let full = graph_supplied(0, &hqs, &adj, &owner);
    let mut cut: Option<(u8, BTreeSet<u8>)> = None;
    for &sector in &full {
        if hq_set.contains(&sector) {
            continue;
        }
        let shrunk = graph_supplied(0, &hqs, &adj, &|s| {
            if s == sector { None } else { owner(s) }
        });
        let lost: BTreeSet<u8> = full
            .difference(&shrunk)
            .copied()
            .filter(|&s| s != sector)
            .collect();
        if !lost.is_empty() {
            cut = Some((sector, lost));
            break;
        }
    }
    let Some((sector, lost)) = cut else {
        return;
    };
    tally.cutoffs += 1;
    for pt in &mut w.points {
        if pt.sector_id == sector {
            pt.owner_team = None;
            pt.capture_progress = 0.0;
        }
    }
    w.recompute_supply();
    let owner = |s: u8| w.sector_owner(s);
    let want = graph_supplied(0, &hqs, &adj, &owner);
    let got: BTreeSet<u8> = adj
        .keys()
        .copied()
        .filter(|&s| w.is_sector_supplied(0, s))
        .collect();
    if want != got {
        tally.faults.push(format!(
            "{stem}: after decapping sector {sector}, supply {got:?} != graph {want:?}"
        ));
    }
    for s in &lost {
        if w.is_sector_supplied(0, *s) {
            tally.faults.push(format!(
                "{stem}: decapping sector {sector} left sector {s} supplied"
            ));
        }
    }
}

fn audit_map(stem: &str, vfs: &poz2_vfs::Vfs, db: &ArmyStatsDb, tally: &mut Tally) {
    let map = match ScenarioMap::load_from_vfs(vfs, stem) {
        Ok(map) => map,
        Err(err) => {
            tally.faults.push(format!("{stem}: does not load ({err})"));
            return;
        }
    };
    let teams = map.team_starting_positions();
    if teams[0].is_empty() || teams[1].is_empty() {
        tally.faults.push(format!("{stem}: a team has no start"));
        return;
    }
    let mut players = Vec::new();
    for _ in &teams[0] {
        players.push((0u8, Faction::Soviet));
    }
    for _ in &teams[1] {
        players.push((1u8, Faction::Wehrmacht));
    }
    tally.starts += players.len();
    let mut w = SimWorld::from_map_with_setup(map, db.clone(), &MatchSetup { seed: 73, players });
    w.enrich_world_buildings_from_vfs(vfs);
    tally.maps += 1;

    let seats: Vec<(u8, f32, f32)> = w.players.iter().map(|p| (p.id, p.hq_x, p.hq_z)).collect();
    let mask = w.map().water_mask();
    for &(id, x, z) in &seats {
        let below_plane = w
            .map()
            .water_plane_at(x, z)
            .is_some_and(|y| w.map().heightfield.sample_world(x, z) < y - 0.25);
        let wet = w.map().is_underwater(x, z, 0.2);
        if below_plane && !wet {
            tally.plane_false += 1;
        }
        if wet {
            tally.faults.push(format!(
                "{stem}: HQ {id} at ({x:.0}, {z:.0}) stands in water"
            ));
        }
        let mut deep = 0;
        for gz in -4i32..=4 {
            for gx in -4i32..=4 {
                if gx * gx + gz * gz > 16 {
                    continue;
                }
                let (sx, sz) = (x + gx as f32 * 4.0, z + gz as f32 * 4.0);
                if !w.point_in_player_base(id, sx, sz) {
                    continue;
                }
                if mask.depth_at(w.map(), sx, sz).is_some_and(|d| d >= 0.8) {
                    deep += 1;
                }
            }
        }
        if deep > 0 {
            tally.faults.push(format!(
                "{stem}: HQ {id} base sector has {deep} deep-water cells within 16 m"
            ));
        }
    }

    tally.points += w.points.len();
    let point_faults: Vec<String> = w
        .points
        .iter()
        .filter(|pt| w.map().is_underwater(pt.x, pt.z, 0.5))
        .filter(|pt| {
            !(-3i32..=3).any(|dz| {
                (-3i32..=3).any(|dx| {
                    let (x, z) = (pt.x + dx as f32 * 2.0, pt.z + dz as f32 * 2.0);
                    dx * dx + dz * dz <= 9
                        && !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry)
                        && !w.map().is_underwater(x, z, 0.5)
                })
            })
        })
        .map(|pt| {
            format!(
                "{stem}: {} point {} at ({:.0}, {:.0}) is submerged",
                point_label(pt.kind),
                pt.id,
                pt.x,
                pt.z
            )
        })
        .collect();
    tally.faults.extend(point_faults);

    let stems: HashMap<u32, String> = w
        .map()
        .placed_entities
        .iter()
        .map(|e| (e.id, prop_stem(&e.ebp_name)))
        .collect();
    let houses: Vec<(u32, u32, f32, f32, f32)> = w
        .world_buildings
        .iter()
        .map(|b| (b.id, b.entity_id, b.x, b.z, b.max_hp))
        .collect();
    tally.houses += houses.len();
    for (id, entity, bx, bz, max_hp) in &houses {
        let stem_b = stems.get(entity).map(String::as_str).unwrap_or("?");
        let panels = w.house_panels(*id);
        if panels.boxes.is_empty() {
            if (max_hp - 1000.0).abs() < 0.5 && stem_b != "wooden_guardpost_01" {
                tally.faults.push(format!(
                    "{stem}: {stem_b} at ({bx:.0}, {bz:.0}) fell back to 1000 HP"
                ));
            }
        } else {
            match panels.hitpoints() {
                Some(hp) if (max_hp - hp).abs() <= 0.5 && (hp - 1000.0).abs() > 0.5 => {}
                Some(hp) => tally.faults.push(format!(
                    "{stem}: {stem_b} has {max_hp:.0} HP, panel sum {hp:.0}"
                )),
                None => tally
                    .faults
                    .push(format!("{stem}: {stem_b} has panels and no panel health")),
            }
        }
        if stem_b.starts_with("boat_") {
            continue;
        }
        // A house the retail nav never joins to a headquarters is a set piece: nobody can be
        // sent in, so it is not a trap (the ranked-map audit counts these the same way).
        // One a squad can reach must set that squad down on dry ground the headquarters walks.
        let hq = seats
            .iter()
            .copied()
            .find(|&(_, hx, hz)| w.garrison_reachable_from(*id, (hx, hz)));
        let Some((_, hx, hz)) = hq else {
            tally.cutoff_houses += 1;
            continue;
        };
        match w.garrison_exit_spot(*id, (hx, hz)) {
            Some((x, z)) => {
                let blocked = w.nav.is_blocked_world_for(x, z, NavAgent::Infantry);
                let wall = w.nav.is_foot_wall_world(x, z);
                let depth = w.map().water_mask().depth_at(w.map(), x, z);
                // A ford the nav leaves open is ground. Deep water the nav also leaves open,
                // or a doorstep in a wall, is not.
                let wet = depth.is_some_and(|d| d >= 0.7) && !blocked;
                if blocked || wall || wet {
                    tally.faults.push(format!(
                        "{stem}: {stem_b} at ({bx:.0}, {bz:.0}) lets a squad out at ({x:.1}, {z:.1}): blocked {blocked}, wall {wall}, depth {depth:?}"
                    ));
                }
            }
            None => tally.faults.push(format!(
                "{stem}: {stem_b} at ({bx:.0}, {bz:.0}) has no exit toward its headquarters"
            )),
        }
    }

    let saved: Vec<Faction> = w.players.iter().map(|p| p.faction).collect();
    for (i, original) in saved.iter().copied().enumerate() {
        let id = w.players[i].id;
        let (hx, hz) = (w.players[i].hq_x, w.players[i].hq_z);
        let foot = w.nav.reach_from_for(hx, hz, NavAgent::Infantry);
        let truck = w.nav.reach_from_for(hx, hz, NavAgent::LightTracked);
        for faction in FACTIONS {
            w.players[i].faction = faction;
            let kinds = base_kinds(faction);
            let sites = w.base_sites_in_reach(id, kinds, &foot, Some(&truck));
            for (kind, site) in kinds.iter().zip(sites) {
                if site.is_some() {
                    tally.base_sites += 1;
                } else {
                    tally.faults.push(format!(
                        "{stem}: {faction:?} cannot place {kind:?} in the base at ({hx:.0}, {hz:.0})"
                    ));
                }
            }
        }
        w.players[i].faction = original;
    }

    audit_supply(stem, &mut w, tally);
}

/// All 44 automatch maps: water, houses, territory and a five-army base build.
#[test]
fn m73_forty_four_map_structural_torture_suite() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let db = ArmyStatsDb::defaults();
    let mut tally = Tally {
        maps: 0,
        starts: 0,
        houses: 0,
        sectors: 0,
        points: 0,
        plane_false: 0,
        base_sites: 0,
        cutoffs: 0,
        cutoff_houses: 0,
        faults: Vec::new(),
    };
    for (stem, _) in RETAIL_AUTOMATCH_LINEUP {
        audit_map(stem, &lv.vfs, &db, &mut tally);
    }
    eprintln!(
        "M73 Lane A: {} maps, {} starts, {} houses ({} set-piece), {} sectors, {} points, {} base sites, {} supply cutoffs, {} plane-false floods",
        tally.maps,
        tally.starts,
        tally.houses,
        tally.cutoff_houses,
        tally.sectors,
        tally.points,
        tally.base_sites,
        tally.cutoffs,
        tally.plane_false
    );
    assert_eq!(
        tally.maps,
        RETAIL_AUTOMATCH_LINEUP.len(),
        "every automatch map loaded"
    );
    // 1514 with the small thatched cottages (`poz2_map::CLOSED_HOUSES`).
    assert!(tally.houses >= 1477, "houses {}", tally.houses);
    assert_eq!(
        tally.base_sites,
        tally.starts * 16,
        "every army places every base structure at every start"
    );
    assert!(
        tally.plane_false >= 4,
        "the basin mask is not holding a rim (false floods {})",
        tally.plane_false
    );
    assert!(
        tally.cutoffs >= 1,
        "no map had a sector whose loss cuts supply"
    );
    let shown: Vec<_> = tally.faults.iter().take(40).cloned().collect();
    assert!(
        tally.faults.is_empty(),
        "{} map faults (showing {}):\n{}",
        tally.faults.len(),
        shown.len(),
        shown.join("\n")
    );
}
