//! BUG-681: off-map guns that watch an area fire at what their side sees in it.
use super::abilities::execution_audit_tests::{range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::overwatch_zones::{RETAIL_OVERWATCH, WatchedGround};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::BTreeMap;

/// Every `overwatch_action` table under `t`, in file order.
fn actions(t: &RgdTable, out: &mut Vec<RgdTable>) {
    for child in t.entries.iter().filter_map(|e| e.value.as_table()) {
        let file = child.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
        if file.to_ascii_lowercase().contains("overwatch_action") {
            out.push(child.clone());
        }
        actions(child, out);
    }
}

#[test]
fn live_overwatch_rows_match_their_ability_files() {
    let Some(l) = live() else { return };
    for row in RETAIL_OVERWATCH {
        let file = format!("/{}.rgd", row.ability);
        let path = l
            .vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.starts_with("attrib/abilities/") && p.ends_with(&file))
            .expect(row.ability);
        let mut found = Vec::new();
        actions(&l.rgd(&path).root, &mut found);
        let num = |t: &RgdTable, k: &[&str]| t.get_path(k).and_then(RgdValue::as_f32);
        let same = |t: &RgdTable| {
            let near = |k: &str, v: f32| num(t, &[k]).is_some_and(|r| (r - v).abs() < 0.01);
            let ground = match row.ground {
                WatchedGround::Circle(r) => {
                    num(t, &["area_info", "radius"]).is_some_and(|x| (x - r).abs() < 0.01)
                }
                _ => {
                    let kind = t.get_path(&["area_info", "area_type"]);
                    kind.and_then(RgdValue::as_str) != Some("circle")
                }
            };
            near("interval_min", row.interval_min)
                && near("interval_multiplier", row.interval_multiplier)
                && near("interval_reset_delay", row.interval_reset_delay)
                && ground
        };
        assert!(
            found.iter().any(same),
            "{} group {} has no such overwatch_action in {path}",
            row.ability,
            row.group
        );
    }
}

/// A Soviet player with Anti-Tank Overwatch posted at (0, 60), a spotter near it, and enemy
/// vehicles at `at`.
fn watch(at: &[(&str, f32, f32)]) -> Option<(SimWorld, SquadId, Vec<SquadId>)> {
    let l = live()?;
    let mut w = range_world(&l.db, Faction::Soviet, 5);
    let spotter = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 30.0, 0.0)?;
    w.squads.get_mut(&spotter)?.vision_radius = 90.0;
    let foes: Vec<SquadId> = at
        .iter()
        .map(|(stem, x, z)| spawn(&mut w, &l, 1, stem, *x, *z, 0.0).unwrap())
        .collect();
    let row = RETAIL_DOCTRINE_ABILITIES.iter().find(|r| {
        r.abilities
            .iter()
            .any(|a| a.ends_with("anti_tank_overwatch"))
    })?;
    let live = w.stats.retail_barrages.get(row.rgd_path)?.clone();
    assert!(w.post_overwatch(0, 0, row.name, &live, 0, (0.0, 60.0), 1.0));
    Some((w, spotter, foes))
}

/// Play `secs`; the ground every shell that starts in that time is aimed at.
fn shells(w: &mut SimWorld, secs: u32) -> Vec<(f32, f32)> {
    let mut seen: std::collections::BTreeSet<u32> = w.grenades.iter().map(|g| g.id).collect();
    let mut out = Vec::new();
    for _ in 0..secs * SIM_TICK_HZ {
        for s in w.squads.values_mut() {
            s.hold_fire = true;
            s.model_hps.fill(1.0e6);
            s.hp_per_model = 1.0e6;
        }
        w.step();
        for g in &w.grenades {
            if seen.insert(g.id) {
                out.push((g.target_x, g.target_z));
            }
        }
    }
    out
}

#[test]
fn anti_tank_overwatch_goes_round_every_vehicle_it_sees() {
    let tanks = [
        ("panzer_iv_squad_mp", -30.0, 60.0),
        ("panzer_iv_squad_mp", 30.0, 60.0),
        ("panzer_iv_squad_mp", 0.0, 95.0),
    ];
    let Some((mut w, _, foes)) = watch(&tanks) else {
        return;
    };
    assert_eq!(w.overwatch_zones[0].radius(), Some(50.0));
    let fell = shells(&mut w, 40);
    let mut each: BTreeMap<SquadId, usize> = BTreeMap::new();
    for (x, z) in &fell {
        let near = |id: &&SquadId| {
            let s = &w.squads[*id];
            dist_sq(s.x, s.z, *x, *z)
        };
        let id = foes.iter().min_by(|a, b| near(a).total_cmp(&near(b)));
        *each.entry(*id.unwrap()).or_default() += 1;
    }
    assert_eq!(each.len(), 3, "{each:?}");
    let (lo, hi) = (each.values().min(), each.values().max());
    assert!(hi.unwrap() - lo.unwrap() <= 2, "{each:?}");
}

#[test]
fn anti_tank_overwatch_leaves_infantry_and_far_tanks_alone() {
    let marks = [
        ("grenadier_squad_mp", 5.0, 60.0),
        ("panzer_iv_squad_mp", 60.0, 60.0),
    ];
    let Some((mut w, ..)) = watch(&marks) else {
        return;
    };
    assert_eq!(shells(&mut w, 30), []);
}

#[test]
fn anti_tank_overwatch_stops_when_its_side_loses_sight() {
    let Some((mut w, spotter, _)) = watch(&[("panzer_iv_squad_mp", 0.0, 70.0)]) else {
        return;
    };
    assert!(shells(&mut w, 15).len() >= 3);
    w.squads.remove(&spotter);
    w.step();
    assert_eq!(shells(&mut w, 15), [], "nobody sees the tank any more");
}
