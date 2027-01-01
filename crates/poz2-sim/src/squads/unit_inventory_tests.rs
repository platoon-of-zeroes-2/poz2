//! Milestone 63: the five-army retail unit inventory.
//!
//! For every playable squad, team weapon, emplacement and vehicle (the 163 `sbps` of
//! [`ArmyStatsDb::squad_kits`]) this module reads the live `AttribArchive.sga`
//! (patch 4.0.24336.0) on its own, spawns the unit in a live sim world and compares the two
//! over every parameter the sim models:
//!
//! - economy: manpower / munitions / fuel, population, build time, reinforce price and time;
//! - body: soldier count, hit points, target size, front and rear armour, speed, sight;
//! - loadout: the weapon every soldier carries at spawn, spawn slot weapons, weapon slots,
//!   a vehicle's secondary guns;
//! - weapons: damage, accuracy, penetration, range bands, reload, cooldown, magazine, burst,
//!   aim and wind times, moving multipliers, suppression, blast radius and falloff, scatter;
//! - veterancy: every rank's experience threshold and every permanent modifier
//!   (multiplications, additions and the ones aimed at a single ability);
//! - abilities and upgrades: price, recharge, range, duration, install time and slot size;
//! - commander abilities (all five armies' doctrines): command points, munitions, recharge.
//!
//! Not in this inventory: which base building trains a unit (the sim's production tree is
//! keyed by its 13 roles, not by `sbps`) and camouflage (Milestone 50's own live tests).
//!
//! Milestone 64: the Jaeger Infantry packages and Heavy Engineers arm individual soldiers
//! with their retail G43s / Vickers K (`live_m63_jaeger_and_heavy_engineer_packages_arm_per_soldier`).
//! The one deliberate deviation is JD's (2026-12-14, BUG-218): the Heavy Engineers' Vickers K
//! fills one weapon slot; the retail item authors no `slot_size`.
//!
//! [`ALLOWED`] lists the deliberate simplifications, one line each. The gate
//! `live_m63_inventory_has_no_unexpected_drift` fails on any other difference and on any
//! allow-list row that no longer matches a difference. The live tests return early when
//! the install is not mounted. `report_m63_inventory` prints the whole inventory:
//! `cargo test -p poz2-sim --lib report_m63_inventory -- --ignored --nocapture`.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeMap, BTreeSet};

// ---- the inventory ------------------------------------------------------------------------

/// One difference between the sim and the archive.
#[derive(Debug, Clone, PartialEq)]
struct Drift {
    cat: &'static str,
    stem: String,
    param: String,
    sim: String,
    retail: String,
}

#[derive(Default)]
struct Inventory {
    drifts: Vec<Drift>,
    /// Comparisons made, per category.
    checked: BTreeMap<&'static str, usize>,
    units: usize,
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= (b.abs() * 1e-3).max(1e-3)
}

impl Inventory {
    fn num(&mut self, cat: &'static str, stem: &str, param: &str, sim: f32, retail: f32) {
        *self.checked.entry(cat).or_default() += 1;
        if !close(sim, retail) {
            self.drifts.push(Drift {
                cat,
                stem: stem.to_string(),
                param: param.to_string(),
                sim: format!("{sim}"),
                retail: format!("{retail}"),
            });
        }
    }

    fn txt(&mut self, cat: &'static str, stem: &str, param: &str, sim: &str, retail: &str) {
        *self.checked.entry(cat).or_default() += 1;
        if sim != retail {
            self.drifts.push(Drift {
                cat,
                stem: stem.to_string(),
                param: param.to_string(),
                sim: sim.to_string(),
                retail: retail.to_string(),
            });
        }
    }
}

// ---- reading the archive ------------------------------------------------------------------

fn f(t: &RgdTable, p: &[&str]) -> Option<f32> {
    t.get_path(p).and_then(RgdValue::as_f32)
}

fn avg(t: &RgdTable, p: &[&str]) -> Option<f32> {
    let tbl = t.get_path(p).and_then(RgdValue::as_table)?;
    let mn = tbl.get("min").and_then(RgdValue::as_f32)?;
    let mx = tbl.get("max").and_then(RgdValue::as_f32).unwrap_or(mn);
    Some((mn + mx) * 0.5)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Soldier,
    Gun,
    Vehicle,
    Structure,
}

/// One `squad_loadout_ext` row.
struct Ent {
    n: u32,
    stem: String,
    kind: Kind,
    root: RgdTable,
}

fn ents(l: &Live, stem: &str) -> Vec<Ent> {
    let sbps = l.rgd(&l.sbps[stem]);
    let Some(list) = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in &list.entries {
        let Some(t) = e.value.as_table() else {
            continue;
        };
        let n = t
            .get("num")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0)
            .round() as u32;
        let ty = t
            .get("type")
            .and_then(RgdValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        if n == 0 || ty.is_empty() {
            continue;
        }
        let Some(path) = l.ebps.get(&ty) else {
            continue;
        };
        let kind = if path.contains("/team_weapons/") {
            Kind::Gun
        } else if path.contains("/soldiers/") {
            Kind::Soldier
        } else if path.contains("/buildings/") {
            Kind::Structure
        } else {
            Kind::Vehicle
        };
        out.push(Ent {
            n,
            stem: ty,
            kind,
            root: l.rgd(path).root,
        });
    }
    out
}

/// Weapons of every `combat_ext.hardpoints` entry, in order (`weapon_table` rows).
fn hardpoints(root: &RgdTable) -> Vec<Vec<String>> {
    let Some(hps) = root
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    hps.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .map(|hp| {
            hp.get("weapon_table")
                .and_then(RgdValue::as_table)
                .map(|wt| {
                    wt.entries
                        .iter()
                        .filter_map(|w| w.value.as_table()?.get("weapon")?.as_str())
                        .filter(|w| !w.is_empty())
                        .map(str::to_ascii_lowercase)
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

/// The weapon an entity fires on its own: the first named weapon of its hardpoints.
fn first_weapon(root: &RgdTable) -> Option<(String, usize)> {
    hardpoints(root)
        .into_iter()
        .enumerate()
        .find_map(|(i, ws)| ws.into_iter().next().map(|w| (w, i + 1)))
}

fn rgd_by_stem(l: &Live, dir: &str, stem: &str) -> Option<RgdTable> {
    let suffix = format!("/{}.rgd", stem.to_ascii_lowercase());
    let path = l
        .vfs
        .iter()
        .find(|e| e.vfs_path.starts_with(dir) && e.vfs_path.ends_with(&suffix))?
        .vfs_path
        .clone();
    Some(l.rgd(&path).root)
}

/// Index of every rgd under `dir`, by file stem.
fn index(l: &Live, dir: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if p.starts_with(dir)
            && let Some(stem) = p.rsplit('/').next().and_then(|n| n.strip_suffix(".rgd"))
        {
            out.entry(stem.to_string()).or_insert_with(|| p.to_string());
        }
    }
    out
}

fn collect_strings(t: &RgdTable, key: &str, out: &mut Vec<String>) {
    for v in t.get_all(key) {
        if let Some(s) = v.as_str()
            && !s.is_empty()
        {
            out.push(s.to_ascii_lowercase());
        }
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            collect_strings(sub, key, out);
        }
    }
}

/// Raw weapon numbers of one `attrib/weapon/**` file, as `(field, value)`.
fn raw_weapon(wb: &RgdTable) -> BTreeMap<&'static str, f32> {
    let mut out = BTreeMap::new();
    let mut put = |k: &'static str, v: Option<f32>| {
        if let Some(v) = v {
            out.insert(k, v);
        }
    };
    let (dn, dx) = (
        f(wb, &["damage", "min"]).unwrap_or(0.0),
        f(wb, &["damage", "max"]).unwrap_or(0.0),
    );
    put(
        "damage",
        Some(if dn > 0.0 && dx > 0.0 {
            (dn + dx) * 0.5
        } else {
            dn.max(dx)
        }),
    );
    put("range_max", f(wb, &["range", "max"]));
    put("range_min", f(wb, &["range", "min"]));
    for (k, n) in [
        ("dist_near", "near"),
        ("dist_mid", "mid"),
        ("dist_far", "far"),
    ] {
        put(k, f(wb, &["range", "distance", n]));
    }
    for (k, n) in [("acc_near", "near"), ("acc_mid", "mid"), ("acc_far", "far")] {
        put(k, f(wb, &["accuracy", n]));
    }
    for (k, n) in [("pen_near", "near"), ("pen_mid", "mid"), ("pen_far", "far")] {
        put(k, f(wb, &["penetration", n]));
    }
    put("reload", avg(wb, &["reload", "duration"]));
    put("reload_frequency", avg(wb, &["reload", "frequency"]));
    put("cooldown", avg(wb, &["cooldown", "duration"]));
    let bursts = wb
        .get_path(&["burst", "can_burst"])
        .and_then(RgdValue::as_bool)
        .unwrap_or(false);
    put("can_burst", Some(if bursts { 1.0 } else { 0.0 }));
    if bursts {
        put("burst_duration", avg(wb, &["burst", "duration"]));
        put("burst_rate_of_fire", avg(wb, &["burst", "rate_of_fire"]));
    }
    put("fire_aim_time", avg(wb, &["aim", "fire_aim_time"]));
    put("ready_aim_time", avg(wb, &["aim", "ready_aim_time"]));
    put("wind_up", f(wb, &["fire", "wind_up"]));
    put("wind_down", f(wb, &["fire", "wind_down"]));
    put("moving_accuracy", f(wb, &["moving", "accuracy_multiplier"]));
    put("moving_cooldown", f(wb, &["moving", "cooldown_multiplier"]));
    put("moving_burst", f(wb, &["moving", "burst_multiplier"]));
    put(
        "disable_moving_firing",
        wb.get_path(&["moving", "disable_moving_firing"])
            .and_then(RgdValue::as_bool)
            .map(|b| if b { 1.0 } else { 0.0 }),
    );
    let inf_supp = wb
        .get("target_type_table")
        .and_then(RgdValue::as_table)
        .and_then(|ttt| {
            ttt.entries.iter().find_map(|e| {
                let row = e.value.as_table()?;
                (row.get("unit_type")?
                    .as_str()?
                    .eq_ignore_ascii_case("infantry"))
                .then(|| f(row, &["weapon_multipliers", "suppression_multiplier"]))
                .flatten()
            })
        })
        .filter(|v| *v > 0.0)
        .unwrap_or(1.0);
    put(
        "suppression",
        f(wb, &["suppression", "amount"]).map(|v| v.max(0.0) * inf_supp),
    );
    put(
        "nearby_suppression_radius",
        f(wb, &["suppression", "nearby_suppression_radius"]),
    );
    put(
        "nearby_suppression_mult",
        f(wb, &["suppression", "nearby_suppression_multiplier"]),
    );
    put("aoe_radius", f(wb, &["area_effect", "area_info", "radius"]));
    for (k, n) in [
        ("aoe_dist_near", "near"),
        ("aoe_dist_mid", "mid"),
        ("aoe_dist_far", "far"),
    ] {
        put(k, f(wb, &["area_effect", "distance", n]));
    }
    for (k, n) in [
        ("aoe_dmg_near", "near"),
        ("aoe_dmg_mid", "mid"),
        ("aoe_dmg_far", "far"),
    ] {
        put(k, f(wb, &["area_effect", "damage", n]));
    }
    for (k, n) in [
        ("aoe_supp_near", "near"),
        ("aoe_supp_mid", "mid"),
        ("aoe_supp_far", "far"),
    ] {
        put(k, f(wb, &["area_effect", "suppression", n]));
    }
    put(
        "aoe_max_members",
        wb.get_path(&["area_effect", "damage_max_members_per_squad"])
            .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|i| i as f32))),
    );
    put("scatter_angle", f(wb, &["scatter", "angle_scatter"]));
    put(
        "scatter_distance_max",
        f(wb, &["scatter", "distance_scatter_max"]),
    );
    put(
        "scatter_distance_ratio",
        f(wb, &["scatter", "distance_scatter_ratio"]),
    );
    out
}

/// Compare one fielded weapon with its retail file, field by field.
fn weapon_check(
    inv: &mut Inventory,
    l: &Live,
    stem: &str,
    slot: &str,
    w: &WeaponStats,
    weapon_stem: &str,
) {
    let cat = "weapon";
    let Some(path) = l.weapons.get(&weapon_stem.to_ascii_lowercase()) else {
        inv.txt(
            cat,
            stem,
            &format!("{slot}[{weapon_stem}] file"),
            "fielded",
            "missing",
        );
        return;
    };
    let rgd = l.rgd(path);
    let Some(wb) = rgd.root.get("weapon_bag").and_then(RgdValue::as_table) else {
        return;
    };
    let raw = raw_weapon(wb);
    let g = |k: &str| raw.get(k).copied();
    let tag = |p: &str| format!("{slot}[{weapon_stem}] {p}");
    let mut num = |p: &str, sim: f32, retail: Option<f32>| {
        if let Some(r) = retail {
            inv.num(cat, stem, &tag(p), sim, r);
        }
    };
    num("damage", w.damage, g("damage"));
    num("range max", w.range_far, g("range_max"));
    num("accuracy near", w.acc_near, g("acc_near"));
    num("accuracy mid", w.acc_mid, g("acc_mid"));
    num("accuracy far", w.acc_far, g("acc_far"));
    num("penetration near", w.pen_near, g("pen_near"));
    num("penetration mid", w.pen_mid, g("pen_mid"));
    num("penetration far", w.pen_far, g("pen_far"));
    // Distance bands: only the authored positive ones are values (0 and -1 are sentinels).
    num(
        "distance near",
        w.range_near,
        g("dist_near").filter(|v| *v > 0.0),
    );
    num(
        "distance mid",
        w.range_mid,
        g("dist_mid").filter(|v| *v > 0.0),
    );
    num(
        "distance far",
        w.far_breakpoint(),
        g("dist_far").filter(|v| *v > 0.0 && g("range_max").is_some_and(|m| *v <= m)),
    );
    num("reload", w.reload_secs, g("reload"));
    num(
        "magazine",
        w.mag_size as f32,
        g("reload_frequency").map(|v| v.round() + 1.0),
    );
    // A single-shot gun with no authored cooldown waits out its reload: the loader's rule.
    let cd = g("cooldown").unwrap_or(0.0);
    if cd > 0.05 || w.mag_size > 1 || w.is_mortar {
        num(
            "cooldown",
            w.cooldown_secs,
            Some(if cd > 0.05 { cd } else { 0.0 }),
        );
    }
    num(
        "burst",
        if w.burst_duration_secs > 0.0 || w.rounds_per_burst > 1 {
            1.0
        } else {
            0.0
        },
        g("can_burst"),
    );
    num("burst duration", w.burst_duration_secs, g("burst_duration"));
    num(
        "burst rate of fire",
        w.burst_rate_of_fire,
        g("burst_rate_of_fire"),
    );
    num("fire aim time", w.aim_time_secs, g("fire_aim_time"));
    num("ready aim time", w.ready_aim_time_secs, g("ready_aim_time"));
    num("wind up", w.wind_up_secs, g("wind_up"));
    num("wind down", w.wind_down_secs, g("wind_down"));
    num("moving accuracy", w.moving_acc_mult, g("moving_accuracy"));
    num(
        "moving cooldown",
        w.moving_cooldown_mult,
        g("moving_cooldown").filter(|v| *v > 0.0),
    );
    num(
        "moving burst",
        w.moving_burst_mult,
        g("moving_burst").filter(|v| *v > 0.0),
    );
    num(
        "no fire on the move",
        if w.disable_moving_firing { 1.0 } else { 0.0 },
        g("disable_moving_firing"),
    );
    num("suppression", w.suppression_per_shot, g("suppression"));
    num(
        "nearby suppression radius",
        w.nearby_suppression_radius,
        g("nearby_suppression_radius"),
    );
    num(
        "nearby suppression share",
        w.nearby_suppression_mult,
        g("nearby_suppression_mult")
            .filter(|_| g("nearby_suppression_radius").is_some_and(|r| r > 0.0)),
    );
    num("scatter angle", w.scatter_angle_deg, g("scatter_angle"));
    num(
        "scatter distance max",
        w.scatter_distance_max,
        g("scatter_distance_max"),
    );
    num(
        "scatter distance ratio",
        w.scatter_distance_ratio,
        g("scatter_distance_ratio"),
    );
    // The blast: radius, bands and damage shares.
    if let Some(r) = g("aoe_radius") {
        num("blast radius", w.aoe_radius, Some(r));
        if r > 0.05 {
            if let (Some(n), Some(m), Some(fa)) =
                (g("aoe_dist_near"), g("aoe_dist_mid"), g("aoe_dist_far"))
            {
                num(
                    "blast band near",
                    w.aoe.near_frac * r,
                    Some(n.clamp(0.0, r)),
                );
                num(
                    "blast band mid",
                    w.aoe.mid_frac * r,
                    Some(m.clamp(n.clamp(0.0, r), r)),
                );
                num(
                    "blast band far",
                    w.aoe.far_frac * r,
                    Some(fa.max(m.clamp(n.clamp(0.0, r), r))),
                );
            }
            if let (Some(n), Some(m), Some(fa)) =
                (g("aoe_dmg_near"), g("aoe_dmg_mid"), g("aoe_dmg_far"))
            {
                num("blast damage near", w.aoe.near_mult, Some(n));
                num(
                    "blast damage mid",
                    w.aoe.near_mult * w.aoe.mid_mult,
                    Some(m),
                );
                num(
                    "blast damage far",
                    w.aoe.near_mult * w.aoe.far_mult,
                    Some(fa),
                );
            }
            num(
                "blast soldiers per squad",
                w.aoe.max_members as f32,
                g("aoe_max_members"),
            );
            num(
                "blast suppression near",
                w.aoe_suppression[0],
                g("aoe_supp_near"),
            );
            num(
                "blast suppression mid",
                w.aoe_suppression[1],
                g("aoe_supp_mid"),
            );
            num(
                "blast suppression far",
                w.aoe_suppression[2],
                g("aoe_supp_far"),
            );
        }
    }
}

// ---- the sim side -------------------------------------------------------------------------

fn army_of(l: &Live, stem: &str) -> Faction {
    l.db.squad_kits
        .get(stem)
        .and_then(|k| Faction::from_code(&k.faction))
        .unwrap_or(Faction::Soviet)
}

fn world(l: &Live, army: Faction) -> SimWorld {
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    };
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 6363,
            players: vec![(0, army), (1, foe)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 900;
    }
    w
}

fn playable(l: &Live) -> Vec<String> {
    let mut v: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    v.sort();
    v
}

// ---- one unit -----------------------------------------------------------------------------

fn inventory_unit(inv: &mut Inventory, l: &Live, stem: &str) {
    let Some(bp) = l.try_blueprint(stem) else {
        inv.txt("roster", stem, "fielded", "no", "yes");
        return;
    };
    let army = army_of(l, stem);
    let mut w = world(l, army);
    let Some(id) = w.spawn_blueprint(0, bp.clone()) else {
        inv.txt("roster", stem, "spawns", "no", "yes");
        return;
    };
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    let s = w.squads[&id].clone();
    let sbps = l.rgd(&l.sbps[stem]).root;
    let all = ents(l, stem);
    inv.units += 1;
    if all.is_empty() {
        inv.txt("roster", stem, "retail loadout", "fielded", "empty");
        return;
    }

    // -- economy --
    let sum = |k: &[&str]| {
        all.iter()
            .map(|e| e.n as f32 * f(&e.root, k).unwrap_or(0.0))
            .sum::<f32>()
    };
    inv.num(
        "economy",
        stem,
        "manpower",
        s.cost_mp,
        sum(&["cost_ext", "time_cost", "cost", "manpower"]),
    );
    inv.num(
        "economy",
        stem,
        "munitions",
        bp.cost_mun,
        sum(&["cost_ext", "time_cost", "cost", "munition"]),
    );
    inv.num(
        "economy",
        stem,
        "fuel",
        s.cost_fuel,
        sum(&["cost_ext", "time_cost", "cost", "fuel"]),
    );
    inv.num(
        "economy",
        stem,
        "population",
        s.popcap as f32,
        sum(&["population_ext", "personnel_pop"])
            + f(&sbps, &["squad_population_ext", "personnel_pop"]).unwrap_or(0.0),
    );
    inv.num(
        "economy",
        stem,
        "build time",
        bp.build_time_secs,
        sum(&["cost_ext", "time_cost", "time_seconds"]),
    );

    // -- body --
    let soldiers: Vec<&Ent> = all.iter().filter(|e| e.kind == Kind::Soldier).collect();
    let gun = all.iter().find(|e| e.kind == Kind::Gun);
    let body: &Ent = soldiers
        .iter()
        .copied()
        .max_by(|a, b| a.n.cmp(&b.n).then(std::cmp::Ordering::Greater))
        .unwrap_or(&all[0]);
    let models: u32 = if soldiers.is_empty() {
        1
    } else {
        soldiers.iter().map(|e| e.n).sum()
    };
    inv.num("body", stem, "models", s.max_models as f32, models as f32);
    inv.num(
        "body",
        stem,
        "hit points",
        s.hp_per_model,
        f(&body.root, &["health_ext", "hitpoints"]).unwrap_or(0.0),
    );
    inv.num(
        "body",
        stem,
        "target size",
        s.target_size,
        f(&body.root, &["health_ext", "target_size"]).unwrap_or(0.0),
    );
    inv.num(
        "body",
        stem,
        "armor",
        s.armor_front,
        f(&body.root, &["health_ext", "armor"]).unwrap_or(0.0),
    );
    if body.kind == Kind::Vehicle {
        // Soldiers have no facing: only a vehicle's rear armour is a value.
        inv.num(
            "body",
            stem,
            "rear armor",
            s.armor_rear,
            f(&body.root, &["health_ext", "rear_armor"]).unwrap_or(0.0),
        );
    }
    // A gun on a carriage (it rolls: its own `speed_max`, a turn rate under 200 deg/s) sets
    // the pace of its crew; a carried gun moves at the crew's.
    let speed_of = |e: &Ent| f(&e.root, &["moving_ext", "speed_max"]).unwrap_or(0.0);
    let carriage = gun.filter(|g| {
        let rot = f(&g.root, &["moving_ext", "rotation_rate"]).unwrap_or(0.0);
        speed_of(g) > 0.5 && rot > 0.0 && rot < 200.0
    });
    inv.num(
        "body",
        stem,
        "speed",
        s.speed,
        carriage.map_or_else(|| speed_of(body), speed_of),
    );
    // The squad sees as far as its best pair of eyes (a Pak 43's gun sees nothing, its crew 35 m).
    let sight = all
        .iter()
        .filter_map(|e| f(&e.root, &["sight_ext", "sight_package", "outer_radius"]))
        .fold(0.0f32, f32::max);
    inv.num("body", stem, "sight", s.vision_radius, sight);
    // Mixed squads: every soldier entity's own body numbers against the squad's one set.
    for e in &soldiers {
        for (name, path, sim) in [
            (
                "hit points",
                &["health_ext", "hitpoints"][..],
                s.hp_per_model,
            ),
            (
                "target size",
                &["health_ext", "target_size"][..],
                s.target_size,
            ),
            ("armor", &["health_ext", "armor"][..], s.armor_front),
        ] {
            if !std::ptr::eq(*e, body) {
                inv.num(
                    "body",
                    stem,
                    &format!("{} {name}", e.stem),
                    sim,
                    f(&e.root, path).unwrap_or(0.0),
                );
            }
        }
    }

    // -- reinforce --
    let pct = |k: &str| f(&sbps, &["squad_reinforce_ext", "time_cost_percentage", k]);
    if let (Some(cp), false) = (pct("cost_percentage"), soldiers.is_empty()) {
        let (cost, secs) = w.reinforce_cost_and_time(army, id);
        let unit_mp = f(&body.root, &["cost_ext", "time_cost", "cost", "manpower"]).unwrap_or(0.0);
        let unit_secs = f(&body.root, &["cost_ext", "time_cost", "time_seconds"]).unwrap_or(0.0);
        inv.num(
            "economy",
            stem,
            "reinforce manpower",
            cost,
            (unit_mp * cp).round(),
        );
        inv.num(
            "economy",
            stem,
            "reinforce time",
            secs,
            unit_secs * pct("time_percentage").unwrap_or(1.0),
        );
    }

    // -- loadout --
    let mut retail_load: BTreeMap<String, u32> = BTreeMap::new();
    let mut sim_load: BTreeMap<String, u32> = BTreeMap::new();
    let spawn_upgrades: Vec<String> = {
        let mut v = Vec::new();
        if let Some(t) = sbps
            .get_path(&["squad_upgrade_apply_ext", "upgrades"])
            .and_then(RgdValue::as_table)
        {
            collect_strings(t, "upgrade", &mut v);
        }
        v
    };
    let upgrade_idx = index(l, "attrib/upgrade/");
    let slot_idx = index(l, "attrib/slot_item/");
    // Retail spawn slot items: the ones the spawn upgrades add and the unconditional
    // `squad_action_apply_ext` `slot_item_add` actions (not those a requirement gates).
    let mut spawn_items: Vec<String> = Vec::new();
    for u in &spawn_upgrades {
        let Some(p) = upgrade_idx.get(u) else {
            continue;
        };
        collect_strings(&l.rgd(p).root, "slot_item", &mut spawn_items);
    }
    if let Some(actions) = sbps
        .get_path(&["squad_action_apply_ext", "actions"])
        .and_then(RgdValue::as_table)
    {
        for v in actions.get_all("slot_item_add") {
            if let Some(t) = v.as_table() {
                collect_strings(t, "slot_item", &mut spawn_items);
            }
        }
    }
    let mut spawn_slot_weapons: Vec<String> = Vec::new();
    let mut spawn_slots_used = 0.0f32;
    for it in &spawn_items {
        let Some(bag) = slot_idx.get(it).map(|p| l.rgd(p).root) else {
            continue;
        };
        let Some(wpn) = bag
            .get_path(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .map(str::to_ascii_lowercase)
            .filter(|w| !w.is_empty())
        else {
            continue;
        };
        spawn_slots_used += f(&bag, &["slot_item_bag", "slot_size"]).unwrap_or(0.0);
        spawn_slot_weapons.push(wpn);
    }
    if let Some(g) = gun {
        // A team weapon fights with its gun.
        let retail = first_weapon(&g.root).map(|w| w.0).unwrap_or_default();
        inv.txt("loadout", stem, "gun", &s.weapon.weapon_stem, &retail);
    } else if !soldiers.is_empty() {
        for e in &soldiers {
            if let Some((wpn, _)) = first_weapon(&e.root) {
                *retail_load.entry(wpn).or_default() += e.n;
            }
        }
        // Slot weapons replace a soldier's own weapon, most numerous first.
        for wpn in &spawn_slot_weapons {
            if let Some((k, _)) = retail_load
                .iter()
                .max_by_key(|(_, n)| **n)
                .map(|(k, n)| (k.clone(), *n))
            {
                let n = retail_load.get_mut(&k).unwrap();
                *n -= 1;
                if *n == 0 {
                    retail_load.remove(&k);
                }
            }
            *retail_load.entry(wpn.clone()).or_default() += 1;
        }
        let carried: u32 = s.slot_weapons.iter().map(|sw| sw.carriers).sum();
        if s.max_models > carried {
            *sim_load.entry(s.weapon.weapon_stem.clone()).or_default() += s.max_models - carried;
        }
        for sw in &s.slot_weapons {
            *sim_load.entry(sw.weapon.weapon_stem.clone()).or_default() += sw.carriers;
        }
        let show = |m: &BTreeMap<String, u32>| {
            m.iter()
                .map(|(k, n)| format!("{n}x {k}"))
                .collect::<Vec<_>>()
                .join(" + ")
        };
        inv.txt(
            "loadout",
            stem,
            "soldier weapons",
            &show(&sim_load),
            &show(&retail_load),
        );
        inv.num(
            "loadout",
            stem,
            "weapon slots",
            s.weapon_slots_max as f32,
            f(&sbps, &["squad_item_slot_ext", "num_slots"]).unwrap_or(0.0),
        );
        inv.num(
            "loadout",
            stem,
            "weapon slots filled at spawn",
            s.weapon_slots_used as f32,
            spawn_slots_used,
        );
    } else {
        // Every weapon the vehicle fires on its own: the first weapon of each hardpoint that
        // deals damage and searches for targets itself (`enable_auto_target_search`). Dummy
        // set-up weapons and the guns only an ability fires (barrages, petards, rockets) drop out.
        // Milestone 69 (BUG-280): a spawn upgrade's gun stands in for its hardpoint's own.
        let mut mounted: BTreeMap<usize, String> = hardpoints(&body.root)
            .iter()
            .enumerate()
            .filter_map(|(i, ws)| Some((i + 1, ws.first()?.clone())))
            .collect();
        let (fitted, cleared) = l.spawn_guns(&body.root);
        mounted.retain(|hp, _| !cleared.contains(hp));
        mounted.extend(fitted);
        let retail_auto: BTreeSet<String> = mounted
            .into_values()
            .filter(|ws| {
                l.weapons.get(ws).is_some_and(|p| {
                    l.rgd(p)
                        .root
                        .get("weapon_bag")
                        .and_then(RgdValue::as_table)
                        .is_some_and(|wb| {
                            f(wb, &["damage", "max"]).unwrap_or(0.0) > 0.0
                                && wb
                                    .get_path(&["behaviour", "enable_auto_target_search"])
                                    .and_then(RgdValue::as_bool)
                                    .unwrap_or(true)
                        })
                })
            })
            .collect();
        let mut sim_auto: BTreeSet<String> = s
            .secondary_weapons
            .iter()
            .filter(|x| x.is_stock())
            .map(|x| x.weapon_stem.clone())
            .collect();
        let holds = crate::squads::retail_roster_tables::primary_holds_auto_fire(
            s.role,
            crate::squads::retail_roster_tables::fire_rule(&s.retail_squad, &s.weapon),
        );
        if !holds && !s.weapon.weapon_stem.is_empty() {
            sim_auto.insert(s.weapon.weapon_stem.clone());
        }
        let show = |m: &BTreeSet<String>| m.iter().cloned().collect::<Vec<_>>().join(" + ");
        inv.txt(
            "loadout",
            stem,
            "weapons that fire on their own",
            &show(&sim_auto),
            &show(&retail_auto),
        );
    }
    let spawn_set: BTreeSet<String> = spawn_upgrades.iter().cloned().collect();
    let sim_spawn: BTreeSet<String> = s
        .installed_upgrades
        .iter()
        .map(|u| u.to_ascii_lowercase())
        .collect();
    let show = |m: &BTreeSet<String>| m.iter().cloned().collect::<Vec<_>>().join(" + ");
    inv.txt(
        "loadout",
        stem,
        "spawn upgrades",
        &show(&sim_spawn),
        &show(&spawn_set),
    );

    // -- weapons --
    if !s.weapon.weapon_stem.is_empty() {
        weapon_check(inv, l, stem, "main", &s.weapon, &s.weapon.weapon_stem);
    }
    for sw in &s.slot_weapons {
        weapon_check(inv, l, stem, "slot", &sw.weapon, &sw.weapon.weapon_stem);
    }
    for sec in s.secondary_weapons.iter().filter(|x| x.is_stock()) {
        weapon_check(inv, l, stem, "secondary", &sec.weapon, &sec.weapon_stem);
    }

    // -- veterancy --
    let primary_hp = gun
        .or(Some(body))
        .and_then(|e| first_weapon(&e.root))
        .map_or(1, |w| w.1 as u8);
    let raw = retail_vet(&sbps, primary_hp);
    inv.num(
        "veterancy",
        stem,
        "ranks",
        s.vet_ranks.len() as f32,
        raw.len() as f32,
    );
    for (i, ((xp, mods), r)) in raw.iter().zip(&s.vet_ranks).enumerate() {
        let rank = i + 1;
        inv.num(
            "veterancy",
            stem,
            &format!("rank {rank} experience"),
            r.xp_required,
            *xp,
        );
        // Build rate lives in Milestone 42's table: this rank's own step.
        let build = crate::construction::construction_rates::retail_construct_rate(stem, rank as u8)
            / crate::construction::construction_rates::retail_construct_rate(stem, rank as u8 - 1).max(1e-6);
        let fields: [(&str, &str, f32); 30] = [
            ("damage_weapon_modifier", "add", r.damage_add),
            ("detect_global_camouflage_radius", "add", r.detect_camo_add),
            ("accuracy_weapon_modifier", "mult", r.accuracy_mult),
            (
                "received_accuracy_modifier",
                "mult",
                r.received_accuracy_mult,
            ),
            ("received_damage_modifier", "mult", r.received_damage_mult),
            ("cooldown_weapon_modifier", "mult", r.cooldown_mult),
            ("reload_weapon_modifier", "mult", r.reload_mult),
            ("armor_modifier", "mult", r.armor_mult),
            ("armor_modifier", "add", r.armor_add),
            ("speed_maximum_modifier", "mult", r.speed_mult),
            ("weapon_penetration_modifier", "mult", r.penetration_mult),
            ("range_weapon_modifier", "mult", r.range_mult),
            ("range_weapon_modifier", "add", r.range_add),
            ("sight_radius_modifier", "mult", r.sight_mult),
            ("sight_radius_modifier", "add", r.sight_add),
            ("weapon_suppression_modifier", "mult", r.suppression_mult),
            ("damage_weapon_modifier", "mult", r.damage_mult),
            ("health_maximum_modifier", "mult", r.max_hp_mult),
            ("health_maximum_modifier", "add", r.bonus_hp),
            ("rotation_speed_modifier", "mult", r.rotation_mult),
            (
                "horizontal_speed_weapon_modifier",
                "mult",
                r.turret_traverse_mult,
            ),
            ("weapon_scatter", "mult", r.scatter_mult),
            (
                "entity_veterency_experience_modifier",
                "mult",
                r.kill_xp_mult,
            ),
            ("weapon_burst_length_modifier", "mult", r.burst_length_mult),
            (
                "weapon_burst_rate_of_fire_modifier",
                "mult",
                r.burst_rof_mult,
            ),
            ("reinforce_radius_modifier", "mult", r.reinforce_radius_mult),
            ("squad_cost_manpower_modifier", "mult", r.squad_cost_mp_mult),
            ("capture_rate_squad_modifier", "mult", r.capture_rate_mult),
            (
                "capture_revert_rate_squad_modifier",
                "mult",
                r.capture_revert_rate_mult,
            ),
            ("construction_rate", "mult", build),
        ];
        let identity = |usage: &str| if usage == "mult" { 1.0 } else { 0.0 };
        let get = |file: &str, usage: &str, ability: &str| {
            mods.get(&(file.to_string(), usage.to_string(), ability.to_string()))
                .copied()
                .unwrap_or(identity(usage))
        };
        for (file, usage, sim) in fields {
            inv.num(
                "veterancy",
                stem,
                &format!("rank {rank} {file} {usage}"),
                sim,
                get(file, usage, ""),
            );
        }
        // Modifiers aimed at one ability.
        let mut abilities: BTreeSet<String> =
            r.ability_mods.iter().map(|m| m.ability.clone()).collect();
        abilities.extend(mods.keys().filter(|k| !k.2.is_empty()).map(|k| k.2.clone()));
        for ab in &abilities {
            let m = r
                .ability_mod(ab)
                .cloned()
                .unwrap_or_else(|| crate::stats::VetAbilityMod::new(ab));
            for (file, usage, sim) in [
                ("ability_recharge_time_modifier", "mult", m.recharge_mult),
                ("ability_recharge_time_modifier", "add", m.recharge_add),
                ("ability_max_range_modifier", "mult", m.range_mult),
                ("ability_max_range_modifier", "add", m.range_add),
                ("ability_cost_munition_multiplier", "mult", m.cost_mun_mult),
                ("ability_cost_munition_multiplier", "add", m.cost_mun_add),
                ("ability_duration_time_modifier", "mult", m.duration_mult),
            ] {
                inv.num(
                    "veterancy",
                    stem,
                    &format!("rank {rank} {file} {usage} on {ab}"),
                    sim,
                    get(file, usage, ab),
                );
            }
        }
        // Anything else the archive grants at this rank.
        for ((file, usage, ab), v) in mods {
            let known = if ab.is_empty() {
                fields.iter().any(|(k, u, _)| k == file && u == usage)
            } else {
                file.starts_with("ability_")
                    && (usage == "mult" || file != "ability_duration_time_modifier")
            };
            if !known && !close(*v, identity(usage)) {
                let on = if ab.is_empty() {
                    String::new()
                } else {
                    format!(" on {ab}")
                };
                inv.txt(
                    "veterancy",
                    stem,
                    &format!("rank {rank} {file} {usage}{on}"),
                    "not modeled",
                    &format!("{v}"),
                );
            }
        }
    }

    // -- abilities and upgrades --
    if let Some(kit) = l.db.squad_kits.get(stem) {
        for a in &kit.abilities {
            let Some(root) = rgd_by_stem(l, "attrib/abilities/", &a.stem) else {
                inv.txt(
                    "ability",
                    stem,
                    &format!("{} file", a.stem),
                    "fielded",
                    "missing",
                );
                continue;
            };
            let Some(bag) = root.get("ability_bag").and_then(RgdValue::as_table) else {
                continue;
            };
            let tag = |p: &str| format!("{} {p}", a.stem);
            inv.num(
                "ability",
                stem,
                &tag("manpower"),
                a.cost_mp,
                f(bag, &["cost", "manpower"]).unwrap_or(0.0),
            );
            inv.num(
                "ability",
                stem,
                &tag("munitions"),
                a.cost_mun,
                f(bag, &["cost", "munition"]).unwrap_or(0.0),
            );
            inv.num(
                "ability",
                stem,
                &tag("fuel"),
                a.cost_fuel,
                f(bag, &["cost", "fuel"]).unwrap_or(0.0),
            );
            inv.num(
                "ability",
                stem,
                &tag("recharge"),
                a.recharge_secs,
                f(bag, &["recharge_time"]).unwrap_or(0.0).max(0.0),
            );
            inv.num(
                "ability",
                stem,
                &tag("range"),
                a.range_max,
                f(bag, &["range"]).unwrap_or(0.0).max(0.0),
            );
            inv.num(
                "ability",
                stem,
                &tag("duration"),
                a.duration_secs,
                f(bag, &["duration_time"]).unwrap_or(0.0).max(0.0),
            );
        }
        for u in &kit.upgrades {
            let Some(p) = upgrade_idx.get(&u.stem) else {
                inv.txt(
                    "upgrade",
                    stem,
                    &format!("{} file", u.stem),
                    "fielded",
                    "missing",
                );
                continue;
            };
            let root = l.rgd(p).root;
            let Some(bag) = root.get("upgrade_bag").and_then(RgdValue::as_table) else {
                continue;
            };
            let tag = |p: &str| format!("{} {p}", u.stem);
            inv.num(
                "upgrade",
                stem,
                &tag("manpower"),
                u.cost_mp,
                f(bag, &["time_cost", "cost", "manpower"]).unwrap_or(0.0),
            );
            inv.num(
                "upgrade",
                stem,
                &tag("munitions"),
                u.cost_mun,
                f(bag, &["time_cost", "cost", "munition"]).unwrap_or(0.0),
            );
            inv.num(
                "upgrade",
                stem,
                &tag("fuel"),
                u.cost_fuel,
                f(bag, &["time_cost", "cost", "fuel"]).unwrap_or(0.0),
            );
            inv.num(
                "upgrade",
                stem,
                &tag("install time"),
                u.time_secs,
                f(bag, &["time_cost", "time_seconds"]).unwrap_or(0.0),
            );
            // Free weapon slots the purchase needs: the largest `required_slot_item_size` of
            // its requirements that is not negated.
            let need = bag
                .get("requirements")
                .and_then(RgdValue::as_table)
                .map_or(0.0, |r| free_slots_needed(r, false));
            inv.num(
                "upgrade",
                stem,
                &tag("free weapon slots needed"),
                u.slot_item_size as f32,
                need,
            );
            // What it then holds and hands out: the items its actions add, in order, while
            // they fit the slots it asked for (plus the ones it hands back first).
            let info = |it: &String| {
                slot_idx.get(it).map_or((0.0, String::new()), |p| {
                    let r = l.rgd(p).root;
                    (
                        f(&r, &["slot_item_bag", "slot_size"]).unwrap_or(0.0),
                        r.get_path(&["slot_item_bag", "weapon", "weapon"])
                            .and_then(RgdValue::as_str)
                            .map(|w| {
                                w.rsplit(['\\', '/'])
                                    .next()
                                    .unwrap_or(w)
                                    .trim_end_matches(".lua")
                                    .to_ascii_lowercase()
                            })
                            .unwrap_or_default(),
                    )
                })
            };
            let real = |w: &str| {
                !w.is_empty()
                    && !["dummy", "no_fire", "nofire", "fake"]
                        .iter()
                        .any(|k| w.contains(k))
            };
            let (mut added, mut removed) = (Vec::new(), Vec::new());
            if let Some(actions) = bag.get("actions").and_then(RgdValue::as_table) {
                actions_named(actions, "action\\slot_item_add.lua", &mut added);
                actions_named(actions, "action\\slot_item_remove.lua", &mut removed);
            }
            // An item the squad was never fielded with gives nothing back (issue #109: the
            // Obersoldaten's infrared StG 44s name the MG 34 of the rival package).
            let mut starts = spawn_items.clone();
            removed.retain(|it| {
                let at = starts.iter().position(|s| s.rsplit(['\\', '/']).next() == Some(it));
                at.map(|i| starts.remove(i)).is_some()
            });
            let added: Vec<(f32, String)> = added.iter().map(info).collect();
            let removed: Vec<(f32, String)> = removed.iter().map(info).collect();
            let back: f32 = removed.iter().map(|i| i.0).sum();
            let weapon = added
                .iter()
                .map(|i| i.1.clone())
                .find(|w| real(w))
                .unwrap_or_default();
            let mut room = if need > 0.0 {
                need + back
            } else {
                f32::INFINITY
            };
            let (mut held, mut armed) = (0.0f32, 0.0f32);
            for (size, w) in &added {
                if *size <= room {
                    room -= size;
                    held += size;
                    if real(w) && *w == weapon {
                        armed += 1.0;
                    }
                }
            }
            armed -= removed
                .iter()
                .filter(|i| real(&i.1) && i.1 == weapon)
                .count() as f32;
            inv.num(
                "upgrade",
                stem,
                &tag("weapon slots held"),
                u.slots_taken as f32,
                (held - back).max(0.0),
            );
            inv.num(
                "upgrade",
                stem,
                &tag("weapons handed out"),
                u.weapons_granted as f32,
                armed.max(0.0),
            );
        }
    }
}

/// Every rank of the squad's live veterancy table: its experience and every permanent,
/// unconditional modifier, keyed `(file, "mult" | "add", ability)`. A multiplication and a
/// `multiply_add` both land in `"mult"` (the latter as `1 + value`). Weapon modifiers count
/// on hardpoint `primary_hp` only; modifiers behind a state requirement (moving, in cover)
/// and timed or UI-only actions are not rank modifiers.
#[allow(clippy::type_complexity)]
fn retail_vet(
    sbps: &RgdTable,
    primary_hp: u8,
) -> Vec<(f32, BTreeMap<(String, String, String), f32>)> {
    fn walk(t: &RgdTable, hp: u8, out: &mut BTreeMap<(String, String, String), f32>) {
        let r = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
        if let Some(m) = r.strip_prefix("modifiers\\") {
            let file = m.trim_end_matches(".lua").to_string();
            let target = t
                .get("target_type_name")
                .and_then(RgdValue::as_str)
                .unwrap_or("");
            if let Some(n) = target
                .strip_prefix("hardpoint_")
                .and_then(|n| n.parse::<u8>().ok())
                && n != hp
            {
                return;
            }
            let ability = if t.get("application_type").and_then(RgdValue::as_str)
                == Some("apply_to_ability")
            {
                target.to_string()
            } else {
                String::new()
            };
            let v = t.get("value").and_then(RgdValue::as_f32).unwrap_or(0.0);
            match t
                .get("usage_type")
                .and_then(RgdValue::as_str)
                .unwrap_or("multiplication")
            {
                "multiplication" => *out.entry((file, "mult".into(), ability)).or_insert(1.0) *= v,
                "multiply_add" => {
                    *out.entry((file, "mult".into(), ability)).or_insert(1.0) *= 1.0 + v
                }
                "addition" => *out.entry((file, "add".into(), ability)).or_insert(0.0) += v,
                _ => {}
            }
            return;
        }
        if r == "action\\requirement_action.lua" {
            let gated = t
                .get("requirement_table")
                .and_then(RgdValue::as_table)
                .is_some_and(|rt| {
                    format!("{rt:?}").contains("required_in_state")
                        || rt.entries.iter().any(|e| {
                            e.value
                                .as_table()
                                .and_then(|x| x.get("$REF"))
                                .and_then(RgdValue::as_str)
                                == Some("requirements\\required_not.lua")
                        })
                });
            if gated {
                return;
            }
        }
        if r == "action\\apply_modifiers_action.lua" {
            let permanent = t
                .get("permanent")
                .and_then(RgdValue::as_bool)
                .unwrap_or(true);
            if !permanent && f(t, &["duration"]).unwrap_or(0.0) > 0.0 {
                return;
            }
        }
        if matches!(
            r,
            "action\\ui_unit_modifier_action.lua"
                | "action\\add_aura.lua"
                | "action\\delay.lua"
                | "action\\scar_function_call.lua"
        ) {
            return;
        }
        for e in &t.entries {
            if let Some(sub) = e.value.as_table() {
                walk(sub, hp, out);
            }
        }
    }
    let Some(rl) = sbps
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    // Squads with two race tables (OKW: a legacy 3-rank one and the live 5-rank one) use the longer.
    let mut best = Vec::new();
    for race in &rl.entries {
        let Some(ri) = race
            .value
            .as_table()
            .and_then(|r| r.get_path(&["info", "veterancy_rank_info"]))
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let mut ranks = Vec::new();
        for rank in ri.get_all("veterancy_rank") {
            let Some(rk) = rank.as_table() else { continue };
            let mut mods = BTreeMap::new();
            for sect in [
                "squad_actions",
                "squad_entity_actions",
                "leader_actions",
                "non_leader_actions",
            ] {
                if let Some(sec) = rk.get(sect).and_then(RgdValue::as_table) {
                    walk(sec, primary_hp, &mut mods);
                }
            }
            ranks.push((f(rk, &["experience_value"]).unwrap_or(0.0), mods));
        }
        if ranks.len() > best.len() {
            best = ranks;
        }
    }
    best
}

/// `slot_item` of every `action_ref` action under `t` (`slot_item_add` / `slot_item_remove`).
fn actions_named(t: &RgdTable, action_ref: &str, out: &mut Vec<String>) {
    if t.get("$REF").and_then(RgdValue::as_str) == Some(action_ref) {
        if let Some(it) = t
            .get("slot_item")
            .and_then(RgdValue::as_str)
            .filter(|v| !v.is_empty())
        {
            out.push(
                it.rsplit(['\\', '/'])
                    .next()
                    .unwrap_or(it)
                    .to_ascii_lowercase(),
            );
        }
        return;
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            actions_named(sub, action_ref, out);
        }
    }
}

/// The largest `required_slot_item_size.required_free_slot_size` under `t` that no
/// `required_not` negates (`0` when there is none). One way of a `required_any_in_list` is not
/// needed: the minesweepers ask for a free slot or a perk every army has.
fn free_slots_needed(t: &RgdTable, negated: bool) -> f32 {
    let r = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
    if r == "requirements\\required_slot_item_size.lua" {
        return if negated {
            0.0
        } else {
            f(t, &["required_free_slot_size"]).unwrap_or(0.0)
        };
    }
    if r == "requirements\\required_any_in_list.lua" {
        return 0.0;
    }
    let negated = negated != (r == "requirements\\required_not.lua");
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .map(|sub| free_slots_needed(sub, negated))
        .fold(0.0, f32::max)
}

// ---- commander abilities ------------------------------------------------------------------

/// The highest `required_resource` command-point gate anywhere under `t`.
fn command_points(t: &RgdTable) -> Option<f32> {
    let mut best = t
        .get("required_resource")
        .and_then(RgdValue::as_table)
        .and_then(|r| f(r, &["resource", "command"]))
        .filter(|v| *v >= 0.0);
    for e in &t.entries {
        if let Some(sub) = e.value.as_table()
            && let Some(v) = command_points(sub)
        {
            best = Some(best.map_or(v, |b: f32| b.max(v)));
        }
    }
    best
}

/// Every doctrine ability the sim reads live: its command points against the retail
/// unlock upgrade and ability, and the ability's own munitions price and recharge.
fn inventory_commanders(inv: &mut Inventory, l: &Live) -> usize {
    let upgrades = index(l, "attrib/upgrade/");
    let mut paths: Vec<&String> = l.db.doctrine_abilities.keys().collect();
    paths.sort();
    let mut n = 0;
    for path in paths {
        let spec = &l.db.doctrine_abilities[path];
        if !spec.live || !l.vfs.iter().any(|e| &e.vfs_path == path) {
            continue;
        }
        let root = l.rgd(path).root;
        let Some(bag) = root
            .get("commander_ability_bag")
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let name = path
            .trim_start_matches("attrib/commander_ability/")
            .trim_end_matches(".rgd");
        let stem_of = |k: &str| {
            bag.get(k)
                .and_then(RgdValue::as_str)
                .map(|v| {
                    v.rsplit(['\\', '/'])
                        .next()
                        .unwrap_or(v)
                        .trim_end_matches(".lua")
                        .to_ascii_lowercase()
                })
                .filter(|v| !v.is_empty())
        };
        n += 1;
        let race = path.split('/').nth(2).unwrap_or("");
        let mut cp = 0.0f32;
        let mut ability_bag = None;
        if let Some(u) = stem_of("upgrade") {
            // The unlock upgrade sits beside the commander ability, else anywhere by name.
            let beside = path.replacen("attrib/commander_ability/", "attrib/upgrade/", 1);
            let beside = format!("{}/{u}.rgd", beside.rsplit_once('/').map_or("", |(d, _)| d));
            let found = l
                .vfs
                .iter()
                .any(|e| e.vfs_path == beside)
                .then_some(beside)
                .or_else(|| upgrades.get(&u).cloned());
            if let Some(p) = found {
                cp = cp.max(command_points(&l.rgd(&p).root).unwrap_or(0.0));
            }
        }
        if let Some(a) = stem_of("ability") {
            let suffix = format!("/{a}.rgd");
            let mut hits: Vec<&str> = l
                .vfs
                .iter()
                .map(|e| e.vfs_path.as_str())
                .filter(|p| p.starts_with("attrib/abilities/") && p.ends_with(&suffix))
                .collect();
            hits.sort_by_key(|p| p.split('/').nth(3) != Some(race));
            if let Some(p) = hits.first() {
                let r = l.rgd(p).root;
                cp = cp.max(command_points(&r).unwrap_or(0.0));
                ability_bag = r.get("ability_bag").and_then(RgdValue::as_table).cloned();
            }
        }
        inv.num(
            "commander",
            name,
            "command points",
            spec.cp_required as f32,
            cp,
        );
        if let (Some(ab), false) = (&ability_bag, spec.priced_by_squads) {
            inv.num(
                "commander",
                name,
                "munitions",
                spec.cost_mun,
                f(ab, &["cost", "munition"]).unwrap_or(0.0),
            );
            inv.num(
                "commander",
                name,
                "recharge",
                spec.recharge_secs,
                f(ab, &["recharge_time"]).unwrap_or(0.0).max(0.0),
            );
        }
    }
    n
}

fn build_inventory(l: &Live) -> (Inventory, usize) {
    let mut inv = Inventory::default();
    for stem in playable(l) {
        inventory_unit(&mut inv, l, &stem);
    }
    let commanders = inventory_commanders(&mut inv, l);
    (inv, commanders)
}

// ---- the allow-list -----------------------------------------------------------------------

/// Deliberate simplifications: `(unit, parameter, why)`. A trailing `*` matches any rest of
/// the parameter name. Every row must still match a difference (no stale rows).
const ALLOWED: &[(&str, &str, &str)] = &[
    // A launcher's set-up weapon (retail damage 0, never fired: `RetailFireRule`, Milestone 58)
    // keeps the role's inert placeholder numbers; its barrage abilities carry the real ones.
    (
        "brit_land_mattress_launcher_squad_mp",
        "main[land_mattress_dummy_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "churchill_avre_squad_mp",
        "main[churchill_turret_avre_dummy_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "katyusha_bm-13n_squad_mp",
        "main[katyusha_bm_13_16_rocket_no_fire_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "m7b1_priest_squad_mp",
        "main[m7b1_priest_m2a1_105mm_dummy_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "panzerwerfer_squad_mp",
        "main[panzerwerfer_rockets_nofire_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
        "main[walking_stuka_rockets_nofire_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "sexton_spg_squad_mp",
        "main[sexton_dummy_mp] *",
        "set-up dummy, never fired",
    ),
    (
        "t34_calliope_squad_mp",
        "main[t34_calliope_rocket_no_fire_mp] *",
        "set-up dummy, never fired",
    ),
    // Retail sniper rifles author damage 0 and kill by the `soldier_sniped` critical. The sim
    // carries the hit on a stand-in 80 that only soldiers take (`WeaponStats::snipe_only`).
    (
        "sniper_squad_mp",
        "main[g43_sniper_sniper_mp] damage",
        "stand-in damage for the sniped critical",
    ),
    (
        "sniper_team_mp",
        "main[mosin_nagant_sniper_rifle_mp] damage",
        "stand-in damage for the sniped critical",
    ),
    // Retail soldier files author `speed_max` 0.1 here (soldiers move by posture, not by
    // this number: the squads walk like any other in the game); the sim keeps 3.
    (
        "obersoldaten_squad_mp",
        "speed",
        "retail soldier speed_max 0.1 is not their pace",
    ),
    (
        "terror_officer_squad_mp",
        "speed",
        "retail soldier speed_max 0.1 is not their pace",
    ),
    // The roster's British mortar row is a walking team that stands in for the emplacement
    // (an immobile two-mortar pit, sight 10); the emplacement itself is the Sappers' Mortar Pit.
    (
        "brit_3_inch_mortar_team_mp",
        "speed",
        "walking stand-in for the emplacement",
    ),
    (
        "brit_3_inch_mortar_team_mp",
        "sight",
        "walking stand-in for the emplacement",
    ),
    (
        "brit_3_inch_mortar_team_mp",
        "weapons that fire on their own",
        "stand-in fires one of the pit's two mortars",
    ),
    // An emplaced gun authors its field construction time as its build time; the sim trains
    // it through a production queue capped at 90 s (Milestone 58).
    (
        "howitzer_105mm_le_fh18_artillery_mp",
        "build time",
        "construction time, queue capped at 90 s",
    ),
    (
        "okw_howitzer_105mm_le_fh18_artillery_mp",
        "build time",
        "construction time, queue capped at 90 s",
    ),
    (
        "m1937_152mm_ml_20_artillery_mp",
        "build time",
        "construction time, queue capped at 90 s",
    ),
    (
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
        "build time",
        "construction time, queue capped at 90 s",
    ),
    (
        "pak43_88mm_at_gun_squad_mp",
        "build time",
        "construction time, queue capped at 90 s",
    ),
    // One doctrine slot stands for both retail call-ins: the WC51 (0 CP) and the M3 assault
    // group (2 CP).
    (
        "aef/commander/ability/mechanized_assault_group",
        "command points",
        "one slot for the 0 CP truck and the 2 CP group",
    ),
    // The unlock arrives at 1 CP in retail but its camouflage toggles need 2: gated at 2.
    (
        "german/commander/passive/ambush_camouflage",
        "command points",
        "usable from 2 CP, as its toggles",
    ),
    // Unlock passives: the 90 s belongs to the hidden carrier ability, no cooldown a player runs.
    (
        "aef/commander/ability/sherman_assault_package",
        "recharge",
        "unlock passive, no player cooldown",
    ),
    (
        "aef/commander/passive/urban_assault_kit",
        "recharge",
        "unlock passive, no player cooldown",
    ),
    // BUG-278 (M69): these cards unlock a unit at a base building; nothing is cast.
    (
        "british/commander/ability/observation_valentine",
        "recharge",
        "base-building unlock, trained not cast",
    ),
    (
        "soviet/commander/passive/t34_85_unlock",
        "recharge",
        "base-building unlock, trained not cast",
    ),
    (
        "west_german/commander/ability/flammpanzer_38t_hetzer",
        "recharge",
        "base-building unlock, trained not cast",
    ),
];

fn allowed(d: &Drift) -> Option<usize> {
    ALLOWED.iter().position(|(stem, param, _)| {
        *stem == d.stem
            && param
                .strip_suffix('*')
                .map_or(*param == d.param, |pre| d.param.starts_with(pre))
    })
}

/// The gate: no difference outside [`ALLOWED`], and no [`ALLOWED`] row without a difference.
#[test]
fn live_m63_inventory_has_no_unexpected_drift() {
    let Some(l) = live() else { return };
    let (inv, commanders) = build_inventory(&l);
    assert!(
        inv.units >= 160,
        "the five armies field at least 160 playable units, found {}",
        inv.units
    );
    assert!(
        commanders >= 150,
        "at least 150 live commander abilities, found {commanders}"
    );
    let mut used = vec![false; ALLOWED.len()];
    let mut unexpected = Vec::new();
    for d in &inv.drifts {
        match allowed(d) {
            Some(i) => used[i] = true,
            None => unexpected.push(format!(
                "{} {} {}: sim {} retail {}",
                d.cat, d.stem, d.param, d.sim, d.retail
            )),
        }
    }
    let stale: Vec<String> = ALLOWED
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|((stem, param, _), _)| format!("{stem} {param}"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "{} unexpected differences from retail:\n{}",
        unexpected.len(),
        unexpected.join("\n")
    );
    assert!(
        stale.is_empty(),
        "allow-list rows that match nothing any more:\n{}",
        stale.join("\n")
    );
}

#[test]
#[ignore = "report: every difference between the sim and the archive, all five armies"]
fn report_m63_inventory() {
    let Some(l) = live() else { return };
    let (inv, commanders) = build_inventory(&l);
    for d in &inv.drifts {
        let tag = if allowed(d).is_some() {
            "allowed"
        } else {
            "DRIFT"
        };
        eprintln!(
            "M63|{tag}|{}|{}|{}|{}|{}",
            d.cat, d.stem, d.param, d.sim, d.retail
        );
    }
    let total: usize = inv.checked.values().sum();
    eprintln!(
        "M63 units {} commander abilities {commanders} comparisons {total} {:?} differences {} allowed {}",
        inv.units,
        inv.checked,
        inv.drifts.len(),
        inv.drifts.iter().filter(|d| allowed(d).is_some()).count()
    );
}

// ---- the fixes, one behaviour each --------------------------------------------------------

fn spawn_live(l: &Live, stem: &str) -> (SimWorld, SquadId) {
    let mut w = world(l, army_of(l, stem));
    let id = w
        .spawn_blueprint(0, l.try_blueprint(stem).expect("fielded"))
        .expect("spawns");
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    (w, id)
}

fn carriers_of(s: &Squad, needle: &str) -> u32 {
    s.slot_weapons
        .iter()
        .filter(|sw| sw.weapon.weapon_stem.contains(needle))
        .map(|sw| sw.carriers)
        .sum()
}

/// BUG-203: only the Guards Rifle squad spawns with PTRS-41s (two of them); the name match
/// used to hand a pair to every Soviet squad called "Guards".
#[test]
fn live_m63_only_guards_rifles_spawn_with_the_ptrs() {
    let Some(l) = live() else { return };
    let (w, id) = spawn_live(&l, "guards_troops_mp");
    assert_eq!(
        carriers_of(&w.squads[&id], "ptrs"),
        2,
        "Guards Rifle Infantry carry two PTRS-41"
    );
    assert_eq!(w.squads[&id].weapon_slots_max, 4);
    assert_eq!(w.squads[&id].weapon_slots_used, 2);
    for stem in ["guards_airbourne_mp", "guards_troops_assault_mp"] {
        let (w, id) = spawn_live(&l, stem);
        assert_eq!(
            carriers_of(&w.squads[&id], "ptrs"),
            0,
            "{stem} carries no anti-tank rifle"
        );
        assert_eq!(w.squads[&id].weapon_slots_used, 0, "{stem}");
    }
    // The other spawn weapons the archive hands out.
    let (w, id) = spawn_live(&l, "fallschirmjager_squad_mp");
    assert_eq!(carriers_of(&w.squads[&id], "fallschirmjager_gewehr_42"), 2);
    let (w, id) = spawn_live(&l, "tommy_squad_tank_hunter_mp");
    assert_eq!(carriers_of(&w.squads[&id], "boys_at_rifle"), 2);
}

/// BUG-207: the sniped critical kills a soldier whatever his health, and a rifle that only
/// snipes does nothing to a vehicle.
#[test]
fn live_m63_a_sniper_round_kills_a_soldier_at_any_health() {
    let Some(l) = live() else { return };
    for stem in [
        "sniper_squad_mp",
        "sniper_team_mp",
        "sniper_british_squad_mp",
    ] {
        let w = &l.try_blueprint(stem).unwrap().weapon;
        assert_eq!(w.snipe_health_frac, 1.0, "{stem}");
        assert_eq!(w.snipe_only, stem != "sniper_british_squad_mp", "{stem}");
    }
    let (w, id) = spawn_live(&l, "shock_troops_mp");
    let mut target = w.squads[&id].clone();
    // A veteran's health is above any rifle's damage.
    target.hp_per_model = 120.0;
    target.model_hps = vec![120.0; target.models as usize];
    let before = target.model_hps.len();
    let mut spared = target.clone();
    apply_hits_to_random_models_with(&mut spared, &[40.0], &[0.0], 1.0, 0.0);
    assert_eq!(
        spared.model_hps.iter().filter(|h| **h > 0.0).count(),
        before,
        "a plain 40 damage hit kills nobody"
    );
    apply_hits_to_random_models_with(&mut target, &[40.0], &[0.0], 1.0, 1.0);
    assert_eq!(
        target.model_hps.iter().filter(|h| **h > 0.0).count(),
        before - 1,
        "the sniped soldier dies"
    );
    // A partial critical (Jaeger Light Infantry: 75% health and below) spares a healthy man.
    let mut healthy = spared.clone();
    healthy.model_hps = vec![120.0; before];
    apply_hits_to_random_models_with(&mut healthy, &[16.0], &[0.0], 1.0, 0.75);
    assert_eq!(
        healthy.model_hps.iter().filter(|h| **h > 0.0).count(),
        before
    );
}

/// BUG-214: a rank's bonuses aimed at one ability reach that ability, and only that one.
#[test]
fn live_m63_rank_bonuses_reach_single_abilities() {
    let Some(l) = live() else { return };
    #[allow(
        clippy::type_complexity,
        reason = "local snapshot tuple, used only in this function"
    )]
    let cases: [(
        &str,
        &str,
        &dyn Fn(&crate::squad_kits::RetailAbilitySpec) -> f32,
    ); 3] = [
        ("shock_troops_mp", "rgd_1_smoke_grenade_mp", &|a| a.cost_mun),
        (
            "penal_battalion_mp",
            "satchel_charge_throw_ability_mp",
            &|a| a.cost_mun,
        ),
        ("guards_troops_mp", "button_vehicle_mp", &|a| {
            a.duration_secs
        }),
    ];
    for (stem, ability, field) in cases {
        let (w, id) = spawn_live(&l, stem);
        let mut sq = w.squads[&id].clone();
        let base = l.db.squad_kits[stem]
            .ability(ability)
            .unwrap_or_else(|| panic!("{stem} has {ability}"))
            .clone();
        assert_eq!(
            field(&crate::abilities::squad_kit_barrages::vet_ability(&sq, &base)),
            field(&base),
            "{stem} rank 0"
        );
        sq.vet_level = sq.vet_ranks.len() as u8;
        let m = sq
            .vet_mods()
            .ability_mod(ability)
            .cloned()
            .unwrap_or_else(|| panic!("{stem} ranks touch {ability}"));
        let vet = crate::abilities::squad_kit_barrages::vet_ability(&sq, &base);
        assert_ne!(field(&vet), field(&base), "{stem} {ability}");
        assert!(
            close(vet.cost_mun, m.cost_mun(base.cost_mun))
                && close(vet.duration_secs, m.duration(base.duration_secs))
        );
        // Another ability of the same squad is untouched unless it has its own modifier.
        for other in l.db.squad_kits[stem]
            .abilities
            .iter()
            .filter(|a| sq.vet_mods().ability_mod(&a.stem).is_none())
        {
            assert_eq!(
                crate::abilities::squad_kit_barrages::vet_ability(&sq, other),
                *other,
                "{stem} {}",
                other.stem
            );
        }
    }
    // Royal Engineers Vet 3 reinforce for 23, not 26.
    let (mut w, id) = spawn_live(&l, "sapper_squad_mp");
    let (base, _) = w.reinforce_cost_and_time(Faction::British, id);
    w.squads.get_mut(&id).unwrap().vet_level = 3;
    let (vet, _) = w.reinforce_cost_and_time(Faction::British, id);
    assert!(close(vet, base * 0.884_615_4), "{base} -> {vet}");
}

/// BUG-215: an upgrade holds the slots of the items it hands out and arms as many soldiers.
#[test]
fn live_m63_upgrades_hold_the_slots_of_what_they_hand_out() {
    let Some(l) = live() else { return };
    let spec = |stem: &str, up: &str| {
        l.db.squad_kits[stem]
            .upgrade(up)
            .unwrap_or_else(|| panic!("{stem} {up}"))
            .clone()
    };
    // (squad, upgrade, free slots needed, slots held, weapons handed out)
    for (stem, up, need, held, armed) in [
        (
            "guards_airbourne_mp",
            "guard_airbourne_dp-28_lmg_package_mp",
            3,
            3,
            3,
        ),
        ("obersoldaten_squad_mp", "waffen_infrared_stg44", 0, 2, 2),
        ("volksgrenadier_squad_mp", "volks_stg44_upgrade", 2, 2, 2),
        ("guards_troops_mp", "guard_dp-28_lmg_package_mp", 2, 2, 2),
        (
            "guards_troops_assault_mp",
            "guards_thompson_sub_machine_gun_upgrade_mp",
            2,
            1,
            3,
        ),
        (
            "guards_troops_assault_mp",
            "guards_bazooka_upgrade_rebuy_mp",
            1,
            1,
            1,
        ),
        (
            "combat_engineer_squad_mp",
            "engineer_flamethrower_mp",
            1,
            1,
            1,
        ),
        (
            "combat_engineer_squad_mp",
            "engineer_minesweeper_mp",
            0,
            0,
            0,
        ),
    ] {
        let u = spec(stem, up);
        assert_eq!(
            (u.slot_item_size, u.slots_taken, u.weapons_granted),
            (need, held, armed),
            "{stem} {up}"
        );
    }
    // The offline table carries the same numbers.
    let offline = crate::squad_kits::offline_kit_static("guards_airbourne_mp").unwrap();
    assert_eq!(
        offline
            .upgrade("guard_airbourne_dp-28_lmg_package_mp")
            .map(|u| (u.slots_taken, u.weapons_granted)),
        Some((3, 3))
    );
}

/// Issue #109: the older weapon packages ask for and fill the slots of the retail items they
/// hand out, and only a weapon with a retail `drop_rate` counts as one that can fall.
#[test]
fn live_squad_upgrade_slots_match_their_files() {
    let Some(l) = live() else { return };
    let upgrade_idx = index(&l, "attrib/upgrade/");
    let bags: BTreeMap<String, RgdTable> = index(&l, "attrib/slot_item/")
        .into_iter()
        .filter_map(|(stem, p)| {
            let bag = l.rgd(&p).root.get("slot_item_bag")?.as_table()?.clone();
            Some((stem, bag))
        })
        .collect();
    let gun = |bag: &RgdTable| {
        bag.get_path(&["weapon", "weapon"])
            .and_then(RgdValue::as_str)
            .map(|w| w.rsplit(['\\', '/']).next().unwrap_or(w).to_ascii_lowercase())
            .unwrap_or_default()
    };
    let size = |bag: &RgdTable| f(bag, &["slot_size"]).unwrap_or(0.0);
    let mut own_files = 0;
    for up in [
        SquadUpgrade::Dp28,
        SquadUpgrade::Mg42Lmg,
        SquadUpgrade::Stg44,
        SquadUpgrade::Bar,
        SquadUpgrade::Bazooka,
        SquadUpgrade::Bren,
        SquadUpgrade::Piat,
        SquadUpgrade::Ptrs,
        SquadUpgrade::Panzerschreck,
    ] {
        let (stem, carriers) = retail_slot_loadout(up).unwrap();
        let file = crate::squads::squad_visual_states::legacy_upgrade_stem(up)
            .and_then(|s| upgrade_idx.get(s))
            .map(|p| l.rgd(p).root);
        let mut added = Vec::new();
        if let Some(root) = &file {
            actions_named(root, "action\\slot_item_add.lua", &mut added);
        }
        if added.is_empty() {
            // Taken from a rack: any item that hands out the gun.
            let one: Vec<f32> = bags.values().filter(|b| gun(b) == stem).map(size).collect();
            assert!(
                one.iter().any(|s| s * carriers as f32 == f32::from(up.weapon_slots())),
                "{up:?}: {one:?} a gun"
            );
        } else {
            own_files += 1;
            let filled: f32 = added.iter().map(|it| size(&bags[it])).sum();
            assert_eq!(f32::from(up.weapon_slots()), filled, "{up:?} {added:?}");
        }
        let falls = bags
            .values()
            .any(|b| gun(b) == stem && f(b, &["drop_rate"]).unwrap_or(0.0) > 0.0);
        assert_eq!(up.is_droppable_weapon(), falls, "{up:?} {stem}");
    }
    assert!(own_files >= 3, "{own_files} packages with a file of their own");
}

/// BUG-215 in play: bought through the kit button, the Airborne Guards' DP-28 package arms
/// three soldiers and fills their three slots; an Engineer flamethrower fills one.
#[test]
fn live_m63_bought_packages_arm_and_fill_as_in_retail() {
    let Some(l) = live() else { return };
    for (stem, up, needle, carriers, slots) in [
        (
            "guards_airbourne_mp",
            "guard_airbourne_dp-28_lmg_package_mp",
            "dp-28",
            3,
            3,
        ),
        (
            "combat_engineer_squad_mp",
            "engineer_flamethrower_mp",
            "flame",
            1,
            1,
        ),
    ] {
        let (mut w, id) = spawn_live(&l, stem);
        let lock = w
            .squad_retail_upgrades(id)
            .into_iter()
            .find(|v| v.spec.stem == up)
            .unwrap_or_else(|| panic!("{stem} offers {up}"))
            .locked_reason;
        if lock.is_some() {
            // A doctrine or tech gate the bare test world does not meet: the purchase path
            // is not reachable here, the spec test above still holds.
            eprintln!("{stem} {up}: locked ({lock:?}), purchase not exercised");
            continue;
        }
        assert!(w.purchase_squad_kit_upgrade(0, id, up), "{stem} {up}");
        for _ in 0..(SIM_TICK_HZ as usize * 90) {
            w.step();
        }
        let s = &w.squads[&id];
        if needle == "flame" {
            assert!(s.has_flamethrower, "{stem} {up}");
            assert_eq!(
                s.slot_weapons.iter().map(|sw| sw.carriers).sum::<u32>(),
                carriers,
                "{stem} {up} carriers"
            );
        } else {
            assert_eq!(carriers_of(s, needle), carriers, "{stem} {up} carriers");
        }
        assert_eq!(s.weapon_slots_used, slots, "{stem} {up} slots");
        let mut recount = s.clone();
        recount.refresh_weapon_slots();
        assert_eq!(
            recount.weapon_slots_used, slots,
            "{stem} {up} slots after a recount"
        );
    }
}

/// BUG-216: a package the sim files under no weapon archetype still hands out the weapons
/// its retail `slot_item_add` actions name, and holds their slots.
#[test]
fn live_m63_packages_outside_the_weapon_archetypes_hand_out_their_weapons() {
    let Some(l) = live() else { return };
    for (stem, up, needle, carriers) in [
        // Two FG42s at spawn, two more with the upgrade: the whole squad of four.
        (
            "fallschirmjager_squad_mp",
            "fallschirmjager_gewhr_42",
            "gewehr_42",
            4,
        ),
        (
            "grenadier_squad_mp",
            "grenadier_veteran_squad_leader_mp",
            "mp44",
            1,
        ),
    ] {
        let (mut w, id) = spawn_live(&l, stem);
        let spec = w
            .squad_kit(&w.squads[&id])
            .and_then(|k| k.upgrades.iter().find(|u| u.stem == up).cloned())
            .unwrap_or_else(|| panic!("{stem} offers {up}"));
        let before = w.squads[&id].weapon_slots_used;
        w.install_kit_upgrade(id, &spec);
        let s = &w.squads[&id];
        assert_eq!(carriers_of(s, needle), carriers, "{stem} {up} carriers");
        assert!(
            s.slot_weapons.iter().map(|sw| sw.carriers).sum::<u32>() <= s.models,
            "{stem} {up}: no soldier carries two"
        );
        let mut recount = s.clone();
        recount.refresh_weapon_slots();
        assert_eq!(
            recount.weapon_slots_used,
            before + spec.slots_taken,
            "{stem} {up} slots after a recount"
        );
    }
}

/// M64 (BUG-217, BUG-218): the Jaeger Infantry packages and Heavy Engineers no longer come
/// through as multipliers on the whole squad. Bought in a live world, each hands its retail
/// weapon to as many soldiers as its `slot_item_add` actions name and holds the slots its
/// items fill, exactly as the kit row the inventory reads says, with one exception JD
/// approved on 2026-12-14: the Heavy Engineers' Vickers K fills one slot where the retail
/// item authors none (`sapper_vickers_k_light_machine_gun_mp` has no `slot_size`).
#[test]
fn live_m63_jaeger_and_heavy_engineer_packages_arm_per_soldier() {
    let Some(l) = live() else { return };
    let cases = [
        (
            "grenadier_squad_mp",
            "light_infantry_package",
            CommanderSquadUpgrade::JaegerG43,
            0u8,
        ),
        (
            "panzer_grenadier_squad_mp",
            "light_infantry_panzergren_package",
            CommanderSquadUpgrade::JaegerG43,
            0,
        ),
        (
            "stormtrooper_squad_mp",
            "light_infantry_stormtrooper_package",
            CommanderSquadUpgrade::JaegerG43,
            0,
        ),
        // The one JD-approved deviation: +1 slot over the retail item.
        (
            "sapper_squad_mp",
            "sappers_heavy_squad_mp",
            CommanderSquadUpgrade::HeavyEngineers,
            1,
        ),
    ];
    for (stem, up, cmd, extra_slots) in cases {
        let (mut w, id) = spawn_live(&l, stem);
        let spec = l.db.squad_kits[stem]
            .upgrade(up)
            .unwrap_or_else(|| panic!("{stem} lists {up}"))
            .clone();
        let jaeger = crate::doctrine::DoctrineUnlock::JaegerLightInfantry
            .rows()
            .next()
            .unwrap();
        w.players[0]
            .doctrine_unlocks
            .insert(jaeger.rgd_path.to_string());
        w.players[0]
            .building_techs
            .insert(BuildingTech::BritishAnvilSpec);
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (0.0, 0.0);
        let (rifle0, used0) = (sq.weapon.clone(), sq.weapon_slots_used);
        assert!(
            w.commander_unlocked_squad_upgrades(0, id).contains(&cmd),
            "{stem} {up} offered"
        );
        w.apply_commands(
            0,
            &[SimCommand::UpgradeSquadCommander {
                squad_id: id,
                upgrade: cmd,
            }],
        );
        for _ in 0..(SIM_TICK_HZ as usize * 31) {
            w.step();
        }
        let s = &w.squads[&id];
        let sw = s
            .slot_weapons
            .iter()
            .find(|sw| sw.commander_upgrade == Some(cmd))
            .unwrap_or_else(|| panic!("{stem} {up} armed"));
        assert_eq!(
            sw.weapon.weapon_stem, spec.weapon_stem,
            "{stem} {up} weapon"
        );
        assert_eq!(
            sw.carriers,
            u32::from(spec.weapons_granted),
            "{stem} {up}: soldiers armed"
        );
        assert_eq!(
            s.weapon_slots_used,
            used0 + spec.slots_taken + extra_slots,
            "{stem} {up}: slots"
        );
        assert_eq!(
            serde_json::to_value(&s.weapon).unwrap(),
            serde_json::to_value(&rifle0).unwrap(),
            "{stem} {up}: the squad's own rifles are untouched"
        );
        let live_w = crate::stats::decode_retail_weapon(&l.vfs, &spec.weapon_stem).unwrap();
        assert_eq!(
            serde_json::to_value(&sw.weapon).unwrap(),
            serde_json::to_value(&live_w).unwrap(),
            "{stem} {up}: the live retail weapon file"
        );
    }
}
