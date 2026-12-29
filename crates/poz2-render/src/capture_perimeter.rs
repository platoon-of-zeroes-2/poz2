//! How far the edge of a capture circle runs from its point.
//!
//! A squad takes a point from anywhere within the capture radius, whatever stands there: the
//! simulation asks for the distance and nothing else, and retail draws the whole circle. So does
//! this. The ring used to be walked outward from the point and stopped at the first blocked
//! step, so the pedestal of a flag swallowed all of it (issue #120), and a house or a river
//! bank bit pieces out of ground that does count. Only the edge of the map cuts it, because
//! nobody can stand past that.

use std::f32::consts::TAU;

/// Samples round a capture circle, about 0.6 m apart.
pub(crate) const CAPTURE_RING_SEGMENTS: usize = 96;
/// Least radius of a ring whose point lies right at the edge of the map (m).
const LEAST_RADIUS_M: f32 = 2.2;

/// The circle's radius at each of [`CAPTURE_RING_SEGMENTS`] headings (clockwise from `+Z`) round
/// `(cx, cz)`, on a map of `size` metres centred on the origin.
pub(crate) fn capture_perimeter_radii(size: (f32, f32), (cx, cz): (f32, f32), radius: f32) -> [f32; CAPTURE_RING_SEGMENTS] {
    // How far along `dir` a map `side` wide reaches from `at`.
    let to_edge = |at: f32, dir: f32, side: f32| {
        if dir.abs() < 1.0e-6 { f32::INFINITY } else { (side * 0.5 - at * dir.signum()) / dir.abs() }
    };
    std::array::from_fn(|i| {
        let (sin, cos) = (i as f32 / CAPTURE_RING_SEGMENTS as f32 * TAU).sin_cos();
        radius.min(to_edge(cx, sin, size.0).min(to_edge(cz, cos, size.1)).max(LEAST_RADIUS_M))
    })
}

#[cfg(test)]
mod tests {
    use poz2_vfs::Vfs;

    use super::*;
    use crate::fog::CAPTURE_RADIUS_M;

    #[test]
    fn a_ring_is_whole_inland_and_straight_along_the_edge_of_the_map() {
        let whole = CAPTURE_RADIUS_M;
        let inland = capture_perimeter_radii((200.0, 300.0), (12.0, -40.0), whole);
        assert!(inland.iter().all(|&r| r == whole), "{inland:?}");
        // Four metres from the +X edge.
        let ring = capture_perimeter_radii((200.0, 300.0), (96.0, 0.0), whole);
        for (i, r) in ring.iter().enumerate() {
            let (sin, _) = (i as f32 / CAPTURE_RING_SEGMENTS as f32 * TAU).sin_cos();
            assert!(sin * r <= 4.0 + 1e-3, "heading {i} leaves the map");
            assert!(*r == whole || (sin * r - 4.0).abs() < 1e-3, "heading {i} stops short of the edge");
        }
        assert_eq!(ring[CAPTURE_RING_SEGMENTS * 3 / 4], whole, "away from the edge it is whole");
    }

    /// Issue #142: the ring was drawn 0.4 m inside the circle the simulation counts in, so a
    /// squad took a point from outside the line. One man inside the drawn ring counts, on every
    /// side of the point; one man outside it does not.
    #[test]
    fn the_drawn_ring_is_where_the_sim_starts_to_count() {
        let mut w = crate::m20_replay_tests::flat_world(142);
        let id = w.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).unwrap();
        let (cx, cz) = (12.0, -40.0);
        let ring = capture_perimeter_radii((w.playable_width, w.playable_height), (cx, cz), CAPTURE_RADIUS_M);
        for (i, r) in ring.iter().enumerate().step_by(8) {
            let (sin, cos) = (i as f32 / CAPTURE_RING_SEGMENTS as f32 * TAU).sin_cos();
            for (off, counts) in [(-0.1, true), (0.1, false)] {
                // The first man at the line, the others straight behind him.
                let sq = w.squads.get_mut(&id).unwrap();
                (sq.x, sq.z, sq.facing_yaw) = (cx + sin * (r + off + 6.0), cz + cos * (r + off + 6.0), 0.0);
                sq.slot_offsets = (0..sq.models)
                    .map(|k| if k == 0 { (-sin * 6.0, -cos * 6.0) } else { (sin * k as f32, cos * k as f32) })
                    .collect();
                assert_eq!(poz2_sim::squad_in_capture_circle(sq, cx, cz), counts, "heading {i}, {off} m off the line");
            }
        }
    }

    /// Issue #120: no point of an installed official map has a ring that something on the
    /// ground bit into. Hamburg's southern victory point was drawn 2.2 m wide.
    #[test]
    fn live_every_official_point_has_its_whole_ring() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skip capture ring audit: CoH2 install missing");
            return;
        };
        let vfs = Vfs::mount(&dir, "english").expect("mount CoH2 VFS");
        let (mut maps, mut points, mut cut) = (0, 0, Vec::new());
        for entry in poz2_map::catalog::scan_official_mp_maps(&vfs, None) {
            let Ok(text) = vfs.read(&entry.scenario_path.replace(".sgb", ".info")) else { continue };
            let info = poz2_map::parse_info_lua(&String::from_utf8_lossy(&text));
            maps += 1;
            let size = (info.playable_width, info.playable_height);
            for p in info.points.iter().filter(|p| !p.ebp_name.contains("starting_position")) {
                points += 1;
                let ring = capture_perimeter_radii(size, (p.x, p.y), CAPTURE_RADIUS_M);
                let least = ring.iter().copied().fold(f32::MAX, f32::min);
                let room = (size.0 * 0.5 - p.x.abs()).min(size.1 * 0.5 - p.y.abs());
                if room >= CAPTURE_RADIUS_M {
                    assert_eq!(least, CAPTURE_RADIUS_M, "{} {} at {:.0} {:.0}", entry.scenario_path, p.ebp_name, p.x, p.y);
                } else {
                    cut.push(format!("{} {} room {room:.1} least {least:.1}", entry.scenario_path, p.ebp_name));
                }
                // Even in a corner of the map more than half of the circle is there.
                let whole = ring.iter().filter(|&&r| r == CAPTURE_RADIUS_M).count();
                assert!(whole * 2 > CAPTURE_RING_SEGMENTS, "{} {}: {whole} headings", entry.scenario_path, p.ebp_name);
            }
        }
        eprintln!("{points} points on {maps} maps, {} cut by the map's edge: {cut:#?}", cut.len());
        assert!(maps > 60 && points > 600, "{points} points on {maps} maps");
    }
}
