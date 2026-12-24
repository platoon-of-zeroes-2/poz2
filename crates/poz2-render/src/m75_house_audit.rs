//! Milestone 75 Lane B (BUG-417): every destructible house on the 44 automatch maps draws
//! its whole intact shell: every wall and roof panel (`PANM`) it packs, the ribbon reveals
//! (`RMG`) that line its window and door openings, and every window and door the `.rgo`
//! fits it with, each in its intact state.

use std::collections::{BTreeMap, BTreeSet};

use poz2_art::{BlueprintArtIndex, parse_rgo_default_strips, parse_rgo_mesh_sets, rgm_strips};
use poz2_map::ScenarioMap;
use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_vfs::Vfs;

use crate::m66_world_tests::live_vfs;
use crate::props;

/// What one house draws against what its files hold.
#[derive(Debug, Default)]
pub(crate) struct HouseDraw {
    /// Wall, floor and roof panels in the `.rgm`, and how many of them are drawn.
    pub panels: usize,
    pub panels_drawn: usize,
    /// Ribbon groups (`RMG`: the reveals, sills and lintels of each opening) in the
    /// `.rgm`, how many are drawn, and their drawn triangles.
    pub ribbon_groups: usize,
    pub ribbon_groups_drawn: usize,
    pub ribbon_tris: usize,
    /// Window and door fittings the `.rgo` places (one mesh-set family each), and how
    /// many of them show an intact strip.
    pub fittings: usize,
    pub fittings_drawn: usize,
    /// Fittings drawn in a damaged, open or smashed state.
    pub fittings_damaged: Vec<String>,
    /// Fittings that belong only to another `building_variation` (another storefront).
    pub other_variation: usize,
}

/// The fitting a mangled strip or set name belongs to (`<!--mangled:win_150x150_104-->...`
/// is fitting `win_150x150_104`), if it is a window or door.
fn fitting_of(name: &str) -> Option<String> {
    let l = name.to_ascii_lowercase();
    let inner = l.strip_prefix("<!--mangled:")?.split_once("-->")?.0.to_string();
    (inner.starts_with("win") || inner.contains("window") || inner.starts_with("door")).then_some(inner)
}

fn is_damaged_strip(name: &str) -> bool {
    let l = name.rsplit("-->").next().unwrap_or(name).to_ascii_lowercase();
    ["damage", "dam0", "dmg", "open", "broken", "destroyed"].iter().any(|w| l.contains(w))
}

pub(crate) fn measure_house(vfs: &Vfs, index: &BlueprintArtIndex, ebp: &str) -> Option<HouseDraw> {
    let path = index.resolve_rgm_path(vfs, ebp)?;
    let bytes = vfs.read(&path).ok()?;
    let (panels, panels_drawn) = props::panel_counts(&bytes)?;
    if panels == 0 {
        return None;
    }
    let (ribbon_groups, ribbon_groups_drawn, ribbon_tris) = props::ribbon_counts(&bytes);
    let mut out = HouseDraw {
        panels,
        panels_drawn,
        ribbon_groups,
        ribbon_groups_drawn,
        ribbon_tris,
        ..Default::default()
    };
    let rgo_bytes = vfs.read(&path.replace(".rgm", ".rgo")).ok();
    let Some(rgo) = rgo_bytes.as_deref().and_then(parse_rgo_default_strips) else {
        return Some(out);
    };
    let sets = rgo_bytes.as_deref().and_then(|b| parse_rgo_mesh_sets(b).ok()).unwrap_or_default();
    let mut fittings: BTreeSet<String> = BTreeSet::new();
    // The mesh set that shows each strip: retail names some intact sets' strips as if
    // damaged (`stone02_church` shows `..._window_short_damaged_open` from its set
    // `accessory_stone_window_short`), so the set's own name says which state it is.
    let mut set_of: BTreeMap<String, String> = BTreeMap::new();
    for set in &sets {
        if let Some(f) = fitting_of(&set.name) {
            fittings.insert(f);
        }
        for strip in &set.strips {
            set_of.entry(strip.clone()).or_insert_with(|| set.name.clone());
        }
    }
    let strips = rgm_strips(&bytes).ok()?;
    let mut intact: BTreeSet<String> = BTreeSet::new();
    let mut variant: BTreeSet<String> = BTreeSet::new();
    for s in &strips {
        let Some(f) = fitting_of(&s.name) else { continue };
        if rgo.in_other_variation(&s.name) {
            variant.insert(f.clone());
        }
        // Shown by the `.rgo`, or a strip it never mentions, which its name decides about
        // (`RgmModel::parse_placed`): `door_107x175_cottage_healthy` under a set that
        // names a `door_173x262_fancyarch_01` the model does not have.
        let unlisted = !rgo.shows(&s.name) && !rgo.hides(&s.name);
        if !rgo.shows(&s.name) && !(unlisted && !is_damaged_strip(&s.name)) {
            continue;
        }
        let state = set_of.get(&s.name.to_ascii_lowercase()).map_or(s.name.as_str(), String::as_str);
        if is_damaged_strip(state) {
            out.fittings_damaged.push(s.name.clone());
        } else {
            intact.insert(f);
        }
    }
    // A storefront of another variation is hidden by design, not missing.
    out.other_variation = fittings.iter().filter(|f| !intact.contains(*f) && variant.contains(*f)).count();
    fittings.retain(|f| intact.contains(f) || !variant.contains(f));
    out.fittings = fittings.len();
    out.fittings_drawn = fittings.iter().filter(|f| intact.contains(*f)).count();
    Some(out)
}

/// The placed blueprints of the 44 automatch maps, with their placement counts.
fn placed_blueprints(vfs: &Vfs) -> BTreeMap<String, usize> {
    let mut placed: BTreeMap<String, usize> = BTreeMap::new();
    for (name, _) in RETAIL_AUTOMATCH_LINEUP.iter() {
        let map = ScenarioMap::load_from_vfs(vfs, name).expect("every automatch map loads");
        for p in &map.placed_entities {
            *placed.entry(p.ebp_name.clone()).or_default() += 1;
        }
    }
    placed
}

#[test]
fn bug417_brick01_3x1_draws_its_walls_roof_and_every_window() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    for ebp in ["brick01_3x1_01", "brick01_3x1_02"] {
        let d = measure_house(&vfs, &index, ebp).unwrap_or_else(|| panic!("{ebp} has no panels"));
        assert!(d.panels >= 40, "{ebp}: only {} panels", d.panels);
        assert_eq!(d.panels_drawn, d.panels, "{ebp}: wall / roof panels dropped");
        // Its window and door openings are lined, not paper-thin holes into the rooms.
        assert_eq!(d.ribbon_groups_drawn, d.ribbon_groups, "{ebp}: ribbon reveals dropped");
        assert!(d.ribbon_tris >= 80, "{ebp}: only {} ribbon triangles", d.ribbon_tris);
        assert!(d.fittings >= 8, "{ebp}: {} window and door fittings", d.fittings);
        assert_eq!(d.fittings_drawn, d.fittings, "{ebp}: a window or door is missing");
        assert!(d.fittings_damaged.is_empty(), "{ebp}: {:?}", d.fittings_damaged);
    }
}

#[test]
fn bug417_every_house_on_the_44_maps_draws_its_whole_intact_shell() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let placed = placed_blueprints(&vfs);
    let (mut houses, mut placements, mut panels, mut fittings, mut variant) = (0, 0, 0, 0, 0);
    let (mut ribboned, mut ribbon_tris) = (0, 0);
    let mut wrong = Vec::new();
    for (ebp, count) in &placed {
        let Some(d) = measure_house(&vfs, &index, ebp) else { continue };
        houses += 1;
        placements += count;
        panels += d.panels;
        fittings += d.fittings;
        variant += d.other_variation;
        ribbon_tris += d.ribbon_tris;
        if d.ribbon_groups > 0 {
            ribboned += 1;
        }
        if d.ribbon_groups_drawn != d.ribbon_groups {
            wrong.push(format!(
                "{ebp} ×{count}: {} of {} ribbon groups",
                d.ribbon_groups_drawn, d.ribbon_groups
            ));
        }
        if d.panels_drawn != d.panels {
            wrong.push(format!("{ebp} ×{count}: {} of {} panels", d.panels_drawn, d.panels));
        }
        if d.fittings_drawn != d.fittings {
            wrong.push(format!("{ebp} ×{count}: {} of {} windows/doors", d.fittings_drawn, d.fittings));
        }
        if !d.fittings_damaged.is_empty() {
            wrong.push(format!("{ebp} ×{count}: damaged fittings {:?}", d.fittings_damaged));
        }
    }
    eprintln!(
        "BUG-417: {houses} panelled houses, {placements} placements, {panels} panels, {fittings} windows/doors, \
         {variant} more in other building variations, {ribboned} with ribbon reveals ({ribbon_tris} triangles)"
    );
    assert!(houses >= 150, "only {houses} panelled houses");
    assert!(ribboned >= 100, "only {ribboned} houses line their openings with ribbons");
    assert!(wrong.is_empty(), "{} problems:\n{}", wrong.len(), wrong.join("\n"));
}
