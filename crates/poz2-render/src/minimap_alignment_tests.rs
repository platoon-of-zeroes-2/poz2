//! Every official map's picture against the ground itself, on an installed game: the roads, the
//! houses and trees, the slopes and the closed ground of the scenario, and the map's plain render,
//! each looked for in the picture at other places and sizes than the one it is drawn at.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::building_texture_audit::modded_vfs;
use poz2_map::catalog::{RETAIL_AUTOMATCH_LINEUP, scan_official_mp_maps};
use poz2_map::decode_minimap_tga;

/// Cells along the longer playable side.
const CELLS: usize = 192;
/// Cells the picture is pushed to each side, and the sizes it is tried at.
const REACH: usize = 8;
const SIZES: [f32; 11] = [0.90, 0.92, 0.94, 0.96, 0.98, 1.0, 1.02, 1.04, 1.06, 1.08, 1.10];

/// Pictures painted too freely for [`fits`], or, on Amilly Fields, with a frame that outweighs the
/// roads. Laid over the roads of their maps and looked at, they lie on them.
const CHECKED_BY_EYE: &[&str] = &[
    "2-4_langres_winter",
    "4p_prypiat_winter_frontline",
    "6p_lazenrath_ambush",
    "8p_coh2_city_17_winter_battlefield",
    "amilly_fields",
    "ponaryforest",
];

/// Pictures of which only one kind of ground is read, and that faintly: [`lies_right`] would take
/// it for chance.
const FAINT: &[&str] = &[
    "2p_crossing_in_the_woods",
    "2p_kholodnaya_ferma_battlefield",
    "2p_road_to_ligneuville",
    "4p_elst_outskirts",
    "4p_moscow_outskirts_frontline",
    "4p_poltawa",
    "4p_road_to_kharkov",
    "langres",
];

#[derive(Clone)]
struct Grid {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Grid {
    fn new(w: usize, h: usize, at: impl Fn(usize, usize) -> f32) -> Self {
        Self { w, h, v: (0..w * h).map(|i| at(i % w, i / w)).collect() }
    }

    /// Mean over a box of `r` cells to each side, clipped at the border.
    fn blurred(&self, r: usize) -> Self {
        let mut sums = vec![0.0f32; (self.w + 1) * (self.h + 1)];
        let n = self.w + 1;
        for y in 0..self.h {
            let mut row = 0.0;
            for x in 0..self.w {
                row += self.v[y * self.w + x];
                sums[(y + 1) * n + x + 1] = sums[y * n + x + 1] + row;
            }
        }
        Self::new(self.w, self.h, |x, y| {
            let (x0, y0) = (x.saturating_sub(r), y.saturating_sub(r));
            let (x1, y1) = ((x + r + 1).min(self.w), (y + r + 1).min(self.h));
            let sum = sums[y1 * n + x1] - sums[y0 * n + x1] - sums[y1 * n + x0] + sums[y0 * n + x0];
            sum / ((x1 - x0) * (y1 - y0)) as f32
        })
    }

    fn steps(&self) -> Self {
        Self::new(self.w, self.h, |x, y| {
            let at = |x: usize, y: usize| self.v[y.min(self.h - 1) * self.w + x.min(self.w - 1)];
            (at(x + 1, y) - at(x.saturating_sub(1), y)).hypot(at(x, y + 1) - at(x, y.saturating_sub(1)))
        })
    }

    /// Against its own neighbourhood, so that a painted frame counts for no more than a road.
    fn levelled(&self) -> Self {
        let around = self.blurred(12);
        let floor = 1.0e-3 + self.v.iter().copied().fold(0.0, f32::max) * 1.0e-3;
        Self::new(self.w, self.h, |x, y| {
            let i = y * self.w + x;
            (self.v[i] / (around.v[i] + floor)).min(4.0)
        })
    }
}

/// Red, green and blue of a picture.
type Light = [Grid; 3];

fn light(img: &PlateSource) -> Light {
    [0, 1, 2].map(|c| Grid::new(img.width, img.height, |x, y| f32::from(img.rgba[(y * img.width + x) * 4 + c])))
}

/// What there is to see in `rect` of a picture, `nx` × `nz` cells and `rim` more all round: the
/// edges of any colour.
fn seen(light: &Light, rect: PlateRect, (nx, nz): (usize, usize), rim: usize) -> Grid {
    let (cw, ch) = (rect.w / nx as f32, rect.h / nz as f32);
    let clamp = |at: f32, n: usize| (at.max(0.0) as usize).min(n - 1);
    let edges = light.each_ref().map(|colour| {
        Grid::new(nx + 2 * rim, nz + 2 * rim, |x, y| {
            let mut sum = 0.0;
            for k in 0..9 {
                let u = rect.x0 + (x as f32 - rim as f32 + ((k % 3) as f32 + 0.5) / 3.0) * cw;
                let v = rect.y0 + (y as f32 - rim as f32 + ((k / 3) as f32 + 0.5) / 3.0) * ch;
                sum += colour.v[clamp(v, colour.h) * colour.w + clamp(u, colour.w)];
            }
            sum
        })
        .steps()
    });
    let [r, g, b] = &edges;
    Grid::new(r.w, r.h, |x, y| {
        let i = y * r.w + x;
        r.v[i].max(g.v[i]).max(b.v[i])
    })
    .levelled()
}

/// The ground of `map` in the same cells, by what a picture may show of it.
fn ground(map: &ScenarioMap, (nx, nz): (usize, usize)) -> Vec<(&'static str, Grid)> {
    let (pw, ph) = (map.info.playable_width, map.info.playable_height);
    let cell = |x: f32, z: f32| {
        let (i, j) = (((x / pw + 0.5) * nx as f32).floor(), ((z / ph + 0.5) * nz as f32).floor());
        (i >= 0.0 && j >= 0.0 && i < nx as f32 && j < nz as f32).then(|| j as usize * nx + i as usize)
    };
    let mut roads = vec![0.0f32; nx * nz];
    let cell_m = pw / nx as f32;
    for leg in map.terrain_splines.iter().flat_map(|road| road.points.windows(2)) {
        let (a, b) = (&leg[0], &leg[1]);
        let long = (b.x - a.x).hypot(b.z - a.z).max(0.1);
        let (dx, dz) = ((b.x - a.x) / long, (b.z - a.z) / long);
        let (lengths, widths) = ((long / cell_m * 2.0) as usize + 1, (a.width / cell_m) as i32 + 1);
        for along in 0..=lengths {
            for across in -widths..=widths {
                let (t, o) = (along as f32 / lengths as f32 * long, across as f32 / widths as f32 * a.width * 0.5);
                if let Some(i) = cell(a.x + dx * t - dz * o, a.z + dz * t + dx * o) {
                    roads[i] = 1.0;
                }
            }
        }
    }
    let mut props = vec![0.0f32; nx * nz];
    for prop in &map.placed_entities {
        if let Some(i) = cell(prop.pos[0], prop.pos[2]) {
            props[i] = (props[i] + 1.0).min(3.0);
        }
    }
    let grid = |v: Vec<f32>| Grid { w: nx, h: nz, v };
    let middle = |x: usize, y: usize| {
        (((x as f32 + 0.5) / nx as f32 - 0.5) * pw, ((y as f32 + 0.5) / nz as f32 - 0.5) * ph)
    };
    let heights = Grid::new(nx, nz, |x, y| {
        let (x, z) = middle(x, y);
        map.heightfield.sample_world(x, z)
    });
    let slopes = heights.steps();
    let mut out = vec![
        ("roads", grid(roads).steps()),
        ("props", grid(props).blurred(1)),
        ("slopes", Grid::new(nx, nz, |x, y| slopes.v[y * nx + x].min(3.0))),
    ];
    if let Some(closed) = &map.impass {
        let closed = Grid::new(nx, nz, |x, y| {
            let (x, z) = middle(x, y);
            f32::from(closed.cell_world(x, z, pw, ph).is_some_and(|c| c != 0))
        });
        out.push(("closed ground", closed.steps()));
    }
    let tops: Vec<f32> = out.iter().map(|(_, g)| g.v.iter().copied().fold(1.0e-3, f32::max)).collect();
    let all = Grid::new(nx, nz, |x, y| out.iter().zip(&tops).map(|((_, g), top)| g.v[y * nx + x] / top).sum());
    out.push(("all of it", all));
    out
}

/// Correlation of `truth` with `picture`, which is larger, laid at cell `(at_x, at_y)` of it, by
/// every third row.
fn likeness(truth: &Grid, picture: &Grid, at_x: usize, at_y: usize) -> f32 {
    let n = (truth.w * truth.h.div_ceil(3)) as f32;
    let (mut a, mut b, mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for y in (0..truth.h).step_by(3) {
        let ours = &truth.v[y * truth.w..][..truth.w];
        let theirs = &picture.v[(y + at_y) * picture.w + at_x..][..truth.w];
        for (&p, &q) in ours.iter().zip(theirs) {
            a += p;
            b += q;
            aa += p * p;
            bb += q * q;
            ab += p * q;
        }
    }
    (ab - a * b / n) / ((aa - a * a / n) * (bb - b * b / n)).sqrt().max(1.0e-6)
}

/// Where one kind of ground fits a picture best.
struct Fit {
    of: &'static str,
    likeness: f32,
    size: f32,
    /// Metres east and south of where the picture is drawn.
    off: (f32, f32),
    /// It fits best where it is drawn, give or take two cells and one size.
    here: bool,
    /// Likeness where it is drawn, and with the rows turned over.
    drawn: f32,
    turned: f32,
}

impl Fit {
    fn said(&self) -> String {
        let Self { of, likeness, size, off, drawn, turned, .. } = self;
        format!("{of} at {off:?} m and {size} of the size ({likeness:.2}; {drawn:.2} as drawn, {turned:.2} turned over)")
    }
}

fn fits(map: &ScenarioMap, drawn: &PlateSource, render: Option<&PlateSource>) -> Vec<Fit> {
    let (pw, ph) = (map.info.playable_width, map.info.playable_height);
    let long = pw.max(ph);
    let cells = |side: f32| ((side / long * CELLS as f32).round() as usize).max(8);
    let grid = (cells(pw), cells(ph));
    let mut truths = ground(map, grid);
    if let Some(render) = render {
        truths.push(("its plain render", seen(&light(render), render.playable, grid, 0)));
    }
    let colours = light(drawn);
    let on = drawn.playable;
    let pictures: Vec<(f32, Grid)> = SIZES
        .iter()
        .map(|&size| {
            let (w, h) = (on.w * size, on.h * size);
            let rect = PlateRect { x0: on.x0 + (on.w - w) * 0.5, y0: on.y0 + (on.h - h) * 0.5, w, h };
            (size, seen(&colours, rect, grid, REACH))
        })
        .collect();
    let turned = {
        let turned = PlateSource {
            rgba: drawn.rgba.chunks_exact(drawn.width * 4).rev().flatten().copied().collect(),
            ..drawn.clone()
        };
        seen(&light(&turned), on, grid, 0)
    };
    truths
        .iter()
        .map(|(of, truth)| {
            let mut best = (f32::MIN, 1.0, 0i32, 0i32);
            let mut drawn = 0.0;
            for (size, picture) in &pictures {
                for y in 0..=2 * REACH {
                    for x in 0..=2 * REACH {
                        let l = likeness(truth, picture, x, y);
                        if l > best.0 {
                            best = (l, *size, x as i32 - REACH as i32, y as i32 - REACH as i32);
                        }
                        if *size == 1.0 && x == REACH && y == REACH {
                            drawn = l;
                        }
                    }
                }
            }
            let (likeness_, size, x, y) = best;
            let metres = size * long / CELLS as f32;
            Fit {
                of,
                likeness: likeness_,
                size,
                off: (x as f32 * metres, y as f32 * metres),
                here: (size - 1.0).abs() < 0.021 && x.abs() <= 2 && y.abs() <= 2,
                drawn,
                turned: likeness(truth, &turned, 0, 0),
            }
        })
        .collect()
}

/// The kinds of ground that lie where the picture shows them, the right way up.
fn found(fits: &[Fit]) -> Vec<&Fit> {
    fits.iter().filter(|f| f.here && f.drawn > f.turned).collect()
}

/// Whether a picture is drawn where its ground is. One kind of ground alone may lie right by
/// chance: it counts if none fits better elsewhere.
fn lies_right(fits: &[Fit]) -> bool {
    let here = found(fits);
    let best = fits.iter().map(|f| f.likeness).fold(f32::MIN, f32::max);
    here.len() > 1 || here.iter().any(|f| f.likeness >= best)
}

/// Runs `job` on every one of `items`, eight at a time.
fn each<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::new());
    std::thread::scope(|threads| {
        for _ in 0..8 {
            threads.spawn(|| {
                while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let done = job(item);
                    out.lock().unwrap().push(done);
                }
            });
        }
    });
    out.into_inner().unwrap()
}

fn plate(vfs: &poz2_vfs::Vfs, map: &ScenarioMap) -> PlateSource {
    let picture = map.load_minimap_rgba(vfs).unwrap_or_else(|| panic!("{}: no picture", map.vfs_base));
    retail_plate(&map.vfs_base, Some(&picture), map.info.playable_width, map.info.playable_height).expect("a plate")
}

/// The map's plain `_mm.tga`, if that is the playable rect and another picture than `drawn`.
fn render(vfs: &poz2_vfs::Vfs, map: &ScenarioMap, drawn: &PlateSource) -> Option<PlateSource> {
    let img = decode_minimap_tga(&vfs.read(&format!("{}_mm.tga", map.vfs_base)).ok()?)?;
    let (width, height) = (img.width as usize, img.height as usize);
    let (across, down) = (img.width as f32 / map.info.playable_width, img.height as f32 / map.info.playable_height);
    (img.rgba != drawn.rgba && (across / down - 1.0).abs() < 0.02)
        .then(|| PlateSource { width, height, playable: PlateRect::whole(width, height), rgba: img.rgba })
}

/// Every map of the lineup and every other official one with a painted sheet: the playable rect is dead centre in the
/// picture, one metre is as long down as across, and what the scenario places is painted where the
/// picture is drawn, not a cell (about 1% of the map) beside it, larger, smaller or upside down.
#[test]
fn live_every_official_picture_is_centred_on_its_ground() {
    let Some(vfs) = modded_vfs() else { return };
    let stem = |path: &str| path.rsplit('/').next().unwrap_or(path).trim_end_matches(".sgb").to_string();
    let in_lineup = |name: &str| RETAIL_AUTOMATCH_LINEUP.iter().any(|(s, _)| *s == name);
    let mut maps = scan_official_mp_maps(&vfs, None);
    // Outside the lineup, a map with no painted sheet shows its plain render, which is the rect.
    maps.retain(|m| {
        let painted = format!("{}_mm_high.tga", m.scenario_path.trim_end_matches(".sgb"));
        in_lineup(&stem(&m.scenario_path)) || vfs.read(&painted).is_ok()
    });
    assert_eq!(maps.iter().filter(|m| in_lineup(&stem(&m.scenario_path))).count(), 50, "the whole lineup is installed");
    let wrong: Vec<String> = each(&maps, |entry| {
        let name = stem(&entry.scenario_path);
        let map = ScenarioMap::load_from_vfs(&vfs, &entry.scenario_path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let drawn = plate(&vfs, &map);
        let on = drawn.playable;
        let mut wrong = Vec::new();
        let middle = (on.x0 + on.w * 0.5 - drawn.width as f32 * 0.5, on.y0 + on.h * 0.5 - drawn.height as f32 * 0.5);
        if middle.0.abs() > 0.5 || middle.1.abs() > 0.5 {
            wrong.push(format!("{name}: {middle:?} texels off the middle"));
        }
        // Two texels at most between the scales, over the whole of a side.
        if (on.w / pw - on.h / ph).abs() * pw.min(ph) > 2.0 {
            wrong.push(format!("{name}: {} by {} texels to the metre", on.w / pw, on.h / ph));
        }
        for (x, z) in map_markers(&map) {
            if x.abs() > pw * 0.5 || z.abs() > ph * 0.5 {
                wrong.push(format!("{name}: a flag or start at {x}, {z} is off the picture"));
            }
        }
        let fits = fits(&map, &drawn, render(&vfs, &map, &drawn).as_ref());
        let here = found(&fits);
        let by: Vec<&str> = here.iter().map(|f| f.of).collect();
        println!("{}{name}: drawn right by {by:?}", if in_lineup(&name) { "* " } else { "  " });
        let faint = FAINT.contains(&name.as_str()) && !here.is_empty();
        if !lies_right(&fits) && !faint && !CHECKED_BY_EYE.contains(&name.as_str()) {
            wrong.push(format!("{name}: {}", fits.iter().map(Fit::said).collect::<Vec<_>>().join("; ")));
        }
        wrong
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The audit above sees a picture that is too large, beside its place or upside down.
#[test]
fn live_a_picture_off_its_ground_is_found_out() {
    let Some(vfs) = modded_vfs() else { return };
    // Rails and Metal by the 608 × 632 m its sheet was once taken for.
    let maps = ["4p_rails_and_metal", "8p_port_of_hamburg", "mill_road", "6p_angermuende"];
    each(&maps, |stem| {
        let map = ScenarioMap::load_from_vfs(&vfs, stem).unwrap_or_else(|e| panic!("{stem}: {e}"));
        let right = plate(&vfs, &map);
        let render = render(&vfs, &map, &right);
        let on = right.playable;
        let (dx, dy) = (on.w * 0.03, on.h * 0.03);
        let beside = PlateRect { x0: on.x0 + dx, y0: on.y0 + dy, ..on };
        let larger = PlateRect { x0: on.x0 - dx, y0: on.y0 - dy, w: on.w + 2.0 * dx, h: on.h + 2.0 * dy };
        let mut wrong = vec![
            ("beside its place", PlateSource { playable: beside, ..right.clone() }),
            ("too large", PlateSource { playable: larger, ..right.clone() }),
            (
                "upside down",
                PlateSource {
                    rgba: right.rgba.chunks_exact(right.width * 4).rev().flatten().copied().collect(),
                    ..right.clone()
                },
            ),
        ];
        if *stem == maps[0] {
            let (pw, ph) = (map.info.playable_width, map.info.playable_height);
            let (w, h) = (right.width as f32 * pw / 608.0, right.height as f32 * ph / 632.0);
            let old = PlateRect { x0: (right.width as f32 - w) * 0.5, y0: (right.height as f32 - h) * 0.5, w, h };
            wrong.push(("as it was", PlateSource { playable: old, ..right.clone() }));
        }
        for (how, wrong) in wrong {
            let fits = fits(&map, &wrong, render.as_ref());
            let by: Vec<&str> = found(&fits).iter().map(|f| f.of).collect();
            assert!(!lies_right(&fits), "{stem} {how}: still right by {by:?}");
        }
    });
}

/// The bezel of some maps as it is drawn, for a look at them:
/// `POZ2_MINIMAP_SHOTS=<dir> cargo test -p poz2-render minimap_shots`. `<dir>` gets a PPM each,
/// with the roads of the scenario drawn in on a second one.
#[test]
fn live_minimap_shots() {
    let Ok(dir) = std::env::var("POZ2_MINIMAP_SHOTS") else { return };
    let Some(vfs) = modded_vfs() else { return };
    let maps: Vec<&str> = RETAIL_AUTOMATCH_LINEUP
        .iter()
        .map(|(stem, _)| *stem)
        .chain(UPSIDE_DOWN_SHEETS.iter().copied())
        .chain(SHEET_SPANS.iter().map(|(stem, _)| *stem))
        .collect();
    each(&maps, |stem| {
        let map = ScenarioMap::load_from_vfs(&vfs, stem).unwrap_or_else(|e| panic!("{stem}: {e}"));
        let source = plate(&vfs, &map);
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let layout = MapLayout::minimap(512, pw, ph, &map_markers(&map));
        let mut canvas = MapCanvas::new(layout, &source, map.territory.as_ref(), true);
        let world = SimWorld::from_map(map.clone(), 7);
        let nobody = HashSet::new();
        let scene = Scene {
            world: &world,
            visible_ids: &nobody,
            viewer: None,
            flashes: &[],
            squad_alerts: &[],
            now_secs: 0.0,
            pings: None,
            typed_pings: &[],
            telestrator: None,
            selected: &nobody,
            select_box: None,
            local_pid: 0,
            local_team: 0,
            friendly_team: 0,
            blink_on: false,
            select_pulse: 0.0,
            pulse: 0.0,
            dash_phase: 0,
            camera: None,
            blips: &[],
            sweep: 0.0,
            patrols: &[],
            aim: None,
            icon_size: 1.0,
        };
        let styles = sector_styles(&world, &canvas.territory.present, None);
        let mut frame = canvas.render(&scene, &styles, &mut GlyphSheet::default());
        let n = layout.size;
        let write = |name: &str, frame: &[u8]| {
            let mut ppm = format!("P6\n{n} {n}\n255\n").into_bytes();
            ppm.extend(frame.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(format!("{dir}/{stem}{name}.ppm"), ppm).unwrap();
        };
        write("", &frame);
        for leg in map.terrain_splines.iter().flat_map(|road| road.points.windows(2)) {
            let (a, b) = (&leg[0], &leg[1]);
            for k in 0..=64 {
                let t = k as f32 / 64.0;
                let (x, z) = (a.x + (b.x - a.x) * t, a.z + (b.z - a.z) * t);
                let (px, py) = layout.world_to_px(x, z);
                if layout.in_playable(x, z) && px >= 0.0 && py >= 0.0 && (px as usize) < n && (py as usize) < n {
                    frame[(py as usize * n + px as usize) * 4..][..3].copy_from_slice(&[255, 40, 40]);
                }
            }
        }
        write("_roads", &frame);
    });
}
