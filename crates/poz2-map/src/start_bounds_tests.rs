//! Milestone 82 (BUG-465): every start bubble of the ranked maps sits inside the
//! playable border. Returns early when the install is not mounted.
use crate::portable_math::PortableMath;
use super::*;
use crate::catalog::RETAIL_AUTOMATCH_LINEUP;

fn mount() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

#[test]
#[ignore = "probe: prints every ranked map's start positions against its playable rect"]
fn m82_probe_start_bounds() {
    let Some(vfs) = mount() else { return };
    for &(stem, _) in RETAIL_AUTOMATCH_LINEUP {
        let Ok(map) = ScenarioMap::load_from_vfs(&vfs, &format!("/{stem}.sgb")) else {
            println!("{stem}: not loaded");
            continue;
        };
        let (hw, hh) = (
            map.info.playable_width * 0.5,
            map.info.playable_height * 0.5,
        );
        let starts: Vec<(f32, f32)> = map
            .info
            .points
            .iter()
            .filter(|p| p.ebp_name.contains("starting_position"))
            .map(|p| (p.x, p.y))
            .collect();
        let margin = starts
            .iter()
            .map(|&(x, z)| (hw - x.abs()).min(hh - z.abs()))
            .fold(f32::INFINITY, f32::min);
        println!(
            "{stem}: {}x{} margin {margin:.1} starts {:?} names {:?}",
            map.info.playable_width,
            map.info.playable_height,
            starts,
            map.info
                .points
                .iter()
                .filter(|p| p.ebp_name.contains("start"))
                .map(|p| (&p.ebp_name, p.owner_id))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
#[ignore = "probe: passable share round every start"]
fn m82_probe_start_bubbles() {
    let Some(vfs) = mount() else { return };
    for &(stem, _) in RETAIL_AUTOMATCH_LINEUP {
        let Ok(map) = ScenarioMap::load_from_vfs(&vfs, &format!("/{stem}.sgb")) else {
            continue;
        };
        let Some(im) = map.impass.as_ref() else {
            continue;
        };
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let hf = &map.heightfield;
        let mut line = format!(
            "{stem}: play {pw}x{ph} terrain {:.0}x{:.0} imps {}x{} |",
            (hf.width.saturating_sub(1)) as f32 * hf.cell_size,
            (hf.height.saturating_sub(1)) as f32 * hf.cell_size,
            im.width,
            im.height
        );
        for (x, z) in map.starting_positions() {
            let mut shares = Vec::new();
            for r in [10.0f32, 20.0, 30.0] {
                let n = 48;
                let ok = (0..n)
                    .filter(|k| {
                        let a = *k as f32 * std::f32::consts::TAU / n as f32;
                        im.is_passable_world(x + a.psin() * r, z + a.pcos() * r, pw, ph)
                    })
                    .count();
                shares.push(ok * 100 / n);
            }
            line += &format!(" ({x:.0},{z:.0}) {shares:?}");
        }
        println!("{line}");
    }
}

/// BUG-465: every start of the ranked maps (Moscow Outskirts included) has a base's worth
/// of ground inside the playable border, open ground round it, and both teams their starts.
#[test]
fn live_bug465_every_start_bubble_is_inside_the_playable_rect() {
    let Some(vfs) = mount() else { return };
    let mut bad = Vec::new();
    let mut seen = 0;
    for &(stem, _) in RETAIL_AUTOMATCH_LINEUP {
        let map = ScenarioMap::load_from_vfs(&vfs, &format!("/{stem}.sgb"))
            .unwrap_or_else(|e| panic!("{stem}: {e}"));
        seen += 1;
        let margin = map.start_bubble_margin();
        if margin < START_BUBBLE_RADIUS_M {
            bad.push(format!("{stem}: a start {margin:.1} m from the border"));
        }
        let [a, b] = map.team_starting_positions();
        if a.is_empty() || a.len() != b.len() {
            bad.push(format!("{stem}: teams {} v {}", a.len(), b.len()));
        }
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let im = map.impass.as_ref().expect("impass");
        for (x, z) in map.starting_positions() {
            let n = 48;
            let open = (0..n)
                .filter(|k| {
                    let t = *k as f32 * std::f32::consts::TAU / n as f32;
                    im.is_passable_world(x + t.psin() * 10.0, z + t.pcos() * 10.0, pw, ph)
                })
                .count();
            if open * 10 < n * 9 {
                bad.push(format!(
                    "{stem}: start ({x:.0}, {z:.0}) only {open}/{n} open at 10 m"
                ));
            }
        }
    }
    assert_eq!(seen, RETAIL_AUTOMATCH_LINEUP.len());
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Moscow Outskirts by name: its starts sit well inside the border.
#[test]
fn live_bug465_moscow_outskirts_starts_are_inside() {
    let Some(vfs) = mount() else { return };
    let moscow: Vec<&str> = RETAIL_AUTOMATCH_LINEUP
        .iter()
        .map(|&(s, _)| s)
        .filter(|s| s.contains("moscow"))
        .collect();
    assert!(!moscow.is_empty(), "Moscow Outskirts is in the ranked pool");
    for stem in moscow {
        let map = ScenarioMap::load_from_vfs(&vfs, &format!("/{stem}.sgb")).unwrap();
        assert!(
            map.start_bubble_margin() >= START_BUBBLE_RADIUS_M,
            "{stem}: {:.1} m",
            map.start_bubble_margin()
        );
    }
}
