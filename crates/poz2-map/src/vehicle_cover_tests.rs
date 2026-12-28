//! The cover of a wreck or parked vehicle the map places lies along the outside of its
//! turned hull, the box the sim keeps soldiers out of, never across it (BUG-640).
use crate::portable_math::PortableMath;
use super::*;

/// What the sim keeps between a hull and a soldier's centre
/// (`poz2_sim::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M`).
const SOLDIER_CLEARANCE_M: f32 = 0.45;
const SIDE_M: f32 = 128.0;

/// `ebp_name` at `(x, z)`, turned by `yaw` and scaled by `scale`.
fn placed(id: u32, ebp_name: &str, (x, z): (f32, f32), yaw: f32, scale: f32) -> PlacedEntity {
    let (s, c) = yaw.psin_cos();
    PlacedEntity {
        id,
        ebp_name: ebp_name.into(),
        basis_x: [c * scale, 0.0, -s * scale],
        basis_y: [0.0, scale, 0.0],
        basis_z: [s * scale, 0.0, c * scale],
        pos: [x, 0.0, z],
    }
}

/// The cover grid of a map that paints no cover of its own.
fn cover_of(placed: &[PlacedEntity]) -> CoverGrid {
    // An empty Relic Chunky v3 file: 36 bytes of header, 28 a chunk header.
    let mut file = b"Relic Chunky\r\n\x1a\0".to_vec();
    for word in [3u32, 1, 36, 28, 1] {
        file.extend_from_slice(&word.to_le_bytes());
    }
    let chunky = ChunkyFile::parse(&file).expect("empty chunky file");
    build_cover_grid(&chunky, placed, SIDE_M, SIDE_M, None)
}

/// `(along, across)` of `(x, z)` in the frame of a hull at `at` heading `yaw`.
fn hull_local(at: (f32, f32), yaw: f32, x: f32, z: f32) -> (f32, f32) {
    let (s, c) = yaw.psin_cos();
    let (dx, dz) = (x - at.0, z - at.1);
    (dx * s + dz * c, dx * c - dz * s)
}

const YAWS: [f32; 6] = [0.0, 0.6, std::f32::consts::FRAC_PI_2, 2.4, -0.9, -2.8];

#[test]
fn a_wrecks_cover_line_is_its_turned_hull() {
    let at = (6.0, -9.0);
    for name in ["map_object_panzeriv", "map_object_stugiii_long"] {
        let row = retail_vehicle_prop(name).expect("vehicle row");
        assert!(row.half_len > row.half_width + 1.0, "{name} is long");
        for yaw in YAWS {
            for scale in [1.0f32, 1.2] {
                let grid = cover_of(&[placed(7, name, at, yaw, scale)]);
                let [o] = &grid.objects[..] else {
                    panic!("one cover object, got {:?}", grid.objects);
                };
                let what = format!("{name} yaw {yaw} scale {scale}: {o:?}");
                let (s, c) = yaw.psin_cos();
                // Along the hull, not across it, with the normal out of its flank.
                assert!((o.tangent_x - s).abs() < 1e-5, "{what}");
                assert!((o.tangent_z - c).abs() < 1e-5, "{what}");
                let dot = o.tangent_x * o.normal_x + o.tangent_z * o.normal_z;
                assert!(dot.abs() < 1e-5, "{what}");
                assert!((o.half_len - row.half_len * scale).abs() < 1e-4, "{what}");
                assert!((o.half_depth - row.half_width * scale).abs() < 1e-4, "{what}");
            }
        }
    }
}

#[test]
fn nobody_in_a_wrecks_cover_stands_in_its_hull() {
    let (at, name) = ((6.0, -9.0), "map_object_panzeriv");
    let row = retail_vehicle_prop(name).expect("vehicle row");
    let (hl, hw) = (row.half_len, row.half_width);
    for yaw in YAWS {
        let grid = cover_of(&[placed(7, name, at, yaw, 1.0)]);
        let (s, c) = yaw.psin_cos();
        // From both flanks, both ends and a corner.
        for (along, across) in [
            (0.0, hw + 1.0),
            (0.0, -hw - 1.0),
            (hl + 1.0, 0.0),
            (-hl - 1.0, 0.0),
            (hl + 0.5, hw + 0.5),
        ] {
            let (x, z) = (at.0 + s * along + c * across, at.1 + c * along - s * across);
            let slots = grid.compute_formation(x, z, 0.0, false, 5, SIDE_M, SIDE_M);
            assert_eq!(slots.len(), 5);
            for p in &slots {
                let (a, b) = hull_local(at, yaw, p.x, p.z);
                assert!(
                    a.abs() >= hl + SOLDIER_CLEARANCE_M || b.abs() >= hw + SOLDIER_CLEARANCE_M,
                    "yaw {yaw} from ({along}, {across}): a man {a:.2} along, {b:.2} across"
                );
            }
        }
    }
}

/// The cover object and [`ScenarioMap::map_vehicle_props`], which the sim builds its hulls
/// from, are the same box on every ranked map; a wall still runs along its own x axis.
#[test]
fn live_every_map_wrecks_cover_is_the_hull_the_sim_reads() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None)
        .ok()
        .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
    else {
        return;
    };
    let mut hulls = 0;
    for m in scan_official_mp_maps(&vfs, None) {
        if !m.is_automatch() {
            continue;
        }
        let map = ScenarioMap::load_from_vfs(&vfs, &m.scenario_path).expect("load map");
        let cover: HashMap<u32, &CoverObject> =
            map.cover.objects.iter().map(|o| (o.entity_id, o)).collect();
        for p in map.map_vehicle_props() {
            let Some(o) = cover.get(&p.entity_id) else {
                assert_eq!(p.cover_level, 0, "{}: {} has no cover", m.scenario_path, p.ebp_name);
                continue;
            };
            hulls += 1;
            assert_eq!(
                (o.tangent_x, o.tangent_z, o.half_len, o.half_depth),
                (p.yaw.psin(), p.yaw.pcos(), p.half_len, p.half_width),
                "{}: {} {}",
                m.scenario_path,
                p.ebp_name,
                p.entity_id
            );
        }
    }
    eprintln!("{hulls} vehicle props give cover along their hull");
    assert!(hulls > 1000, "{hulls}");
}

#[test]
fn a_wall_still_runs_along_its_own_x_axis() {
    let yaw = 0.6f32;
    let grid = cover_of(&[placed(8, "sandbag_wall_01", (0.0, 0.0), yaw, 1.0)]);
    let o = grid.objects.first().expect("sandbags give cover");
    assert!((o.tangent_x - yaw.pcos()).abs() < 1e-5 && (o.tangent_z + yaw.psin()).abs() < 1e-5);
}
