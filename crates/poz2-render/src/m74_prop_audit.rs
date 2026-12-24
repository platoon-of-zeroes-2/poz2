//! Milestone 74 (BUG-397): every prop blueprint placed on the 44 automatch maps draws exactly
//! the strips its retail `.rgo` shows on a freshly placed object, at full detail. The measure
//! is retail's own: strip triangle counts from the `.rgm`, states and levels of detail from the
//! `.rgo`.

use std::collections::BTreeMap;

use poz2_art::{BlueprintArtIndex, parse_rgo_default_strips, rgm_strips, strip_lod_level};
use poz2_map::ScenarioMap;
use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;
use poz2_vfs::Vfs;

use crate::m66_world_tests::live_vfs;
use crate::props;

/// One placed blueprint: triangles drawn, and what its `.rgo` asks for.
struct Drawn {
    triangles: usize,
    /// Triangles of the strips the `.rgo` shows, at their highest detail.
    shown: usize,
    /// Triangles of strips the `.rgo` does not mention, which names decide about.
    unlisted: usize,
}

fn measure(vfs: &Vfs, index: &BlueprintArtIndex, ebp: &str) -> Option<Drawn> {
    let path = index.resolve_rgm_path(vfs, ebp)?;
    let bytes = vfs.read(&path).ok()?;
    let rgo = parse_rgo_default_strips(&vfs.read(&path.replace(".rgm", ".rgo")).ok()?)?;
    let model = props::parse_intact(vfs, &path, &bytes)?;
    let strips = rgm_strips(&bytes).ok()?;
    let level = |name: &str| if rgo.is_full_detail(name) { 0 } else { strip_lod_level(name) };
    let shown: Vec<_> = strips.iter().filter(|s| rgo.shows(&s.name)).collect();
    let nearest = shown.iter().map(|s| level(&s.name)).min().unwrap_or(0);
    Some(Drawn {
        triangles: model.submeshes.iter().map(|s| s.indices.len() / 3).sum(),
        shown: shown.iter().filter(|s| level(&s.name) == nearest).map(|s| s.triangles).sum(),
        unlisted: strips.iter().filter(|s| !rgo.shows(&s.name) && !rgo.hides(&s.name)).map(|s| s.triangles).sum(),
    })
}

#[test]
fn bug397_every_placed_prop_draws_its_full_health_set() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    let mut placed: BTreeMap<String, usize> = BTreeMap::new();
    for (name, _) in RETAIL_AUTOMATCH_LINEUP.iter() {
        let map = ScenarioMap::load_from_vfs(&vfs, name).expect("every automatch map loads");
        for p in &map.placed_entities {
            *placed.entry(p.ebp_name.clone()).or_default() += 1;
        }
    }
    let (mut audited, mut wrong) = (0, Vec::new());
    for (ebp, count) in &placed {
        let Some(d) = measure(&vfs, &index, ebp) else { continue };
        audited += 1;
        if d.triangles < d.shown || d.triangles > d.shown + d.unlisted {
            wrong.push(format!("{ebp} ×{count}: draws {}, retail {} + {} unlisted", d.triangles, d.shown, d.unlisted));
        }
    }
    eprintln!("BUG-397: {audited} blueprints with an .rgo, {} placements in all", placed.values().sum::<usize>());
    assert!(audited > 900, "only {audited} blueprints were read");
    assert!(wrong.is_empty(), "{} of {audited}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn bug397_the_horsa_and_its_kin_draw_true_full_health_lod0() {
    let Some(vfs) = live_vfs() else { return };
    let index = BlueprintArtIndex::build(&vfs);
    for (ebp, triangles, was) in [
        // The skin hangs on strips named `crs_debris_*`, dropped for their name.
        ("horsa_left_wing", 8691, 1000),
        ("horsa_right_wing", 8691, 1000),
        ("horsa_left_wing_tip", 9656, 968),
        ("horsa_cockpit", 5357, 1715),
        // Boughs and boards a damaged object sheds are on the healthy one too.
        ("elm_01", 3898, 2821),
        ("dead_hedges_01", 3333, 2183),
        ("wagon_03", 580, 82),
        ("coal_elevator_01", 1100, 660),
        // The felled trunk lay over the standing one.
        ("pine_s_russia_04_winter", 6043, 10393),
        // Every half-smashed version of the wall was drawn over the whole one.
        ("sandbag_wall_02", 1449, 4875),
        // The smashed bunker over the whole one.
        ("german_bunker", 1916, 6531),
        // The 105 mm gun and the dozer blade on a plain 76 mm wreck.
        ("map_object_m4sherman_76mm", 9817, 12891),
        // All five building stages of a finished barricade.
        ("barricade_dirt", 2332, 3774),
        // The far-off version, named `LOD_healthy_*`, over the near one.
        ("wooden_power_transistor_pole", 1394, 1801),
        // Already right: two healthy halves, not the five smashed versions BUG-397 counted.
        ("canal_retaining_wall_01", 126, 126),
    ] {
        let d = measure(&vfs, &index, ebp).unwrap_or_else(|| panic!("{ebp} has a model and an .rgo"));
        assert_eq!((d.triangles, d.shown), (triangles, triangles), "{ebp} drew {was} before");
    }
}
