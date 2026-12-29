//! Issue #118: roads and decals run under a deck that lies flush on the ground, not through it.
use super::*;

/// Points a third of a metre apart on the level, upward faces of `tris`.
fn deck_points(tris: &[[Vec3; 3]]) -> Vec<Vec3> {
    const STEP: f32 = 0.33;
    let mut out = Vec::new();
    for t in tris {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        if n.y.abs() < 0.97 * n.length() || n.length() < 0.1 {
            continue;
        }
        let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        for i in (lo.x / STEP).ceil() as i32..=(hi.x / STEP).floor() as i32 {
            for j in (lo.z / STEP).ceil() as i32..=(hi.z / STEP).floor() as i32 {
                let (x, z) = (i as f32 * STEP, j as f32 * STEP);
                if let Some(y) = height_on(t, x, z) {
                    out.push(Vec3::new(x, y, z));
                }
            }
        }
    }
    out
}

/// Height of the triangle at `(x, z)`, or `None` beside it.
fn height_on(t: &[Vec3; 3], x: f32, z: f32) -> Option<f32> {
    let cross = |a: Vec3, b: Vec3| (b.x - a.x) * (z - a.z) - (b.z - a.z) * (x - a.x);
    let w = [cross(t[1], t[2]), cross(t[2], t[0]), cross(t[0], t[1])];
    let sum: f32 = w.iter().sum();
    if sum.abs() < 1e-6 || w.iter().any(|v| v / sum < 0.0) {
        return None;
    }
    Some((t[0].y * w[0] + t[1].y * w[1] + t[2].y * w[2]) / sum)
}

/// A bridge deck that ends flush with the ground has the road under it. Hamburg's swing
/// bridges stand 5 to 7 cm over the quay, and a road lifted 6 cm came up through their aprons
/// in stretched triangles.
#[test]
fn live_no_road_comes_up_through_a_flush_bridge_deck() {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
        eprintln!("skip flush decks: CoH2 install missing");
        return;
    };
    let vfs = Vfs::mount(&dir, "english").expect("mount CoH2 VFS");
    let index = BlueprintArtIndex::build(&vfs);
    let mut decks: HashMap<String, Vec<[Vec3; 3]>> = HashMap::new();
    let mut flush_maps = 0;
    for name in ["8p_port_of_hamburg/", "4p_trois_pont/", "2p_deutz/", "2p_crossing_in_the_woods/", "4p_wolfheze/"] {
        let Ok(map) = poz2_map::ScenarioMap::load_from_vfs(&vfs, name) else { continue };
        // Deck points by square metre: what is seen from above there, hand's widths over the ground.
        let mut flush: HashMap<(i32, i32), Vec<(Vec3, bool)>> = HashMap::new();
        for p in map.placed_entities.iter().filter(|p| p.ebp_name.contains("bridge")) {
            let tris = decks.entry(p.ebp_name.clone()).or_insert_with(|| match load_prop_art(&vfs, &index, &p.ebp_name) {
                PropArt::Drawn(m) => model_triangles(&m),
                _ => Vec::new(),
            });
            let Some(bounds) = placed_prop_bounds(p, Vec3::ZERO, Vec3::ONE) else { continue };
            let placed: Vec<[Vec3; 3]> = tris.iter().map(|t| t.map(|v| bounds.transform.transform_point(v))).collect();
            for at in deck_points(&placed) {
                let over = at.y - map.heightfield.sample_world(at.x, at.z);
                if (0.045..0.08).contains(&over) {
                    flush.entry((at.x.floor() as i32, at.z.floor() as i32)).or_default().push((at, false));
                }
            }
        }
        let overlays = crate::terrain::load_terrain_overlays(&map, &vfs);
        for batch in overlays.ribbons.iter().chain(&overlays.decals) {
            for t in batch.indices.as_chunks::<3>().0 {
                let t = t.map(|i| Vec3::from(batch.positions[i as usize]));
                let (lo, hi) = (t[0].min(t[1]).min(t[2]).floor(), t[0].max(t[1]).max(t[2]).floor());
                for cell in (lo.x as i32..=hi.x as i32).flat_map(|x| (lo.z as i32..=hi.z as i32).map(move |z| (x, z))) {
                    for (at, pierced) in flush.get_mut(&cell).into_iter().flatten() {
                        *pierced |= height_on(&t, at.x, at.z).is_some_and(|y| y > at.y);
                    }
                }
            }
        }
        let points: Vec<bool> = flush.values().flatten().map(|(_, pierced)| *pierced).collect();
        let pierced = points.iter().filter(|p| **p).count();
        eprintln!("{name}: {} flush deck points, {pierced} under a road or a decal", points.len());
        flush_maps += usize::from(points.len() > 100);
        // More than half of them at the old lift. What is left lies on broken ground at the
        // edge of a quay, where a road is lifted to clear it.
        assert!(pierced * 10 <= points.len(), "{name}: {pierced} of {}", points.len());
    }
    assert!(flush_maps >= 1, "no flush deck was looked at");
}

/// The low lift does not bury the roads instead: hardly any ground shows through them.
#[test]
fn live_the_ground_does_not_show_through_the_roads() {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
        eprintln!("skip buried roads: CoH2 install missing");
        return;
    };
    let vfs = Vfs::mount(&dir, "english").expect("mount CoH2 VFS");
    for name in ["8p_port_of_hamburg/", "4p_trois_pont/", "4p_wolfheze/"] {
        let Ok(map) = poz2_map::ScenarioMap::load_from_vfs(&vfs, name) else { continue };
        let overlays = crate::terrain::load_terrain_overlays(&map, &vfs);
        let (mut sunk, mut all) = (0.0, 0.0);
        for batch in &overlays.ribbons {
            for t in batch.indices.as_chunks::<3>().0 {
                let t = t.map(|i| Vec3::from(batch.positions[i as usize]));
                let area = (t[1] - t[0]).cross(t[2] - t[0]).length();
                for (u, v) in [(0.33, 0.33), (0.15, 0.15), (0.7, 0.15), (0.15, 0.7), (0.45, 0.1), (0.1, 0.45), (0.45, 0.45)] {
                    let at = t[0] * u + t[1] * v + t[2] * (1.0 - u - v);
                    all += area;
                    if at.y < map.heightfield.sample_world(at.x, at.z) {
                        sunk += area;
                    }
                }
            }
        }
        eprintln!("{name}: {:.3} % of the roads under the ground", sunk / all * 100.0);
        assert!(sunk < 0.006 * all, "{name}: {sunk} of {all}");
    }
}
