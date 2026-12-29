//! One audit of all 50 ranked maps, shared by every live map test.
//!
//! [`audit`] walks each map once, several maps at a time, and parses each blueprint's
//! `.rgm` once for all of them, so every test here reads one finished report.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use poz2_art::{BlueprintArtIndex, RgmModel};
use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_map::{PlacedEntity, ScenarioMap};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, SimWorld};
use poz2_vfs::Vfs;

use crate::render_invariant_audit::{OVERLAY_MAX_FLOAT_M, overlay_float};
use crate::garrison_render_tests::live_vfs;
use crate::props::{self, HouseShell, PropArt, PropBounds, ray_hit};

/// The measured art of one blueprint.
struct Art {
    min: Vec3,
    max: Vec3,
    walls: (Vec3, Vec3),
    tris: Arc<Vec<[Vec3; 3]>>,
    /// The lowest vertex of each cell of an 8 x 8 grid over the footprint.
    feet: Vec<Vec3>,
    /// Texture references nothing in the archive answers to.
    untextured: Vec<String>,
}

enum Print {
    Drawn(Box<Art>),
    Helper,
    Missing,
    Broken,
}

/// One map's numbers and what is wrong on it.
#[derive(Default)]
pub(crate) struct MapReport {
    pub name: &'static str,
    pub placed: usize,
    pub drawn: usize,
    pub blueprints: usize,
    pub houses: usize,
    pub slots: usize,
    /// Upper-floor church slots, which must keep retail's own spot.
    pub clerestory: usize,
    /// Open boats, whose soldiers stand on the deck.
    pub decks: usize,
    /// Slots in an open fighting trench.
    pub trenches: usize,
    pub overlays: usize,
    pub layers: usize,
    /// Blueprints with nothing to draw, why, and how many are placed.
    pub undrawn: BTreeMap<String, (&'static str, usize)>,
    pub outside: Vec<String>,
    pub floating_overlays: Vec<String>,
    /// Props retail's own placement leaves in the air, which the client sets down.
    pub settled: Vec<String>,
    pub floating_props: Vec<String>,
    pub textures: Vec<String>,
    /// Flooded 2 m cells of the drawn water, and what stands in it and should not.
    pub water_cells: usize,
    pub drowned: Vec<String>,
    pub light: Vec<String>,
}

pub(crate) struct Audit {
    pub maps: Vec<MapReport>,
    /// Blueprint -> its unresolved texture references.
    pub untextured: BTreeMap<String, Vec<String>>,
    pub house_prints: BTreeSet<String>,
}

struct Shared<'a> {
    vfs: &'a Vfs,
    index: BlueprintArtIndex,
    db: ArmyStatsDb,
    prints: Mutex<HashMap<String, Arc<OnceLock<Print>>>>,
    textures: Mutex<HashMap<String, Arc<OnceLock<bool>>>>,
    houses: Mutex<BTreeSet<String>>,
}

/// The value under `key`, worked out once however many maps ask for it.
fn once<T>(cache: &Mutex<HashMap<String, Arc<OnceLock<T>>>>, key: &str, make: impl FnOnce() -> T) -> Arc<OnceLock<T>> {
    let cell = cache.lock().unwrap().entry(key.to_string()).or_default().clone();
    cell.get_or_init(make);
    cell
}

impl Shared<'_> {
    fn print(&self, ebp: &str) -> Arc<OnceLock<Print>> {
        once(&self.prints, ebp, || match props::load_prop_art(self.vfs, &self.index, ebp) {
            PropArt::Drawn(m) => Print::Drawn(Box::new(self.measure(&m))),
            PropArt::Helper => Print::Helper,
            PropArt::Missing => Print::Missing,
            PropArt::Broken => Print::Broken,
        })
    }

    fn measure(&self, model: &RgmModel) -> Art {
        let (min, max) = props::model_aabb(model);
        let tris = if props::could_hold_soldiers(model, min, max) { props::model_triangles(model) } else { Vec::new() };
        let untextured = model
            .materials
            .values()
            .filter_map(|m| match &m.diffuse_tex {
                Some(t) => (!self.texture_loads(t)).then(|| t.clone()),
                None => Some(format!("no diffuse on material {}", m.name)),
            })
            .collect();
        let walls = props::house_wall_bounds(model, min, max);
        Art {
            min,
            max,
            walls,
            tris: Arc::new(tris),
            feet: props::model_feet(model, min, max),
            untextured,
        }
    }

    fn texture_loads(&self, tex_ref: &str) -> bool {
        let Some(path) = props::resolve_prop_rgt(self.vfs, tex_ref) else { return false };
        let cell = once(&self.textures, &path, || {
            let tex = props::read_prop_rgt(self.vfs, &path);
            tex.is_some_and(|t| props::texture_is_gpu_safe(&t))
        });
        cell.get() == Some(&true)
    }

    fn ground_art(&self, kind: &str, name: &str, find: impl FnOnce(&Vfs, &str) -> bool) -> bool {
        once(&self.textures, &format!("{kind}:{name}"), || find(self.vfs, name)).get() == Some(&true)
    }

    fn map(&self, name: &'static str) -> MapReport {
        let map = ScenarioMap::load_from_vfs(self.vfs, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let mut r = MapReport { name, placed: map.placed_entities.len(), ..default() };
        self.light(&map, &mut r);
        self.ground(&map, &mut r);
        self.water(&map, &mut r);
        self.props(&map, &mut r);
        let setup = MatchSetup { seed: 6666, players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)] };
        let mut world = SimWorld::from_map_with_setup(map, self.db.clone(), &setup);
        world.enrich_world_buildings_from_vfs(self.vfs);
        self.houses(&world, &mut r);
        r
    }

    /// Retail's own light decodes to sane numbers, and so does what the client makes of it.
    fn light(&self, map: &ScenarioMap, r: &mut MapReport) {
        let Some(a) = map.atmosphere() else {
            r.light.push("no atmosphere block".into());
            return;
        };
        let lit = crate::RetailAtmosphere::from_map_atmosphere(a);
        let haze = crate::RetailHaze::from_atmosphere(&lit);
        let sky = crate::sky_ibl::SkyIblConfig::for_map(map);
        let sun = a.sun_diffuse_colour;
        let checks = [
            // As decoded from the `.sgb`. The bounds hold retail's extremes: the overcast West
            // Wall has the faintest and highest sun (0.4 at 83 degrees) and the nearest end of
            // its fog (72 m).
            ("sun brightness", a.sun_diffuse_intensity, 0.35, 3.2),
            ("sun colour", f32::from(sun.r.max(sun.g).max(sun.b)), 48.0, 255.0),
            ("sun height", a.sun_angle_degrees, 20.0, 88.0),
            ("ambient", a.ambient_scale, 0.1, 4.0),
            ("fog start", a.fog_away_sun_start, 0.0, 1_000.0),
            ("fog depth", a.fog_away_sun_end - a.fog_away_sun_start, 40.0, 1_500.0),
            ("fog end", a.fog_away_sun_end, 60.0, 2_000.0),
            ("exposure", a.exposure, 0.2, 1.5),
            // As drawn.
            ("drawn ambient", lit.ambient_scale, 0.45, 2.4),
            ("drawn sun", lit.sun_diffuse_intensity, 0.6, 3.2),
            ("drawn sun bearing", lit.sun_orbit_degrees, 0.0, 360.0),
            ("wind", lit.wind_strength, 0.0, 100.0),
            ("haze opacity", haze.opacity, 0.0, 0.9),
            ("haze glow", haze.sun_glow, 0.0, 2.0),
            ("haze depth", haze.end - haze.start, 40.0, 3_000.0),
            ("sky ambient", sky.ambient_scale, 0.1, 4.0),
            ("sky exposure", sky.retail_exposure, 0.2, 1.5),
            ("sky yaw", sky.sky_rotation_radians, -50.0, 50.0),
            ("ambient yaw", sky.ambient_rotation_radians, -50.0, 50.0),
            ("bloom threshold", sky.bp_threshold, 0.0, 100.0),
            ("desaturation", sky.desaturation, 0.0, 1.0),
            ("weather", sky.weather.intensity, 0.0, 1.0),
            ("weather drift", sky.weather.wind.length(), 0.0, 60.0),
            ("fall speed", sky.weather.fall_speed_mps, 0.0, 30.0),
        ];
        // A NaN is in no range.
        let bad = checks.iter().filter(|(_, v, lo, hi)| !(*lo..=*hi).contains(v));
        r.light.extend(bad.map(|(what, v, lo, hi)| format!("{what} {v}, not {lo}..{hi}")));
    }

    /// Roads, decals and paint layers: on the ground, with their own textures.
    fn ground(&self, map: &ScenarioMap, r: &mut MapReport) {
        let (pw, ph) = (map.info.playable_width.max(1.0), map.info.playable_height.max(1.0));
        let ribbons = map
            .terrain_splines
            .iter()
            .filter_map(|s| Some((&s.texture_stem, crate::terrain::build_ribbon_geometry(map, s)?)));
        let decals = map
            .terrain_decals
            .iter()
            .filter(|d| crate::terrain::decal_inside_margin(d, pw, ph))
            .filter_map(|d| Some((&d.texture_stem, crate::terrain::build_decal_geometry(map, d)?)));
        let mut lost = BTreeSet::new();
        for (stem, geom) in ribbons.chain(decals) {
            r.overlays += 1;
            let (up, _, at) = overlay_float(map, &geom);
            if up > OVERLAY_MAX_FLOAT_M {
                r.floating_overlays.push(format!("{stem} floats {up:.2} m at {at:?}"));
            }
            if !self.ground_art("splat", stem, crate::terrain::splat_has_art) {
                lost.insert(format!("splat {stem}"));
            }
        }
        for layer in &map.terrain_layers {
            r.layers += 1;
            if !self.ground_art("tile", &layer.name, crate::terrain::tile_has_art) {
                lost.insert(format!("tile {}", layer.name));
            }
        }
        r.textures = lost.into_iter().collect();
    }

    /// The drawn water floods its whole basin and no base.
    fn water(&self, map: &ScenarioMap, r: &mut MapReport) {
        let water = crate::terrain::flood_water_cells(map);
        r.water_cells = water.basins.iter().map(|(_, cells)| cells.len()).sum();
        for (x, z) in map.starting_positions() {
            for i in 0..16 {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 16.0).sin_cos();
                for d in [0.0, 6.0, 12.0] {
                    if water.plane_at(x + cos * d, z + sin * d).is_some() {
                        r.drowned.push(format!("start at {x:.0},{z:.0}: water {d} m off"));
                    }
                }
            }
        }
    }

    fn props(&self, map: &ScenarioMap, r: &mut MapReport) {
        let mut prints: HashMap<&str, Arc<OnceLock<Print>>> = HashMap::new();
        for inst in map.placed_entities.iter().filter(|p| !props::is_gameplay_marker(&p.ebp_name)) {
            prints.entry(&inst.ebp_name).or_insert_with(|| self.print(&inst.ebp_name));
        }
        let mut placed = Vec::new();
        for inst in &map.placed_entities {
            let Some(print) = prints.get(inst.ebp_name.as_str()) else { continue };
            let why = match print.get().unwrap() {
                Print::Drawn(art) => {
                    let Some(bounds) = props::placed_prop_bounds(inst, art.min, art.max) else { continue };
                    placed.push(props::Standing { inst, bounds, feet: &art.feet });
                    continue;
                }
                Print::Helper => "helper",
                Print::Missing => "missing",
                Print::Broken => "broken",
            };
            r.undrawn.entry(inst.ebp_name.clone()).or_insert((why, 0)).1 += 1;
        }
        r.blueprints = prints.len();
        r.drawn = placed.len();
        for (i, gap) in props::hovering_props(map, &placed) {
            let p = &mut placed[i];
            r.settled.push(format!("{} {gap:.2} m", p.inst.ebp_name));
            p.bounds.transform.translation.y -= gap;
        }
        for (i, gap) in props::hovering_props(map, &placed) {
            r.floating_props.push(format!("{} floats {gap:.2} m", placed[i].inst.ebp_name));
        }
    }

    /// Every firing slot of every house that stands, its walls whole or blown open.
    fn houses(&self, world: &SimWorld, r: &mut MapReport) {
        let by_id: HashMap<u32, &PlacedEntity> = world.map().placed_entities.iter().map(|p| (p.id, p)).collect();
        for b in world.world_buildings.iter().filter(|b| !b.destroyed && b.num_squad_slots > 0) {
            r.houses += 1;
            let Some(inst) = by_id.get(&b.entity_id) else {
                r.outside.push(format!("house {} has no placed prop", b.id));
                continue;
            };
            let print = self.print(&inst.ebp_name);
            let Some(Print::Drawn(art)) = print.get() else {
                r.outside.push(format!("{} is not drawn", inst.ebp_name));
                continue;
            };
            self.houses.lock().unwrap().insert(inst.ebp_name.clone());
            let full = props::placed_prop_bounds(inst, art.min, art.max).expect("finite placement");
            let (min, max) = art.walls;
            let walled = (min, max) != (art.min, art.max);
            let bounds = PropBounds { min, max, walled, shell: Some(HouseShell::new(art.tris.clone())), ..full };
            if bounds.shell.as_ref().unwrap().open_deck() {
                r.decks += 1;
            }
            let m = bounds.transform.compute_matrix();
            let tris: Vec<[Vec3; 3]> = art.tris.iter().map(|t| t.map(|p| m.transform_point3(p))).collect();
            let mut open = b.clone();
            open.breached_faces = 0b1111;
            for w in open.window_slots() {
                r.slots += 1;
                let wall = crate::garrison_wall_window(b, w, Some(&bounds));
                // JD's "guy on the roof": the clerestory gunner stays in the nave wall.
                if inst.ebp_name.contains("5x6x2_church") && w.authored && w.y_offset > 4.0 {
                    r.clerestory += 1;
                    let (x, _) = bounds.world_to_metric(wall.x, wall.z);
                    let (x0, x1, ..) = bounds.metric_box();
                    if (wall.x, wall.z, wall.y_offset) != (w.x, w.z, w.y_offset) || x < x0 + 1.5 || x > x1 - 1.5 {
                        r.outside.push(format!("{} slot {}: pushed out of the nave", inst.ebp_name, w.slot));
                    }
                }
                for lean in [0.0, 1.0] {
                    let chest =
                        crate::garrison_figure_pose(&wall, bounds.transform.translation.y, lean, 0.0, 0.0).translation;
                    if lean == 0.0 && w.authored && open_above(&tris, chest) && dug_in(&tris, chest) {
                        r.trenches += 1;
                    }
                    if let Some(why) = outside_reason(&tris, chest, &wall, &bounds) {
                        r.outside.push(format!(
                            "{} at {:.0},{:.0} slot {} floor {:.2} lean {lean} authored {}: {why}",
                            inst.ebp_name, inst.pos[0], inst.pos[2], w.slot, wall.y_offset, w.authored
                        ));
                        break;
                    }
                }
            }
        }
    }
}

/// Whether nothing is over `chest`. Cast beside it too: a ray up the exact ridge of a roof slips
/// through its seam.
fn open_above(tris: &[[Vec3; 3]], chest: Vec3) -> bool {
    [Vec3::ZERO, Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z]
        .iter()
        .all(|o| ray_hit(tris, chest + *o * 0.02, Vec3::Y, 80.0).is_none())
}

/// Whether the man with his chest at `chest` stands in a fighting trench: the cover ends at his
/// waist, and at his shins the trench has a wall on every side. On a roof or in a yard the
/// ground is a whole chest height below him instead. The buried bunker is built like this: most
/// of its retail slot markers lie under the dome, the others in the gun trench before it, 1.0 m
/// below its rim.
fn dug_in(tris: &[[Vec3; 3]], chest: Vec3) -> bool {
    let shins = chest - Vec3::Y * (crate::units::GARRISON_SOLDIER_CHEST_M - 0.3);
    ray_hit(tris, chest, Vec3::NEG_Y, 0.5).is_some()
        && [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].iter().all(|d| ray_hit(tris, shins, *d, 6.0).is_some())
}

/// Why the soldier of `wall`, with his chest at `chest`, is not inside the house.
fn outside_reason(
    tris: &[[Vec3; 3]],
    chest: Vec3,
    wall: &poz2_sim::GarrisonWindow,
    house: &PropBounds,
) -> Option<String> {
    let reach = 80.0;
    let (nx, nz) = wall.normal();
    let n = Vec3::new(nx, 0.0, nz);
    let t = Vec3::new(-nz, 0.0, nx);
    // An open boat has no roof: he stands on its deck, inside its sides.
    if house.shell.as_ref().is_some_and(|s| s.open_deck()) {
        let (x, z) = house.world_to_metric(chest.x, chest.z);
        let (x0, x1, z0, z1, _) = house.metric_box();
        let feet = ray_hit(tris, chest, Vec3::NEG_Y, reach).map(|d| crate::units::GARRISON_SOLDIER_CHEST_M - d);
        let aboard = x > x0 && x < x1 && z > z0 && z < z1 && feet.is_some_and(|f| f.abs() < 0.15);
        return (!aboard).then(|| format!("off the deck: feet {feet:?} m into it"));
    }
    if open_above(tris, chest) {
        if wall.authored && dug_in(tris, chest) {
            return None;
        }
        return Some("nothing above him: on a roof or in the yard".into());
    }
    // An open frame (a guard post, a windmill's gallery) has a roof and no walls.
    if !house.walled {
        return None;
    }
    // A retail slot may stand in a bunker's or a hangar's open entrance.
    let open = [-n, t, -t].into_iter().filter(|d| ray_hit(tris, chest, *d, reach).is_none()).count();
    if open > if wall.authored { 2 } else { 0 } {
        return Some(format!("{open} sides without a wall"));
    }
    // A procedural window stands at its wall; a retail slot may look across a courtyard.
    match ray_hit(tris, chest, n, 4.0) {
        Some(d) if d > 1.25 && !wall.authored => Some(format!("{d:.2} m behind his wall")),
        _ => None,
    }
}

/// The finished report of all 50 maps, or `None` without the game installed.
pub(crate) fn audit() -> Option<&'static Audit> {
    static AUDIT: OnceLock<Option<Audit>> = OnceLock::new();
    AUDIT
        .get_or_init(|| {
            let vfs = live_vfs()?;
            let shared = Shared {
                vfs: &vfs,
                index: BlueprintArtIndex::build(&vfs),
                db: ArmyStatsDb::load_from_vfs(&vfs),
                prints: Mutex::default(),
                textures: Mutex::default(),
                houses: Mutex::default(),
            };
            let next = AtomicUsize::new(0);
            let done = Mutex::new(Vec::new());
            let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).min(12);
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        while let Some((name, _)) = RETAIL_AUTOMATCH_LINEUP.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let report = shared.map(name);
                            done.lock().unwrap().push(report);
                        }
                    });
                }
            });
            let untextured = shared
                .prints
                .into_inner()
                .unwrap()
                .into_iter()
                .filter_map(|(ebp, p)| match p.get() {
                    Some(Print::Drawn(a)) if !a.untextured.is_empty() => Some((ebp, a.untextured.clone())),
                    _ => None,
                })
                .collect();
            let mut maps = done.into_inner().unwrap();
            maps.sort_by_key(|m| m.name);
            Some(Audit { maps, untextured, house_prints: shared.houses.into_inner().unwrap() })
        })
        .as_ref()
}

/// The report, or `None` (said once per test) without the game installed.
fn report(test: &str) -> Option<&'static Audit> {
    let a = audit();
    if a.is_none() {
        eprintln!("skip {test}: CoH2 install missing");
    }
    a
}

impl Audit {
    fn sum(&self, f: impl Fn(&MapReport) -> usize) -> usize {
        self.maps.iter().map(f).sum()
    }

    /// Every entry of `list` on every map, with its map's name; the test fails on any.
    fn none(&self, what: &str, list: impl Fn(&MapReport) -> &Vec<String>) {
        let all: Vec<String> =
            self.maps.iter().flat_map(|m| list(m).iter().map(move |l| format!("{}: {l}", m.name))).collect();
        assert!(all.is_empty(), "{} {what}:\n{}", all.len(), all[..all.len().min(60)].join("\n"));
    }
}

/// BUG-300 on all 50 maps: every soldier of every garrison slot, with the walls whole or
/// blown open, at rest and leaning out to fire, is inside the drawn house.
#[test]
fn m73_every_garrison_slot_on_every_map_is_inside_its_house() {
    let Some(a) = report("garrison") else { return };
    let (houses, slots) = (a.sum(|m| m.houses), a.sum(|m| m.slots));
    eprintln!("{} maps, {houses} houses, {slots} slots, {} house blueprints", a.maps.len(), a.house_prints.len());
    a.none("slots outside", |m| &m.outside);
    assert_eq!(a.maps.len(), RETAIL_AUTOMATCH_LINEUP.len());
    assert!(houses >= 1_250 && slots >= 17_000, "{houses} houses, {slots} slots");
    let kinds = |k: &str| a.house_prints.iter().filter(|s| s.contains(k)).count();
    assert!(kinds("church") >= 5, "{} churches", kinds("church"));
    assert!(kinds("corner") + kinds("3sided") >= 2, "L-shaped and three-sided houses");
    assert!(a.sum(|m| m.clerestory) > 0, "a church with a clerestory");
    // The open boats of Road to Kharkov, Angermuende and Mill Road, and the Pantherturms of
    // Bayeux and Bocage, which are too low for a man to stand in.
    assert_eq!(a.sum(|m| m.decks), 5);
    assert_eq!(a.sum(|m| m.trenches), 4, "the gun trench of the buried bunker on Road to Arnhem");
}

/// BUG-136 on all 50 maps: no road, mud ribbon or splat hovers over the terrain.
#[test]
fn m73_every_overlay_on_every_map_lies_on_the_ground() {
    let Some(a) = report("overlays") else { return };
    let overlays = a.sum(|m| m.overlays);
    eprintln!("{overlays} overlays, {} paint layers", a.sum(|m| m.layers));
    a.none("floating overlays", |m| &m.floating_overlays);
    assert!(overlays >= 90_000, "{overlays} overlays");
}

/// Every placed prop of all 50 maps has a model to draw, and stands on something.
#[test]
fn m73_every_prop_on_every_map_has_a_model_and_stands_on_something() {
    let Some(a) = report("props") else { return };
    let (placed, drawn, settled) = (a.sum(|m| m.placed), a.sum(|m| m.drawn), a.sum(|m| m.settled.len()));
    eprintln!("{placed} placed, {drawn} drawn, {settled} set down");
    let mut undrawn: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (ebp, (why, n)) in a.maps.iter().flat_map(|m| &m.undrawn) {
        *undrawn.entry((ebp, why)).or_default() += n;
    }
    // A blueprint retail ships no model for.
    let known = BTreeMap::from([(("track_planks", "missing"), 2)]);
    assert_eq!(undrawn, known);
    a.none("floating props", |m| &m.floating_props);
    assert!(drawn >= 125_000, "{drawn} props");
    assert!((1..=40).contains(&settled), "{settled} set down: the rule must stay an exception");
    for m in &a.maps {
        assert!(m.drawn <= props::MAX_PLACED_INSTANCES, "{}: {} props are cut", m.name, m.drawn);
        assert!(m.blueprints <= props::MAX_UNIQUE_BLUEPRINTS, "{}: {} blueprints are cut", m.name, m.blueprints);
    }
}

/// Rivers and harbours are drawn whole, up to the playable edge, and leave the bases dry.
#[test]
fn m73_every_river_is_drawn_whole_and_every_base_stays_dry() {
    let Some(a) = report("water") else { return };
    a.none("starts in the water", |m| &m.drowned);
    eprintln!("{} flooded cells", a.sum(|m| m.water_cells));
    for (name, least) in [
        ("4p_coh2_okariver_frontline", 6_000),
        // The harbour joins its mark outside the playable square.
        ("8p_nordwind", 3_500),
        ("8p_redball_express", 650),
    ] {
        let m = a.maps.iter().find(|m| m.name == name).expect("a ranked map");
        assert!(m.water_cells >= least, "{name}: {} of {least} cells", m.water_cells);
    }
    // Hard cases that left the ranked pool and are still in the map list.
    let vfs = live_vfs().expect("installed, as the report is there");
    for (name, least) in [
        // Cut at 8,000 cells, in the middle of the river.
        ("4_6_rostov", 13_000),
        // The mark lies outside the playable square.
        ("2p_arnhem_checkpoint", 2_000),
        ("4p_trois_pont", 2_500),
    ] {
        let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let cells: usize = crate::terrain::flood_water_cells(&map).basins.iter().map(|(_, cells)| cells.len()).sum();
        assert!(cells >= least, "{name}: {cells} of {least} cells");
    }
}

/// No pink or plain fallback: every texture a prop, road, splat or paint layer names loads.
#[test]
fn m73_every_texture_on_every_map_loads() {
    let Some(a) = report("textures") else { return };
    a.none("ground textures missing", |m| &m.textures);
    assert!(a.untextured.is_empty(), "props without their texture: {:#?}", a.untextured);
}

/// No pitch-black, whited-out or NaN light on any of the 50 maps.
#[test]
fn m73_every_map_has_sane_light_fog_and_sky() {
    let Some(a) = report("light") else { return };
    a.none("bad light values", |m| &m.light);
}

/// Models the parser used to throw away whole, because the model's own name says "damage",
/// are drawn; a boat no longer wears its wreck's planks over its whole hull.
#[test]
fn m73_damaged_parts_are_told_from_damaged_models() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    for ebp in [
        "building_damaged_2x2",
        "building_damaged_3x2",
        "coal_elevator_01",
        "coal_elevator_02",
        "coal_elevator_03",
        "farmfence_dmg_01",
        "maple_damage_state_01",
        "oak_damage_state_01",
    ] {
        assert!(matches!(props::load_prop_art(&vfs, &index, ebp), PropArt::Drawn(_)), "{ebp} is drawn");
    }
    let path = index.resolve_rgm_path(&vfs, "boat_m_01").expect("the boat's model");
    let all = RgmModel::parse(&vfs.read(&path).unwrap()).unwrap();
    let PropArt::Drawn(intact) = props::load_prop_art(&vfs, &index, "boat_m_01") else { panic!("the boat is drawn") };
    let tris = |m: &RgmModel| props::model_triangles(m).len();
    assert!(tris(&intact) > 100 && tris(&intact) < tris(&all), "{} of {}", tris(&intact), tris(&all));
}

/// The felled tree retail leaves 3.5 m over Oka River's bank is set down on it, and only once.
#[test]
fn m73_a_hovering_tree_is_set_down() {
    let Some(vfs) = live_vfs() else { return };
    const TREE: &str = "blasted_tree_03";
    let map = ScenarioMap::load_from_vfs(&vfs, "4p_coh2_okariver_frontline").expect("Oka River");
    let PropArt::Drawn(tree) = props::load_prop_art(&vfs, &BlueprintArtIndex::build(&vfs), TREE) else {
        panic!("the tree is drawn");
    };
    let models = HashMap::from([(TREE.to_string(), tree)]);
    let mut trees: Vec<_> = map.placed_entities.iter().filter(|p| p.ebp_name == TREE).cloned().collect();
    let before: Vec<f32> = trees.iter().map(|p| p.pos[1]).collect();
    assert!(props::settle_hovering_props(&map, &models, &mut trees) >= 1);
    let most = before.iter().zip(&trees).map(|(y, p)| y - p.pos[1]).fold(0.0, f32::max);
    assert!((3.0..4.0).contains(&most), "down {most:.2} m");
    assert_eq!(props::settle_hovering_props(&map, &models, &mut trees), 0);
}
