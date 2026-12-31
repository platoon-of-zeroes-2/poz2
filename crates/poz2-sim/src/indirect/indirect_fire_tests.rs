//! Milestone 85: the all-indirect retail parity suite. Every mortar, howitzer, rocket rack,
//! gun barrage, emplacement and off-map call-in of the five armies is fired in a headless
//! match and held to its own `attrib` blueprints.
//!
//! * `live_every_*` reads the installed archive field by field, with none of the sim's own
//!   readers, and holds the embedded book to it.
//! * `every_*` fires what the book holds and measures it: shells, cadence, flight, scatter,
//!   blast, price, cooldown.
//!
//! What JD settled against retail stays: the British base 25-pounders keep the timing and
//! the 12 m scatter of BUG-481 (`base_retreat_tests`).
use poz2_map::portable_math::PortableMath;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::construction::emplacements_and_repair_tests::{
    drive_ai, emplacement, grant_improved_fortification,
};
use crate::abilities::execution_audit_tests::{put, range_world};
use crate::base::base_retreat_tests::{british_world, call_he};
use crate::*;
use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
use crate::indirect::retail_barrages::{LIVE_BARRAGE_SMOKE_DAMAGE, RetailBarrage};
use crate::commanders::offmap_screens::OffmapScreen;
use crate::construction::emplacement_abilities::EmplacementAbility;
use crate::abilities::ability_orders::Act;
use crate::indirect::indirect_fire::*;
use crate::squad_kits::{AbilityArchetype, RetailAbilitySpec};
use poz2_rgd::{RgdTable, RgdValue, rgd_key_hash};
use std::collections::BTreeMap;

/// Rewrite `retail_indirect.json` from the installed archive:
/// `cargo test -p poz2-sim regenerate_offline_indirect_book -- --ignored`.
#[test]
#[ignore]
fn regenerate_offline_indirect_book() {
    let book = live().expect("CoH2 install").db.indirect;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_indirect.json");
    std::fs::write(path, offline_book_json(&book)).unwrap();
    eprintln!(
        "wrote {} shells, {} barrages and {} strikes to {path}",
        book.shells.len(),
        book.barrages.len(),
        book.strikes.len()
    );
}

// ---- the book against the archive ---------------------------------------------------------

/// `path` (slashes) under `t`.
fn at<'a>(t: &'a RgdTable, path: &str) -> Option<&'a RgdValue> {
    t.get_path(&path.split('/').collect::<Vec<_>>())
}

fn num(t: &RgdTable, path: &str) -> Option<f32> {
    at(t, path).and_then(RgdValue::as_f32)
}

/// Mean of the `min` / `max` pair at `path`.
fn mean(t: &RgdTable, path: &str) -> f32 {
    let end = |k: &str| num(t, &format!("{path}/{k}")).unwrap_or(0.0);
    (end("min") + end("max")) * 0.5
}

/// Every number stored under a key `key` anywhere in `t`.
fn every(t: &RgdTable, key: &str) -> Vec<f32> {
    let hash = rgd_key_hash(key);
    let mut out = Vec::new();
    for e in &t.entries {
        match e.value.as_table() {
            Some(sub) => out.extend(every(sub, key)),
            None if e.key_hash == hash => out.extend(e.value.as_f32()),
            None => {}
        }
    }
    out
}

struct Drift(Vec<String>);

impl Drift {
    fn num(&mut self, what: impl std::fmt::Display, have: f32, want: f32) {
        if (have - want).abs() > 2e-3 + 2e-3 * want.abs() {
            self.0.push(format!("{what}: {have}, archive {want}"));
        }
    }

    fn none(self) {
        assert!(
            self.0.is_empty(),
            "{} drifts:\n{}",
            self.0.len(),
            self.0.join("\n")
        );
    }
}

/// The embedded book is what the reader makes of the installed game.
#[test]
fn live_embedded_book_is_the_installed_games() {
    let Some(l) = live() else { return };
    assert_eq!(
        *l.db.indirect,
        *offline_book(),
        "regenerate_offline_indirect_book"
    );
}

/// Every shell's timing, scatter, blast and flight, field by field.
#[test]
fn live_every_indirect_shell_is_its_archive_weapon() {
    let Some(l) = live() else { return };
    let book = offline_book();
    assert!(book.shells.len() >= 100, "{}", book.shells.len());
    let mut d = Drift(Vec::new());
    for (stem, s) in &book.shells {
        let file = l.rgd(&l.weapons[stem]);
        let w = at(&file.root, "weapon_bag")
            .and_then(RgdValue::as_table)
            .unwrap();
        let f = |p: &str| num(w, p).unwrap_or(0.0);
        let c = &s.cycle;
        let bounces = w.get_path(&["deflection", "has_deflection_damage"]).and_then(RgdValue::as_bool);
        let bounces = f32::from(bounces == Some(true));
        for (what, have, want) in [
            ("damage", c.damage, mean(w, "damage")),
            ("ready", c.ready_aim, mean(w, "aim/ready_aim_time")),
            ("aim", c.fire_aim, mean(w, "aim/fire_aim_time")),
            ("wind up", c.wind_up, f("fire/wind_up")),
            ("wind down", c.wind_down, f("fire/wind_down")),
            ("cooldown", c.cooldown, mean(w, "cooldown/duration")),
            ("reload", c.reload_duration, mean(w, "reload/duration")),
            ("clip", c.reload_frequency, mean(w, "reload/frequency")),
            ("nearest", s.range_min, f("range/min")),
            ("blast", s.aoe_radius, f("area_effect/area_info/radius")),
            ("angle", s.scatter_angle_deg, f("scatter/angle_scatter")),
            (
                "ratio",
                s.scatter_distance_ratio,
                f("scatter/distance_scatter_ratio"),
            ),
            (
                "farthest",
                s.scatter_distance_max,
                f("scatter/distance_scatter_max"),
            ),
            (
                "offset",
                s.scatter_distance_offset,
                f("scatter/distance_scatter_offset"),
            ),
            (
                "fog angle",
                s.fow_angle_mult,
                f("scatter/fow_angle_multiplier"),
            ),
            (
                "fog depth",
                s.fow_distance_mult,
                f("scatter/fow_distance_multiplier"),
            ),
            (
                "elevation",
                s.elevate_deg_per_sec,
                f("tracking/normal/speed_vertical"),
            ),
            (
                "chip",
                c.deflection_damage_multiplier,
                f("deflection/deflection_damage_multiplier").max(0.0) * bounces,
            ),
        ] {
            d.num(format!("{stem} {what}"), have, want);
        }
        for (what, bands, path) in [
            ("distance", &s.aoe_distance, "distance"),
            ("damage", &s.aoe_damage, "damage"),
            ("friendly", &s.friendly, "damage_friendly"),
            ("penetration", &s.aoe_pen, "aoe_penetration"),
            ("suppression", &s.aoe_suppression, "suppression"),
        ] {
            for (band, have) in [("near", bands.near), ("mid", bands.mid), ("far", bands.far)] {
                let want = f(&format!("area_effect/{path}/{band}"));
                d.num(format!("{stem} {what} {band}"), have, want);
            }
        }
        // Its round: launch speed, fall, and the fuse of a delayed one.
        if s.projectile.is_empty() {
            continue;
        }
        let Some(path) = l.ebps.get(&s.projectile) else {
            continue;
        };
        let round = l.rgd(path);
        let r = |p: &str| num(&round.root, &format!("projectile_ext/{p}")).unwrap_or(0.0);
        d.num(
            format!("{stem} fuse"),
            s.fuse_secs,
            r("delay_detonate_time").max(0.0),
        );
        if let Some(arc) = s.arc {
            for (what, have, want) in [
                ("speed", arc.speed, r("speed")),
                ("fall", arc.gravity, r("acceleration")),
                (
                    "speed a metre",
                    arc.speed_per_m,
                    r("artillery/speed_distance_multiplier"),
                ),
            ] {
                d.num(format!("{stem} {what}"), have, want);
            }
        }
    }
    d.none();
}

/// The dot weapons of burning ground deal what [`crate::indirect::retail_barrages::FIRE_DOT_DAMAGE`] and
/// [`crate::indirect::retail_barrages::PHOSPHORUS_DOT_DAMAGE`] say, and the smoke boxes reach 6.5 m.
#[test]
fn live_fire_and_smoke_are_the_archives() {
    let Some(l) = live() else { return };
    let dot = |stem: &str| {
        let f = l.rgd(&l.weapons[stem]);
        let w = at(&f.root, "weapon_bag")
            .and_then(RgdValue::as_table)
            .unwrap()
            .clone();
        (mean(&w, "damage"), every(&w, "damage"))
    };
    assert_eq!(
        dot("halftrack_mortar_incendiary_dot_mp").0,
        crate::indirect::retail_barrages::FIRE_DOT_DAMAGE
    );
    let (direct, every) = dot("pack_howitzer_75mm_white_phosphorous_dot_mp");
    assert_eq!(direct, 0.0);
    assert!(
        every.contains(&crate::indirect::retail_barrages::PHOSPHORUS_DOT_DAMAGE),
        "{every:?}"
    );
    let half = |stem: &str, path: &str| {
        let f = l.rgd(&l.ebps[stem]);
        let t = at(&f.root, path)
            .and_then(RgdValue::as_table)
            .unwrap()
            .clone();
        t.entries
            .iter()
            .filter_map(|e| e.value.as_f32())
            .fold(0.0, f32::max)
    };
    let radius = crate::commanders::offmap_screens::SMOKE_ROUND_RADIUS_M;
    assert_eq!(
        half("smoke_shot_block", "entity_blueprint_ext/simbox/scale"),
        radius
    );
    assert_eq!(
        half("smoke_mortar_los_block", "line_of_sight_ext/blocking_box"),
        radius
    );
    // `scale` is a half extent: the T-34's hull is 5.9 m long and 3 m wide.
    assert!((3.0..3.9).contains(&half("t_34_76_mp", "entity_blueprint_ext/simbox/scale")));
}

/// Every barrage's range, cooldown, price, facing and shells, from its ability file.
#[test]
fn live_every_barrage_is_its_archive_ability() {
    let Some(l) = live() else { return };
    let book = offline_book();
    assert!(book.barrages.len() >= 95, "{}", book.barrages.len());
    let idx = crate::stats::RgdPathIndex::build(&l.vfs);
    let mut d = Drift(Vec::new());
    for (key, b) in &book.barrages {
        let unit = key.split('/').next().unwrap();
        let kit = l.db.squad_kits.get(unit);
        let race = kit.map_or("british", |k| k.faction.as_str());
        let file = l.rgd(idx.ability(&b.ability, race).unwrap());
        let bag = at(&file.root, "ability_bag")
            .and_then(RgdValue::as_table)
            .unwrap();
        d.num(
            format!("{key} range"),
            b.ability_range,
            num(bag, "range").unwrap_or(0.0),
        );
        d.num(
            format!("{key} recharge"),
            b.recharge_secs.max(0.0),
            num(bag, "recharge_time").unwrap_or(0.0).max(0.0),
        );
        d.num(
            format!("{key} facing"),
            b.facing_deg,
            num(bag, "facing_angle").unwrap_or(0.0),
        );
        let salvos: f32 = ["num_salvo", "num_shots", "number_of_shots"]
            .iter()
            .flat_map(|k| every(bag, k))
            .sum();
        d.num(
            format!("{key} shells"),
            b.groups.iter().map(|g| g.num_salvo).sum(),
            salvos,
        );
        if let Some(a) = kit.and_then(|k| k.ability(&b.ability)) {
            for (what, have, field) in [
                ("munitions", a.cost_mun, "munition"),
                ("manpower", a.cost_mp, "manpower"),
                ("fuel", a.cost_fuel, "fuel"),
            ] {
                let want = num(bag, &format!("cost/{field}")).unwrap_or(0.0);
                d.num(format!("{key} {what}"), have, want);
            }
        }
    }
    d.none();
}

// ---- the sim against the book -------------------------------------------------------------

/// Seconds after the gun is laid that the shells of `b` leave, and the weapon of each, by the
/// archive's words: ready once; then every shot aims and winds up, leaves, winds down and
/// waits out the cooldown, or the reload when it emptied the clip.
fn timeline(b: &RetailBarrage, vet: u8, dist: f32, rack: bool) -> Vec<(f32, String)> {
    let book = offline_book();
    let mut out: Vec<(f32, String)> = Vec::new();
    let mut over = 0.0;
    for g in &b.groups {
        if g.gate.is_some_and(|k| !k.open_at_order(vet)) {
            continue;
        }
        let s = &book.shells[&g.weapon];
        let c = &s.cycle;
        let rise = match s.arc {
            Some(arc) if rack && s.elevate_deg_per_sec > 0.0 => {
                crate::indirect::shell_arcs::arc_solution(&arc, dist).1.to_degrees() / s.elevate_deg_per_sec
            }
            _ => 0.0,
        };
        let start = if g.after_previous {
            over
        } else {
            g.prep_delay_secs
        };
        let mut t = start + c.ready_aim.max(rise);
        // When each shot may leave: its creeping section has begun.
        let opens: Vec<f32> = match &g.creep {
            Some(box_) => {
                let mut begins = start;
                let mut list = Vec::new();
                for (shots, secs) in &box_.sections {
                    list.extend(std::iter::repeat_n(begins, *shots as usize));
                    begins += secs;
                }
                list
            }
            None => vec![start; g.num_salvo as usize],
        };
        for (i, begins) in opens.iter().enumerate() {
            t = t.max(*begins) + c.fire_aim + c.wind_up;
            out.push((t, g.weapon.clone()));
            over = t + c.wind_down;
            let shot = i as f32 + 1.0;
            let burst = s.rounds_per_salvo();
            t = if shot % burst != 0.0 {
                t + 1.0 / c.burst_rate_of_fire - c.fire_aim - c.wind_up
            } else if c.reload_duration > 0.0
                && (shot / burst) % (c.reload_frequency.round() + 1.0) == 0.0
            {
                over + c.reload_duration
            } else {
                over + c.cooldown
            };
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// A round the sim put in the air.
#[derive(Debug, Clone)]
struct Round {
    tick: u32,
    weapon: String,
    to: (f32, f32),
    fuse: f32,
}

/// What one order of a squad did.
#[derive(Debug, Default)]
struct Fired {
    rounds: Vec<Round>,
    /// The tick the gun bore on its target.
    laid: Option<u32>,
    /// How far off the target it pointed at the first shell (degrees).
    off_deg: f32,
    /// Munitions paid, and the cooldown it left.
    paid: f32,
    cooldown: f32,
    /// Radius and damage of every blast, by where it was.
    blasts: Vec<((f32, f32), f32, f32)>,
    /// Radius and seconds of every smoke cloud, by id.
    clouds: BTreeMap<u32, (f32, f32)>,
    /// Radius, seconds and damage a second of every fire, by id.
    fires: BTreeMap<u32, (f32, f32, f32)>,
}

impl Fired {
    /// Note the blasts, smoke and fires of this tick.
    fn note(&mut self, w: &SimWorld) {
        for e in w.last_explosion_classes() {
            self.blasts.push(((e.x, e.z), e.radius, e.damage));
        }
        for c in &w.smoke_clouds {
            self.clouds
                .entry(c.id)
                .or_insert((c.radius, c.remaining_secs));
        }
        for f in &w.fire_zones {
            let secs = f.max_ttl_ticks as f32 * SIM_DT;
            self.fires.entry(f.id).or_insert((f.radius, secs, f.dps));
        }
    }

    /// The blast at `at`.
    fn blast(&self, at: (f32, f32)) -> Option<(f32, f32)> {
        (self.blasts.iter())
            .find(|e| dist_sq(e.0.0, e.0.1, at.0, at.1) < 0.01)
            .map(|e| (e.1, e.2))
    }
}

/// A squad of the retail blueprint `sbps` at the origin, facing +z, with a clear view.
fn caster(w: &mut SimWorld, sbps: &str, vet: u8) -> Option<SquadId> {
    let bp = w.stats.retail_unit_blueprint(sbps).cloned()?;
    let id = w.spawn_blueprint(0, bp)?;
    put(w, id, 0.0, 0.0, 0.0);
    let sq = w.squads.get_mut(&id)?;
    sq.retail_squad = sbps.to_string();
    sq.vet_level = vet;
    sq.hold_fire = true;
    sq.vision_radius = 200.0;
    Some(id)
}

/// Order ability `a` of squad `id` at `target` and watch it to its end.
fn fire(
    w: &mut SimWorld,
    id: SquadId,
    a: &RetailAbilitySpec,
    target: (f32, f32),
    end: Option<(f32, f32)>,
) -> Fired {
    let mut out = Fired::default();
    if !w.activate_squad_ability(0, id, &a.stem, target, None, end) {
        // Locked behind a commander or a tech: the order itself is what is measured.
        assert!(
            w.order_kit_barrage(0, id, a, target, end),
            "{} refused",
            a.stem
        );
    }
    let mut seen: BTreeMap<(u32, u32), ()> = BTreeMap::new();
    let mut quiet = 0;
    for tick in 0..120 * SIM_TICK_HZ {
        let bank = w.players[0].resources.munitions;
        w.step();
        out.paid = out.paid.max(bank - w.players[0].resources.munitions);
        if let Some(s) = w.m23.squads.get(&id) {
            let cd = s.ability_cooldowns.get(&a.stem).copied().unwrap_or(0.0);
            out.cooldown = out.cooldown.max(cd);
        }
        if let Some(sq) = w.squads.get(&id) {
            out.cooldown = out.cooldown.max(sq.barrage_cd_secs);
        }
        if out.laid.is_none() && w.m85.plans.get(&id).is_some_and(|p| p.laid) {
            out.laid = Some(tick);
        }
        let before = out.rounds.len();
        let mut add = |weapon: &str, to: (f32, f32), fuse: f32| {
            if seen.insert((to.0.to_bits(), to.1.to_bits()), ()).is_none() {
                out.rounds.push(Round {
                    tick,
                    weapon: weapon.to_string(),
                    to,
                    fuse,
                });
            }
        };
        for g in w.grenades.iter().filter(|g| g.source_squad == Some(id)) {
            add(
                w.shell_weapon(g.id).unwrap_or(""),
                (g.target_x, g.target_z),
                g.fuse_total,
            );
        }
        for i in w.m23.impacts.iter().filter(|i| i.squad_id == id) {
            let weapon = w.m85.rounds.iter().find(|r| (r.0, r.1) == (i.x, i.z));
            add(weapon.map_or("", |r| &r.2), (i.x, i.z), i.secs);
        }
        if before == 0 && !out.rounds.is_empty() {
            let sq = &w.squads[&id];
            let yaw = (target.0 - sq.x).patan2(target.1 - sq.z);
            let gun = if sq.role.is_vehicle() {
                sq.turret_yaw
            } else {
                sq.facing_yaw
            };
            out.off_deg = wrap_angle(yaw - gun).to_degrees().abs();
        }
        out.note(w);
        let busy = !w.grenades.is_empty()
            || !w.m23.impacts.is_empty()
            || !w.m23.barrages.is_empty()
            || !w.m85.plans.is_empty()
            || w.squads
                .get(&id)
                .is_some_and(|s| s.pending_barrage.is_some());
        quiet = if busy { 0 } else { quiet + 1 };
        if quiet > 16 {
            break;
        }
    }
    out
}

/// Every squad barrage of the book, with its kit entry and army.
fn squad_barrages(db: &ArmyStatsDb) -> Vec<(String, Faction, RetailAbilitySpec, RetailBarrage)> {
    let mut out = Vec::new();
    for (key, b) in &offline_book().barrages {
        let unit = key.split('/').next().unwrap();
        let Some(kit) = db.squad_kits.get(unit).filter(|_| !is_offmap(b)) else {
            continue;
        };
        // The mortar pit's crew has no squad in the sim: its barrages are tested below.
        if unit == "brit_3_inch_mortar_team_mp" {
            continue;
        }
        let army = Faction::from_code(&kit.faction).unwrap();
        out.push((
            unit.to_string(),
            army,
            kit.ability(&b.ability).unwrap().clone(),
            b.clone(),
        ));
    }
    out
}

/// Fire every squad barrage of `db` and list what is not its book's.
fn squad_barrage_faults(db: &ArmyStatsDb) -> (usize, Vec<String>) {
    let mut fired = 0;
    let mut faults = Vec::new();
    for (unit, army, a, b) in squad_barrages(db) {
        let mut w = range_world(db, army, 8500);
        let Some(id) = caster(&mut w, &unit, a.vet_required) else {
            continue;
        };
        fired += 1;
        let who = format!("{unit} {}", a.stem);
        let mut fault = |what: String| faults.push(format!("{who}: {what}"));
        let shells = &offline_book().shells;
        let nearest = b
            .groups
            .iter()
            .map(|g| shells[&g.weapon].range_min)
            .fold(0.0, f32::max);
        let dist = (a.range_max * 0.7).min(100.0).max(nearest + 3.0);
        let target = (dist * 0.6, dist * 0.8);
        let creep = b.groups.iter().find_map(|g| g.creep.as_ref());
        // The box runs across the line of fire.
        let end = creep.map(|_| (target.0 + 8.0, target.1 - 6.0));
        for _ in 0..16 {
            w.step();
        }
        // Racks and the guns of tanks lie level until they are laid.
        let gun = &w.squads[&id];
        let rack = gun.role == SquadRole::RocketArtillery
            || gun.role.is_vehicle() && !gun.weapon.is_mortar;
        let f = fire(&mut w, id, &a, target, end);
        let want = timeline(&b, a.vet_required, dist, rack);
        if f.rounds.len() != want.len() {
            fault(format!("{} shells, retail {}", f.rounds.len(), want.len()));
            continue;
        }
        // Cadence: from the moment the gun was laid, else from the first shell.
        let zero = f
            .laid
            .map_or(f.rounds[0].tick as f32 * SIM_DT - want[0].0, |t| {
                (t as f32 - 1.0) * SIM_DT
            });
        for (r, (at, weapon)) in f.rounds.iter().zip(&want) {
            let left = r.tick as f32 * SIM_DT - zero;
            if (left - at).abs() > SIM_DT + 0.02 || r.weapon != *weapon {
                fault(format!(
                    "{} left at {left:.2} s, retail {weapon} at {at:.2}",
                    r.weapon
                ));
                break;
            }
        }
        if f.off_deg > b.facing_deg.max(1.0) + 1.5 {
            fault(format!(
                "fired {:.0} degrees off, retail {:.0}",
                f.off_deg, b.facing_deg
            ));
        }
        for (i, r) in f.rounds.iter().enumerate() {
            let s = &shells[&r.weapon];
            let d = dist_sq(0.0, 0.0, r.to.0, r.to.1).sqrt();
            if let Some(flight) = s.flight_secs(d)
                && (r.fuse - flight - s.fuse_secs).abs() > SIM_DT + 0.01
            {
                fault(format!(
                    "shell {i} flew {:.2} s over {d:.0} m, retail {flight:.2}",
                    r.fuse
                ));
            }
            // Where it fell: along and across the line of fire.
            let (dx, dz) = (r.to.0 - target.0, r.to.1 - target.1);
            let (along, side) = (dx * 0.6 + dz * 0.8, dx * 0.8 - dz * 0.6);
            let (wide, short, long) = s.scatter(dist + 12.0, false);
            let (back, half) = creep.map_or((0.0, 0.0), |c| (c.width * 0.5, c.length));
            if along < -short - back - 0.1 || along > long + back + 0.1 {
                fault(format!(
                    "shell {i} fell {along:.1} m deep, retail -{short:.1} to {long:.1}"
                ));
            }
            if side < -wide - 0.1 || side > wide + half + 0.1 {
                fault(format!("shell {i} fell {side:.1} m wide, retail {wide:.1}"));
            }
            // It burst as its own weapon's shell.
            let harmless = matches!(
                a.archetype,
                AbilityArchetype::BarrageSmoke | AbilityArchetype::BarrageFlare
            );
            if s.cycle.damage > 0.0 && s.aoe_radius > 0.0 && !harmless {
                match f.blast(r.to) {
                    None => fault(format!("shell {i} never burst")),
                    Some((radius, damage)) => {
                        let far = (radius - s.aoe_radius).abs() + (damage - s.cycle.damage).abs();
                        if far > 0.05 {
                            fault(format!(
                                "blast {radius} m {damage}, retail {} m {}",
                                s.aoe_radius, s.cycle.damage
                            ));
                        }
                    }
                }
            }
        }
        // Smoke of 6.5 m for its weapon's seconds, and the fires of its own dots.
        let last = &shells[&f.rounds.last().unwrap().weapon];
        if a.archetype == AbilityArchetype::BarrageSmoke {
            let secs = if last.smoke_secs > 0.0 {
                last.smoke_secs
            } else {
                20.0
            };
            let good = |c: &&(f32, f32)| c.0 == 6.5 && (c.1 - secs).abs() < 0.2;
            let n = f.clouds.values().filter(good).count();
            if n != f.rounds.len() || n != f.clouds.len() {
                fault(format!(
                    "clouds {:?}, retail 6.5 m {secs} s",
                    f.clouds.values()
                ));
            }
        }
        if let Some(burn) = &last.burn {
            let fires = if burn.scatter > 0.0 {
                burn.dots as usize
            } else {
                1
            };
            let dps = burn.dps * burn.dots as f32;
            let sum: f32 = f.fires.values().map(|z| z.2).sum();
            let good = |z: &&(f32, f32, f32)| {
                (z.0 - burn.radius).abs() < 0.01 && (z.1 - burn.secs).abs() < 0.2
            };
            if f.fires.values().filter(good).count() != f.rounds.len() * fires
                || (sum - dps * f.rounds.len() as f32).abs() > 0.05 * sum
            {
                fault(format!("fires {:?}, retail {burn:?}", f.fires.values()));
            }
        }
        // One shell in three at least falls well off the point (not all on one spot).
        let widest = b
            .groups
            .iter()
            .map(|g| shells[&g.weapon].scatter(dist, true).2);
        let off = |r: &&Round| dist_sq(r.to.0, r.to.1, target.0, target.1) > 0.25;
        if widest.fold(0.0, f32::max) > 3.0
            && f.rounds.iter().filter(off).count() * 3 < f.rounds.len()
        {
            fault("no scatter".to_string());
        }
        let price = w.effective_ability(&w.squads[&id], &a).cost_mun;
        if (f.paid - price).abs() > 0.5 {
            fault(format!("paid {:.1} munitions, retail {price}", f.paid));
        }
        // A veteran crew's own rank may shorten it.
        let rest = w.effective_ability(&w.squads[&id], &a).recharge_secs;
        if (f.cooldown - rest).abs() > 0.3 && rest > 0.0 {
            fault(format!("cooldown {:.1} s, retail {rest}", f.cooldown));
        }
    }
    (fired, faults)
}

/// BUG-501, BUG-502, BUG-503, BUG-504, BUG-505, BUG-506, BUG-507: every squad barrage fires
/// its retail shells at their retail times, once the gun bears, on their own arcs, inside
/// their own scatter, for the retail price and cooldown.
#[test]
fn every_squad_barrage_fires_as_retail_has_it() {
    let (fired, faults) = squad_barrage_faults(&ArmyStatsDb::defaults());
    assert!(fired >= 20, "{fired} fired");
    assert!(
        faults.is_empty(),
        "{} faults of {fired}:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// The same from the installed game's own squads: all of them.
#[test]
fn live_every_squad_barrage_fires_as_retail_has_it() {
    let Some(l) = live() else { return };
    let (fired, faults) = squad_barrage_faults(&l.db);
    assert!(fired >= 73, "{fired} fired");
    assert!(
        faults.is_empty(),
        "{} faults of {fired}:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

// ---- off-map calls ------------------------------------------------------------------------

/// Hold what the off-map barrage `b`, just called on `target`, put in the air to its salvos:
/// the count, the seconds in which each shell comes down (that lead is the warning the
/// target gets), its disc and its weapon.
fn offmap_faults(w: &SimWorld, b: &RetailBarrage, vet: u8, target: (f32, f32)) -> Vec<String> {
    let mut faults = Vec::new();
    let mut shells = w.grenades.iter().filter(|g| g.source_squad.is_none());
    let mut screens = w.m50.pending_screens.iter();
    let mut leaflets = (w.m72.acts.iter()).filter(|a| matches!(a.act, Act::Propaganda { .. }));
    let burns = w
        .grenades
        .iter()
        .any(|g| g.payload == GrenadePayload::IncendiaryShell);
    for (gi, g) in b.groups.iter().enumerate() {
        // Guns that wait for an enemy (`overwatch_zones_tests`).
        let waits = crate::overwatch_zones::retail_overwatch(&b.ability, gi).is_some();
        if waits || g.gate.is_some_and(|k| !k.open_at_order(vet)) {
            continue;
        }
        let s = g.shell.as_ref().unwrap();
        let lead = g.prep_delay_secs + s.cycle.ready_aim + s.cycle.wind_up + s.fuse_secs;
        let lead = lead + w.m49_offmap_group_flight_secs(g);
        let (lo, hi) = g.shell_interval_range.unwrap_or_default();
        let (every, times) = g.repeat.map_or((0.0, 1), |(e, dur)| (e, (dur / e) as u32));
        let turns = (0..times).flat_map(|n| (0..g.num_salvo as u32).map(move |k| (n, k)));
        for (n, k) in turns {
            let next = if g.weapon.contains("propaganda") {
                leaflets.next().map(|a| (a.secs, (a.x, a.z)))
            } else if burns || g.damage() >= LIVE_BARRAGE_SMOKE_DAMAGE {
                shells.next().map(|r| {
                    if w.shell_weapon(r.id) != Some(&g.weapon) {
                        faults.push(format!("{:?} for {}", w.shell_weapon(r.id), g.weapon));
                    }
                    (r.fuse_total, (r.target_x, r.target_z))
                })
            } else if OffmapScreen::of(g).is_some() {
                screens.next().map(|r| (r.secs, (r.x, r.z)))
            } else {
                break; // a marker flare: it hurts no one
            };
            let Some((secs, at)) = next else {
                faults.push(format!(
                    "{} shell {k} of {} is missing",
                    g.weapon, g.num_salvo
                ));
                break;
            };
            let opens = lead + n as f32 * every;
            let (from, to) = (opens + k as f32 * lo, opens + k as f32 * hi);
            if secs < from - SIM_DT - 0.01 || secs > to + 0.01 {
                let what = &g.weapon;
                faults.push(format!(
                    "{what} {k} lands at {secs:.2} s, retail {from:.2}-{to:.2}"
                ));
            }
            let off = dist_sq(at.0, at.1, target.0, target.1).sqrt();
            if off > g.radius + 0.01 {
                faults.push(format!(
                    "{} fell {off:.1} m off, retail {}",
                    g.weapon, g.radius
                ));
            }
        }
    }
    let extra = shells.count() + screens.count() + leaflets.count();
    if extra > 0 {
        faults.push(format!("{extra} shells too many"));
    }
    faults
}

/// Every shell in the air bursts as its own weapon's.
fn burst_faults(w: &mut SimWorld) -> Vec<String> {
    let book = w.stats.indirect.clone();
    let shells: Vec<_> = (w.grenades.iter())
        .filter(|g| g.payload != GrenadePayload::IncendiaryShell)
        .map(|g| {
            (
                (g.target_x, g.target_z),
                w.shell_weapon(g.id).unwrap_or("").to_string(),
            )
        })
        .collect();
    let mut seen = Fired::default();
    for _ in 0..110 * SIM_TICK_HZ {
        if w.grenades.is_empty() {
            break;
        }
        w.step();
        seen.note(w);
    }
    let mut faults = Vec::new();
    for (at, weapon) in shells {
        let Some(s) = book.shells.get(&weapon) else {
            continue;
        };
        let want = (s.aoe_radius, s.cycle.damage);
        match seen.blast(at) {
            Some((r, d)) if (r - want.0).abs() + (d - want.1).abs() < 0.05 => {}
            other => faults.push(format!("{weapon} burst {other:?}, retail {want:?}")),
        }
    }
    faults
}

/// Every off-map barrage a squad calls, at every veterancy that changes it.
fn squad_call_faults(db: &ArmyStatsDb) -> (usize, Vec<String>) {
    let (mut called, mut faults) = (0, Vec::new());
    for (key, b) in offline_book().barrages.iter().filter(|(_, b)| is_offmap(b)) {
        let unit = key.split('/').next().unwrap();
        // One leaflet as the Terror Officer orders a squad home: `ability_effects_tests`.
        if b.ability == "terror_officer_force_retreat" {
            continue;
        }
        let Some(kit) = db.squad_kits.get(unit) else {
            continue;
        };
        let a = kit.ability(&b.ability).unwrap().clone();
        let army = Faction::from_code(&kit.faction).unwrap();
        let gated = b.groups.iter().any(|g| g.gate.is_some());
        for vet in if gated {
            vec![0, 2]
        } else {
            vec![a.vet_required]
        } {
            let mut w = range_world(db, army, 8600);
            let Some(id) = caster(&mut w, unit, vet) else {
                continue;
            };
            called += 1;
            let target = (12.0, 16.0);
            let bank = w.players[0].resources.munitions;
            if !w.activate_squad_ability(0, id, &a.stem, target, None, None) {
                assert!(
                    w.order_kit_barrage(0, id, &a, target, None),
                    "{key} refused"
                );
            }
            // The squad calls on its next turn.
            for _ in 0..16 {
                let quiet = w.grenades.is_empty() && w.m50.pending_screens.is_empty();
                if !quiet || !w.m72.acts.is_empty() {
                    break;
                }
                w.step();
            }
            let mut found = offmap_faults(&w, &db.retail_kit_barrages[&b.ability], vet, target);
            let paid = bank - w.players[0].resources.munitions;
            let want = w.effective_ability(&w.squads[&id], &a);
            if (paid - want.cost_mun).abs() > 0.1 {
                found.push(format!("paid {paid}, retail {}", want.cost_mun));
            }
            let cd = w
                .m23
                .squads
                .get(&id)
                .and_then(|s| s.ability_cooldowns.get(&a.stem));
            let cd = cd
                .copied()
                .unwrap_or(0.0)
                .max(w.squads[&id].barrage_cd_secs);
            if (cd - want.recharge_secs).abs() > 0.3 {
                found.push(format!("cooldown {cd}, retail {}", want.recharge_secs));
            }
            found.extend(burst_faults(&mut w));
            faults.extend(found.into_iter().map(|f| format!("{key} vet {vet}: {f}")));
        }
    }
    (called, faults)
}

/// Every commander strike that drops shells. Those that fly are held to their files by
/// `air_strikes_and_vaulting_tests`, `usf_base_and_paradrop_tests` and `commander_cards_tests`.
fn strike_faults(db: &ArmyStatsDb) -> (BTreeMap<String, usize>, Vec<String>) {
    let (mut called, mut faults) = (BTreeMap::<String, usize>::new(), Vec::new());
    for row in RETAIL_DOCTRINE_ABILITIES {
        let Some(b) = db.retail_barrages.get(row.rgd_path) else {
            continue;
        };
        let race = row.rgd_path.split('/').nth(2).unwrap();
        let army = Faction::from_code(race).unwrap();
        let mut w = range_world(db, army, 8700);
        let target = (20.0, 30.0);
        w.execute_doctrine(0, row, target.0, target.1);
        let flies = row.abilities.iter().any(|a| {
            crate::commanders::directional_air_strikes::directional_air_strike(a).is_some()
                || crate::commanders::loiter_strikes::loiter_strike(a).is_some()
        }) || crate::commanders::commander_cards::air_plan(row.key()).is_some();
        if flies {
            continue;
        }
        *called.entry(race.to_string()).or_default() += 1;
        let mut found = offmap_faults(&w, b, 0, target);
        found.extend(burst_faults(&mut w));
        faults.extend(found.into_iter().map(|f| format!("{}: {f}", row.key())));
    }
    (called, faults)
}

fn assert_offmap(db: &ArmyStatsDb) {
    let (called, mut faults) = squad_call_faults(db);
    assert!(called >= 12, "{called} squad calls");
    let (strikes, more) = strike_faults(db);
    faults.extend(more);
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        faults.join("\n")
    );
    eprintln!("{called} squad calls, strikes {strikes:?}");
    assert_eq!(strikes.len(), 5, "{strikes:?}");
    assert!(strikes.values().sum::<usize>() >= 25, "{strikes:?}");
}

/// BUG-503, BUG-508, BUG-509, BUG-510, BUG-513, BUG-518, BUG-519: every off-map call-in of
/// the five armies drops its retail shells in their windows, inside their disc.
#[test]
fn every_offmap_call_falls_as_retail_has_it() {
    assert_offmap(&ArmyStatsDb::defaults());
}

#[test]
fn live_every_offmap_call_falls_as_retail_has_it() {
    let Some(l) = live() else { return };
    assert_offmap(&l.db);
}

/// BUG-508: every off-map shell leaves `source_offset` at its projectile's own launch speed,
/// or just fast enough to reach the target.
#[test]
fn every_offmap_shell_falls_on_its_own_arc() {
    let db = ArmyStatsDb::defaults();
    let mut held = 0;
    for g in (db
        .retail_barrages
        .values()
        .chain(db.retail_kit_barrages.values()))
    .flat_map(|b| &b.groups)
    {
        let (Some(t), Some(arc)) = (g.drop_secs(), g.shell.as_ref().and_then(|s| s.arc)) else {
            continue;
        };
        let (d, h) = g.source_offset.unwrap();
        // Where it is after `t`: h + up t - g t^2 / 2 = 0, along t = d.
        let speed = (d / t).phypot(arc.gravity * t * 0.5 - h / t);
        let own = arc.speed + arc.speed_per_m * d;
        // A slower shell falls short: d^2 < 4 a (a - h) with a = g d^2 / 2 v^2.
        let reaches = |v: f32| {
            let a = arc.gravity * d * d / (2.0 * v * v);
            d * d >= 4.0 * a * (a - h)
        };
        let least = (speed - own).abs() < 0.2
            || (speed > own && !reaches(speed - 2.0 * arc.speed_increment.max(0.05)));
        assert!(
            least,
            "{}: {speed:.1} m/s in {t:.2} s, retail {own:.1}",
            g.weapon
        );
        held += 1;
    }
    assert!(held >= 40, "{held}");
}

/// What every commander strike and off-map call costs, recharges and fires, straight from
/// the ability files: salvos, radius, gaps and weapons.
#[test]
fn live_every_offmap_call_is_its_archive_ability() {
    let Some(l) = live() else { return };
    let idx = crate::stats::RgdPathIndex::build(&l.vfs);
    let book = offline_book();
    assert_eq!(book.strikes.len(), l.db.retail_barrages.len());
    let mut d = Drift(Vec::new());
    let calls = book
        .barrages
        .iter()
        .filter(|(_, b)| is_offmap(b))
        .map(|(k, b)| (k, b, None));
    let strikes = book
        .strikes
        .iter()
        .map(|(k, b)| (k, b, l.db.doctrine_ability(k)));
    for (key, b, spec) in calls.chain(strikes) {
        let race = match spec {
            Some(_) => key.split('/').nth(2).unwrap(),
            None => l.db.squad_kits[key.split('/').next().unwrap()]
                .faction
                .as_str(),
        };
        let file = l.rgd(idx.ability(&b.ability, race).unwrap());
        let bag = at(&file.root, "ability_bag")
            .and_then(RgdValue::as_table)
            .unwrap();
        for (what, field, of) in [
            (
                "salvos",
                "num_salvo",
                (|g| g.num_salvo) as fn(&crate::indirect::retail_barrages::RetailSalvoGroup) -> f32,
            ),
            ("radius", "radius", |g| g.radius),
            ("least gap", "time_range_between_shells_min", |g| {
                g.shell_interval_range.map_or(0.0, |r| r.0)
            }),
            ("greatest gap", "time_range_between_shells_max", |g| {
                g.shell_interval_range.map_or(0.0, |r| r.1)
            }),
        ] {
            let mut raw = artillery_fields(bag, field);
            let mut have: Vec<f32> = b.groups.iter().map(of).collect();
            raw.sort_by(f32::total_cmp);
            have.sort_by(f32::total_cmp);
            if raw.len() != have.len() {
                d.0.push(format!("{key} {what}: {have:?}, archive {raw:?}"));
                continue;
            }
            for (have, raw) in have.iter().zip(&raw) {
                d.num(format!("{key} {what}"), *have, *raw);
            }
        }
        if let Some(spec) = spec {
            let price = |f: &str| num(bag, &format!("cost/{f}")).unwrap_or(0.0);
            d.num(format!("{key} munitions"), spec.cost_mun, price("munition"));
            d.num(format!("{key} manpower"), spec.cost_mp, price("manpower"));
            let rest = num(bag, "recharge_time").unwrap_or(0.0).max(0.0);
            d.num(format!("{key} recharge"), spec.recharge_secs, rest);
        }
    }
    d.none();
}

/// `field` of every `off_map_artillery` action anywhere under `t`.
fn artillery_fields(t: &RgdTable, field: &str) -> Vec<f32> {
    let mut out = Vec::new();
    if t.get("$REF")
        .and_then(RgdValue::as_str)
        .is_some_and(|r| r.contains("off_map_artillery"))
    {
        out.push(num(t, field).unwrap_or(0.0));
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            out.extend(artillery_fields(sub, field));
        }
    }
    out
}

// ---- emplacements -------------------------------------------------------------------------

/// BUG-516: every barrage of the mortar pit, with one and two mortars, and of the Bofors:
/// each round leaves at its tube's cadence with a shot to see and hear, flies its arc and
/// bursts as its weapon's; range, price and cooldown are the ability's.
#[test]
fn every_emplacement_barrage_fires_as_retail_has_it() {
    use EmplacementAbility as E;
    let book = offline_book();
    let (pit, bofors) = (FieldDefenseKind::MortarPit, FieldDefenseKind::Bofors);
    for (kind, tubes, ability, shells) in [
        (pit, 1, E::MortarBarrage, 3),
        (pit, 2, E::MortarBarrage, 6),
        (pit, 1, E::MortarHeavyBarrage, 4),
        (pit, 2, E::MortarHeavyBarrage, 8),
        (pit, 1, E::MortarSmokeBarrage, 5),
        (pit, 1, E::MortarPhosphorusBarrage, 4),
        (pit, 2, E::MortarPhosphorusBarrage, 8),
        (bofors, 1, E::BoforsSuppressionBarrage, 25),
    ] {
        let who = format!("{ability:?} x{tubes}");
        let mut w = range_world(&ArmyStatsDb::defaults(), Faction::British, 8800);
        w.players[0]
            .building_techs
            .insert(BuildingTech::BritishAnvilSpec);
        grant_improved_fortification(&mut w);
        let gun = emplacement(&mut w, kind, 0.0, 0.0);
        if tubes == 2 {
            let manned = crate::indirect::mortar_pit::SecondTube {
                build_left: 0.0,
                fire_cd: 0.0,
            };
            w.m74.second_tubes.insert(gun, manned);
        }
        w.m66.hold_fire.insert(gun);
        let (unit, stem) = ability.retail_barrage(tubes).unwrap();
        let b = book.barrage(unit, stem).unwrap();
        let (cost, range, recharge) = ability.terms();
        assert_eq!(
            (range, recharge),
            (b.ability_range, b.recharge_secs),
            "{who}"
        );
        let nearest = w.m85_emplacement_min_range(gun, ability);
        let order = |w: &mut SimWorld, z: f32| {
            let order = SimCommand::EmplacementAbility {
                defense_id: gun,
                ability,
                x: 0.0,
                z,
            };
            w.apply_commands(0, &[order]);
            w.m66.rounds.len()
        };
        assert_eq!(
            order(&mut w, nearest - 1.0),
            0,
            "{who}: nearer than {nearest} m"
        );
        assert_eq!(
            order(&mut w, range + 1.0),
            0,
            "{who}: farther than {range} m"
        );
        let bank = w.players[0].resources.munitions;
        let dist = nearest + 15.0;
        assert_eq!(order(&mut w, dist), shells, "{who}");
        assert_eq!(bank - w.players[0].resources.munitions, cost, "{who}");
        let want = timeline(b, 0, dist, false);
        assert_eq!(want.len(), shells, "{who}");
        let rounds = w.m66.rounds.clone();
        let mut left: Vec<f32> = rounds
            .iter()
            .map(|r| r.delay_secs - r.flight_secs)
            .collect();
        left.sort_by(f32::total_cmp);
        for (have, (want, _)) in left.iter().zip(&want) {
            assert!(
                (have - want).abs() < 0.01,
                "{who}: left at {have:.2} s, retail {want:.2}"
            );
        }
        for r in &rounds {
            let s = &book.shells[r.kind.weapon().unwrap()];
            let flown = s.flight_secs(r.x.phypot(r.z)).unwrap();
            assert!(
                (r.flight_secs - flown).abs() < 0.01,
                "{who}: flew {:.2} s",
                r.flight_secs
            );
            let (wide, short, long) = s.scatter(dist + 10.0, false);
            let (box_, half) = if ability == E::MortarSmokeBarrage {
                (10.0, 4.0)
            } else {
                (0.0, 0.0)
            };
            let deep = r.z - dist;
            assert!(
                r.x.abs() <= wide + half + 0.01,
                "{who}: {:.1} m to the side",
                r.x
            );
            assert!(
                deep >= -short - box_ - 0.01 && deep <= long + box_ + 0.01,
                "{who}: {deep:.1}"
            );
        }
        let (mut seen, mut shots) = (Fired::default(), 0);
        for _ in 0..60 * SIM_TICK_HZ {
            w.step();
            seen.note(&w);
            shots += w.last_shots.iter().filter(|s| s.from == (0.0, 0.0)).count();
        }
        assert!(w.m66.rounds.is_empty(), "{who}");
        assert_eq!(shots, shells, "{who}: a shot to hear for every round");
        if matches!(ability, E::MortarSmokeBarrage | E::MortarPhosphorusBarrage) {
            assert!(seen.blasts.is_empty(), "{who}: no blast");
            assert_eq!(seen.clouds.len(), shells);
            assert!(
                seen.clouds
                    .values()
                    .all(|c| c.0 == 6.5 && (c.1 - 20.0).abs() < 0.2)
            );
            continue;
        }
        for r in &rounds {
            let s = &book.shells[r.kind.weapon().unwrap()];
            assert_eq!(
                seen.blast((r.x, r.z)),
                Some((s.aoe_radius, s.cycle.damage)),
                "{who}"
            );
        }
    }
}

/// #54: price, reach, recharge, shells and blast of the pit's white phosphorus, its cell and what
/// it asks for, straight from the ability files; and the fire its shells light is the one the
/// simulation gives all white phosphorus.
#[test]
fn live_the_pits_phosphorus_is_the_archives() {
    use crate::commanders::offmap_screens::{OFFMAP_WP_BURN_RADIUS_M, OFFMAP_WP_BURN_SECS};
    let Some(l) = live() else { return };
    let idx = crate::stats::RgdPathIndex::build(&l.vfs);
    let book = offline_book();
    let ability = EmplacementAbility::MortarPhosphorusBarrage;
    let spec = ability.retail_spec().expect("in the kit table");
    let (cost, range, recharge) = ability.terms();
    let mut d = Drift(Vec::new());
    for tubes in [1, 2] {
        let (unit, stem) = ability.retail_barrage(tubes).unwrap();
        let file = l.rgd(idx.ability(stem, "british").unwrap());
        let bag = at(&file.root, "ability_bag")
            .and_then(RgdValue::as_table)
            .unwrap();
        for (what, have, path) in [
            ("munitions", cost, "cost/munition"),
            ("reach", range, "range"),
            ("recharge", recharge, "recharge_time"),
        ] {
            let want = num(bag, path).unwrap_or_else(|| panic!("{stem} has no {path}"));
            d.num(format!("{stem} {what}"), have, want);
        }
        let salvos = every(bag, "num_salvo");
        let have: Vec<f32> = (book.barrage(unit, stem).unwrap().groups.iter())
            .map(|g| g.num_salvo)
            .collect();
        assert_eq!(have, salvos, "{stem}");
        assert_eq!(salvos.len(), tubes as usize, "{stem}: a salvo for each mortar");
        let live = (l.db.squad_kits[unit].abilities.iter())
            .find(|a| a.stem == stem)
            .unwrap();
        assert!(
            live.gates.iter().any(|g| g == "player:improved_fortifcation"),
            "{stem} waits on the commander's passive"
        );
        assert_eq!(
            (&live.display_name, &live.icon_name, live.ui_pos_raw),
            (&spec.display_name, &spec.icon_name, spec.ui_pos_raw),
            "{stem}: name, icon and cell"
        );
    }
    let shells: Vec<_> = (book.barrage(PIT_CREW, ability.retail_barrage(2).unwrap().1))
        .unwrap()
        .groups
        .iter()
        .map(|g| &book.shells[&g.weapon])
        .collect();
    assert_eq!(shells.len(), 2);
    for s in shells {
        let burn = s.burn.expect("it burns");
        assert!(burn.phosphorus && s.cycle.damage == 0.0 && s.suppression == 0.0);
        d.num("burn radius", OFFMAP_WP_BURN_RADIUS_M, burn.radius);
        d.num("burn seconds", OFFMAP_WP_BURN_SECS, burn.secs);
        d.num("aim circle", spec.aoe_radius, s.aoe_radius);
    }
    d.none();
}

/// BUG-516: a gun destroyed or braced in mid-barrage fires no more; what is in the air
/// still comes down.
#[test]
fn a_silenced_emplacement_keeps_its_shells() {
    for brace in [false, true] {
        let mut w = range_world(&ArmyStatsDb::defaults(), Faction::British, 8810);
        let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, 0.0, 0.0);
        w.m66.hold_fire.insert(pit);
        let ability = EmplacementAbility::MortarBarrage;
        let order = SimCommand::EmplacementAbility {
            defense_id: pit,
            ability,
            x: 0.0,
            z: 60.0,
        };
        w.apply_commands(0, &[order]);
        while w.last_shots.is_empty() {
            w.step();
        }
        if brace {
            w.apply_commands(0, &[SimCommand::BraceEmplacement { defense_id: pit }]);
        } else {
            let d = w.field_defenses.iter_mut().find(|d| d.id == pit).unwrap();
            (d.hp, d.destroyed) = (0.0, true);
        }
        w.step();
        assert_eq!(
            w.m66.rounds.len(),
            1,
            "braced {brace}: only the shell in the air"
        );
        let mut seen = Fired::default();
        for _ in 0..5 * SIM_TICK_HZ {
            w.step();
            seen.note(&w);
        }
        assert_eq!(seen.blasts.len(), 1, "braced {brace}");
    }
}

// ---- ordinary fire and what a shell does --------------------------------------------------

/// BUG-512: the shells mortars and field howitzers fire on their own burst as their own
/// weapon's, not as a hand grenade.
#[test]
fn live_every_auto_fired_shell_bursts_as_its_weapon() {
    let Some(l) = live() else { return };
    let db = l.db;
    let book = offline_book();
    let mut names: Vec<&String> = db.squad_kits.keys().collect();
    names.sort();
    let (mut fired, mut faults) = (BTreeMap::<String, usize>::new(), Vec::new());
    for unit in names {
        let mortar = |bp: &UnitBlueprintStats| bp.weapon.is_mortar;
        if !db.retail_unit_blueprint(unit).is_some_and(mortar) {
            continue;
        }
        let kit = &db.squad_kits[unit];
        let army = Faction::from_code(&kit.faction).unwrap();
        let mut w = range_world(&db, army, 8820);
        let Some(id) = caster(&mut w, unit, 0) else {
            continue;
        };
        w.squads.get_mut(&id).unwrap().hold_fire = false;
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        let mut seen = Fired::default();
        let mut shells: BTreeMap<u32, (String, (f32, f32))> = BTreeMap::new();
        for _ in 0..30 * SIM_TICK_HZ {
            put(&mut w, foe, 0.0, 50.0, 0.0);
            let t = w.squads.get_mut(&foe).unwrap();
            t.hold_fire = true;
            t.model_hps.fill(1.0e6);
            w.step();
            seen.note(&w);
            for g in w.grenades.iter().filter(|g| g.source_squad == Some(id)) {
                let weapon = w.shell_weapon(g.id).unwrap_or("").to_string();
                shells.insert(g.id, (weapon, (g.target_x, g.target_z)));
            }
        }
        let landed = shells
            .values()
            .filter_map(|(weapon, at)| Some((weapon, seen.blast(*at)?)));
        for (weapon, blast) in landed {
            *fired.entry(unit.clone()).or_default() += 1;
            let want = book
                .shells
                .get(weapon)
                .map(|s| (s.aoe_radius, s.cycle.damage));
            if want != Some(blast) {
                faults.push(format!(
                    "{unit} {weapon:?} burst {blast:?}, retail {want:?}"
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    assert!(fired.len() >= 6, "{fired:?}");
}

/// BUG-503: beside the same shell a friend loses the weapon's `damage_friendly` where an
/// enemy loses its `damage`; a howitzer shell wears a wreck down, a smoke round does not.
#[test]
fn a_shell_spares_friends_and_wears_wrecks_by_its_weapon() {
    let book = offline_book();
    let mut held = 0;
    for (stem, s) in book.shells.iter().filter(|(_, s)| s.cycle.damage >= 40.0) {
        if s.aoe_radius < 1.0 || s.aoe_damage.near <= 0.0 {
            continue;
        }
        let mut w = range_world(&ArmyStatsDb::defaults(), Faction::Soviet, 8830);
        let mut lost = [0.0f32; 2];
        for pid in 0..2u8 {
            let id = w
                .spawn_squad(pid as PlayerId, SquadRole::LineInfantry)
                .unwrap();
            put(&mut w, id, 0.0, 0.0, 0.0);
            let sq = w.squads.get_mut(&id).unwrap();
            sq.model_hps.fill(1.0e5);
            sq.slot_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
            let (men, hp) = (sq.models as f32, sq.model_hps.iter().sum::<f32>());
            let source = DamageSource::labeled(0, "shell", SquadRole::Mortar, true);
            assert!(w.m85_burst(stem, (0.0, 0.0), &source));
            let left: f32 = w.squads[&id].model_hps.iter().sum();
            lost[usize::from(pid)] = (hp - left) / men;
            w.squads.remove(&id);
        }
        if lost[1] <= 0.0 {
            continue;
        }
        let share = lost[0] / lost[1];
        let want = s.friendly.near / s.aoe_damage.near;
        assert!(
            (share - want).abs() < 0.02 + 0.1 * want,
            "{stem}: {share:.3}, retail {want}"
        );
        held += 1;
    }
    assert!(held >= 60, "{held}");

    let mut w = range_world(&ArmyStatsDb::defaults(), Faction::British, 8831);
    let (id, x, z) = (9900, 10.0, 0.0);
    w.wrecks.push(TankWreck {
        id,
        faction: Faction::Soviet,
        role: SquadRole::LightTank,
        display_name: "T-34".to_string(),
        x,
        z,
        yaw: 0.0,
        retail_squad: "t_34_76_squad_mp".to_string(),
    });
    let whole = w.wreck_hp(id).unwrap().0;
    let source = DamageSource::labeled(0, "shell", SquadRole::Mortar, true);
    w.m85_burst("brit_3_inch_mortar_1_barrage_smoke_mp", (x, z), &source);
    assert_eq!(
        w.wreck_hp(id).unwrap().0,
        whole,
        "smoke leaves the hull alone"
    );
    let howitzer = book
        .shells
        .keys()
        .find(|k| k.contains("105mm") && k.contains("barrage"));
    w.m85_burst(howitzer.unwrap(), (x, z), &source);
    assert!(
        w.wreck_hp(id).is_none_or(|hp| hp.0 < whole),
        "{howitzer:?} wears it"
    );
}

/// BUG-517: the red smoke of the British 25-pounders marks ground the computer's squads
/// walk out of, at every level.
#[test]
fn ai_squads_walk_out_of_red_smoke() {
    for level in [5u8, 10, 18] {
        let mut w = british_world(true);
        let id = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, id, 2.0, 1.0, 0.0);
        w.squads.get_mut(&id).unwrap().model_hps.fill(1.0e6);
        w.players[1].resources = Resources {
            manpower: 0.0,
            munitions: 0.0,
            fuel: 0.0,
        };
        call_he(&mut w, 0.0, 0.0);
        let zones = w.seen_artillery_zones(w.players[1].team);
        let zone = *zones
            .iter()
            .find(|z| z.covers(0.0, 0.0, 0.0))
            .expect("the smoke is seen");
        let ai = crate::ai::TacticalAiController::new_with_level(1, level);
        let mut ais = [None, Some(ai.with_strategy_seed(w.seed))];
        for _ in 0..8 * SIM_TICK_HZ {
            drive_ai(&mut w, &mut ais);
            w.step();
        }
        let sq = &w.squads[&id];
        let d = sq.x.phypot(sq.z);
        assert!(
            d > zone.radius,
            "level {level}: {d:.1} m of {:.1}",
            zone.radius
        );
    }
}
