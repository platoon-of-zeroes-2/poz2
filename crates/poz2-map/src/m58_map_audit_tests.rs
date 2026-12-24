//! Milestone 58: every ranked (automatch) map of the installed game, checked for the faults
//! players keep reporting one map at a time: a starting position, capture point or
//! reinforcement entry point that stands on blocked ground or is walled off from the rest
//! of the map, a start count that disagrees with the lobby, and territory sectors with no
//! point or with two. Every test returns early when the install is not mounted.
use super::*;
use crate::catalog::RETAIL_AUTOMATCH_LINEUP;
use std::collections::BTreeMap;

fn mount() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn load(vfs: &poz2_vfs::Vfs, stem: &str) -> Option<ScenarioMap> {
    ScenarioMap::load_from_vfs(vfs, &format!("/{stem}.sgb")).ok()
}

/// Connected regions of passable cells (4-neighbour): a label per cell (`u32::MAX` blocked)
/// and each region's cell count.
fn regions(im: &ImpassGrid) -> (Vec<u32>, Vec<usize>) {
    let mut label = vec![u32::MAX; im.cells.len()];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..im.cells.len() {
        if im.cells[start] != 0 || label[start] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let mut n = 0usize;
        label[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, z) = (i % im.width, i / im.width);
            let mut visit = |j: usize| {
                if im.cells[j] == 0 && label[j] == u32::MAX {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < im.width {
                visit(i + 1);
            }
            if z > 0 {
                visit(i - im.width);
            }
            if z + 1 < im.height {
                visit(i + im.width);
            }
        }
        sizes.push(n);
    }
    (label, sizes)
}

struct Reach<'a> {
    im: &'a ImpassGrid,
    label: Vec<u32>,
    main: u32,
    pw: f32,
    ph: f32,
}

impl Reach<'_> {
    fn new(map: &ScenarioMap) -> Option<Reach<'_>> {
        let im = map.impass.as_ref()?;
        let (label, sizes) = regions(im);
        let main = sizes.iter().enumerate().max_by_key(|(_, n)| **n)?.0 as u32;
        Some(Reach {
            im,
            label,
            main,
            pw: map.info.playable_width,
            ph: map.info.playable_height,
        })
    }

    /// Metres to the nearest cell of the main walkable region, searched out to `max_m`.
    fn dist_to_main(&self, wx: f32, wz: f32, max_m: f32) -> Option<f32> {
        let cell_w = self.pw / self.im.width as f32;
        let cell_h = self.ph / self.im.height as f32;
        let fx = (wx + self.pw * 0.5) / cell_w;
        let fz = (wz + self.ph * 0.5) / cell_h;
        let r = (max_m / cell_w.min(cell_h)).ceil() as i64;
        let mut best: Option<f32> = None;
        for dz in -r..=r {
            for dx in -r..=r {
                let (ix, iz) = (fx.floor() as i64 + dx, fz.floor() as i64 + dz);
                if ix < 0 || iz < 0 || ix >= self.im.width as i64 || iz >= self.im.height as i64 {
                    continue;
                }
                if self.label[iz as usize * self.im.width + ix as usize] != self.main {
                    continue;
                }
                let d = ((dx as f32 * cell_w).powi(2) + (dz as f32 * cell_h).powi(2)).sqrt();
                if d <= max_m && best.is_none_or(|b| d < b) {
                    best = Some(d);
                }
            }
        }
        best
    }
}

fn is_start(p: &MapPoint) -> bool {
    p.ebp_name
        .to_ascii_lowercase()
        .contains("starting_position")
}

fn is_capture_point(p: &MapPoint) -> bool {
    let n = p.ebp_name.to_ascii_lowercase();
    // `military_hospital`, `support_bay` and `watchtower` are capturable buildings that own
    // a sector of their own (Stalingrad's two, City 17 winter's four); the sim makes each a
    // strategic point.
    n.starts_with("territory_")
        || matches!(
            n.as_str(),
            "victory_point" | "military_hospital" | "support_bay" | "watchtower"
        )
}

/// A capture point's flag must be within this many metres of ground its capturers can
/// stand on (the retail capture radius is wider still).
const CAPTURE_REACH_M: f32 = 6.0;

/// Every fault of one map, as text.
fn faults(stem: &str, map: &ScenarioMap) -> Vec<String> {
    let mut out = Vec::new();
    let Some(reach) = Reach::new(map) else {
        return vec![format!("{stem}: no impass grid")];
    };
    let starts = map.starting_positions();
    if starts.len() as u32 != map.info.max_players {
        out.push(format!(
            "{stem}: {} starting positions for {} players",
            starts.len(),
            map.info.max_players
        ));
    }
    let teams = map.team_starting_positions();
    if teams[0].len() != teams[1].len() || teams[0].is_empty() {
        out.push(format!(
            "{stem}: teams start {} against {}",
            teams[0].len(),
            teams[1].len()
        ));
    }
    for (i, &(x, z)) in starts.iter().enumerate() {
        if reach.dist_to_main(x, z, 12.0).is_none() {
            out.push(format!(
                "{stem}: starting position {i} at ({x:.0}, {z:.0}) is cut off from the map"
            ));
        }
    }
    for p in map.info.points.iter().filter(|p| !is_start(p)) {
        if p.x.abs() > map.info.playable_width * 0.5 || p.y.abs() > map.info.playable_height * 0.5 {
            out.push(format!(
                "{stem}: {} at ({:.0}, {:.0}) lies outside the playable area",
                p.ebp_name, p.x, p.y
            ));
        } else if reach.dist_to_main(p.x, p.y, CAPTURE_REACH_M).is_none() {
            out.push(format!(
                "{stem}: {} at ({:.0}, {:.0}) cannot be reached",
                p.ebp_name, p.x, p.y
            ));
        }
    }
    let entries = map.authored_entry_points();
    for e in &entries {
        if e.edge_dist < 0.0 {
            continue; // off the playable area by design: units walk on from there
        }
        if reach.dist_to_main(e.x, e.z, 12.0).is_none() {
            out.push(format!(
                "{stem}: entry point {} at ({:.0}, {:.0}) is cut off from the map",
                e.entity_id, e.x, e.z
            ));
        }
    }
    if let Some(terr) = map.territory.as_ref() {
        // A base sector is shared by its team's starting positions; every other sector
        // has exactly one capture point.
        let mut per_sector: BTreeMap<u8, u32> = BTreeMap::new();
        let mut base_sectors = std::collections::BTreeSet::new();
        for p in &map.info.points {
            let s =
                terr.sector_at_world(p.x, p.y, map.info.playable_width, map.info.playable_height);
            if s == 0 {
                out.push(format!(
                    "{stem}: {} at ({:.0}, {:.0}) stands in no territory sector",
                    p.ebp_name, p.x, p.y
                ));
            } else if is_start(p) {
                base_sectors.insert(s);
            } else if is_capture_point(p) {
                *per_sector.entry(s).or_default() += 1;
            }
        }
        for (s, n) in &per_sector {
            if *n > 1 {
                out.push(format!(
                    "{stem}: territory sector {s} holds {n} capture points"
                ));
            }
        }
        for s in terr
            .adjacency()
            .keys()
            .filter(|s| **s != 0 && !per_sector.contains_key(s) && !base_sectors.contains(s))
        {
            out.push(format!("{stem}: territory sector {s} has no point"));
        }
    } else {
        out.push(format!("{stem}: no territory grid"));
    }
    out
}

#[test]
#[ignore = "diagnostic: every fault of every ranked map, and the vehicle-like props no table row covers"]
fn report_m58_ranked_map_faults() {
    let Some(vfs) = mount() else { return };
    let mut unknown: BTreeMap<String, (u32, String)> = BTreeMap::new();
    let mut names: BTreeMap<String, u32> = BTreeMap::new();
    for (stem, _) in RETAIL_AUTOMATCH_LINEUP {
        let Some(map) = load(&vfs, stem) else {
            eprintln!("FAULT {stem}: does not load");
            continue;
        };
        for f in faults(stem, &map) {
            eprintln!("FAULT {f}");
        }
        let entries = map.authored_entry_points();
        eprintln!(
            "MAP {stem}: {} players, {} points, {} entry points, {} vehicle props, {} entities",
            map.info.max_players,
            map.info.points.len(),
            entries.len(),
            map.map_vehicle_props().len(),
            map.placed_entities.len()
        );
        for p in &map.info.points {
            *names.entry(p.ebp_name.to_ascii_lowercase()).or_default() += 1;
        }
        for e in &map.placed_entities {
            let n = e.ebp_name.to_ascii_lowercase();
            let vehicle_like = [
                "wreck",
                "tank",
                "truck",
                "halftrack",
                "tractor",
                "plane",
                "vehicle",
                "car_",
                "_car",
                "jeep",
                "wagon",
                "train",
                "boat",
            ]
            .iter()
            .any(|k| n.contains(k));
            if vehicle_like && crate::vehicle_props::retail_vehicle_prop(&e.ebp_name).is_none() {
                let row = unknown.entry(n).or_insert((0, stem.to_string()));
                row.0 += 1;
            }
        }
    }
    for (n, c) in names {
        eprintln!("POINT {n}: {c}");
    }
    for (n, (c, first)) in unknown {
        eprintln!("UNKNOWN {n}: {c} (first on {first})");
    }
}

/// Faults the retail maps really have, which the game lives with: listed so a new one fails.
const KNOWN_FAULTS: &[&str] = &[];

#[test]
fn live_m58_every_ranked_map_has_reachable_starts_points_and_entries() {
    let Some(vfs) = mount() else { return };
    let mut bad = Vec::new();
    let mut maps = 0;
    for (stem, _) in RETAIL_AUTOMATCH_LINEUP {
        let Some(map) = load(&vfs, stem) else {
            bad.push(format!("{stem}: does not load"));
            continue;
        };
        maps += 1;
        // Both teams need a way on to the map for their reinforcements.
        let entries = map.authored_entry_points();
        let teams = map.team_starting_positions();
        let starts = map.starting_positions();
        for (t, team) in teams.iter().enumerate() {
            let served = entries.iter().any(|e| {
                starts
                    .get(e.nearest_start_idx)
                    .is_some_and(|s| team.contains(s))
            });
            if !entries.is_empty() && !served {
                bad.push(format!(
                    "{stem}: team {t} has no entry point near its starts"
                ));
            }
        }
        bad.extend(
            faults(stem, &map)
                .into_iter()
                .filter(|f| !KNOWN_FAULTS.contains(&f.as_str())),
        );
    }
    assert_eq!(maps, RETAIL_AUTOMATCH_LINEUP.len());
    assert!(
        bad.is_empty(),
        "{} ranked-map faults:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_regions_split_a_walled_grid() {
    // 5 x 3: a wall down column 2 leaves two regions of six cells.
    let mut cells = vec![0u8; 15];
    for z in 0..3 {
        cells[z * 5 + 2] = 1;
    }
    let im = ImpassGrid {
        width: 5,
        height: 3,
        cells,
    };
    let (label, sizes) = regions(&im);
    assert_eq!(sizes, vec![6, 6]);
    assert_eq!(label[0], 0);
    assert_eq!(label[4], 1);
    assert_eq!(label[2], u32::MAX);
}

#[test]
#[ignore = "diagnostic: the sectors of two maps that hold no capture point"]
fn report_m58_pointless_sectors() {
    let Some(vfs) = mount() else { return };
    for (stem, sectors) in [
        ("anotherstalingrad", vec![19u8, 20]),
        ("8p_coh2_city_17_winter_battlefield", vec![22, 23, 24, 25]),
        ("8p_coh2_city_17_spring_frontline", vec![]),
    ] {
        let map = load(&vfs, stem).unwrap();
        let terr = map.territory.as_ref().unwrap();
        let adj = terr.adjacency();
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        eprintln!(
            "SECTORS {stem}: {} sectors, playable {pw} x {ph}",
            adj.len()
        );
        for s in sectors {
            let cells = terr.sectors.iter().filter(|c| **c == s).count();
            let inside: Vec<String> = map
                .info
                .points
                .iter()
                .filter(|p| terr.sector_at_world(p.x, p.y, pw, ph) == s)
                .map(|p| p.ebp_name.clone())
                .collect();
            eprintln!(
                "SECTOR {stem} {s}: {cells} cells of {}, neighbours {:?}, points {inside:?}",
                terr.sectors.len(),
                adj.get(&s)
            );
        }
        for p in map
            .info
            .points
            .iter()
            .filter(|p| !is_start(p) && !is_capture_point(p))
        {
            eprintln!(
                "OTHER {stem}: {} at ({:.0}, {:.0}) sector {}",
                p.ebp_name,
                p.x,
                p.y,
                terr.sector_at_world(p.x, p.y, pw, ph)
            );
        }
    }
}
