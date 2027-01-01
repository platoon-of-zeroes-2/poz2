//! Milestone 72: every active ability of every playable squad, run in a live [`SimWorld`]
//! beside a twin world where nobody presses the button. Whatever differs is its effect.
use crate::abilities::execution_audit_tests::{army_of, foe_of, grant, range_world, spawn, traits};
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailAbilitySpec};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeMap, BTreeSet};

/// The scene around the squad that uses an ability.
pub(crate) struct Scene {
    pub w: SimWorld,
    pub caster: SquadId,
    pub friend: SquadId,
    pub friend_tank: SquadId,
    pub foe: SquadId,
    pub foe_tank: SquadId,
    /// Where an enemy fell, where a captured point stands and where a wreck lies.
    pub body: (f32, f32),
    pub point: (f32, f32),
    pub wreck: (f32, f32),
}

fn stems(army: Faction) -> (&'static str, &'static str) {
    match army {
        Faction::Soviet => ("conscript_squad_mp", "t_34_76_squad_mp"),
        Faction::UsForces => ("riflemen_squad_mp", "m4a3_sherman_squad_mp"),
        Faction::British => ("tommy_squad_mp", "cromwell_mk4_75mm_squad_mp"),
        Faction::Wehrmacht => ("grenadier_squad_mp", "panzer_iv_squad_mp"),
        Faction::Okw => (
            "volksgrenadier_squad_mp",
            "panzer_iv_ausf_j_battle_group_mp",
        ),
    }
}

/// A squad `stem` facing an enemy squad and tank `d` metres away, a hurt friendly squad and
/// tank beside it, a captured point, a wreck and a dead enemy within reach. Nobody fires.
pub(crate) fn scene(l: &Live, stem: &str, d: f32, seed: u64) -> Option<Scene> {
    let army = army_of(&l.db, stem);
    let mut w = range_world(&l.db, army, seed);
    w.buildings.retain(|b| b.kind == BuildingKind::Hq);
    let (cx, cz) = (20.0, -20.0);
    let caster = spawn(&mut w, l, 0, stem, cx, cz, 0.0)?;
    let (inf, tank) = stems(army);
    let (foe_inf, foe_tank) = stems(foe_of(army));
    let friend = spawn(&mut w, l, 0, inf, cx - 7.0, cz, 0.0)?;
    let friend_tank = spawn(&mut w, l, 0, tank, cx + 8.0, cz, 0.0)?;
    let foe = spawn(&mut w, l, 1, foe_inf, cx, cz + d, std::f32::consts::PI)?;
    let foe_tank = spawn(
        &mut w,
        l,
        1,
        foe_tank,
        cx + 6.0,
        cz + d,
        std::f32::consts::PI,
    )?;
    for id in [friend, friend_tank, foe, foe_tank, caster] {
        let s = w.squads.get_mut(&id).unwrap();
        s.hold_fire = true;
        s.vision_radius = s.vision_radius.max(d + 10.0);
        if id == friend || id == friend_tank || id == caster {
            s.model_hps.iter_mut().for_each(|h| *h *= 0.5);
            s.current_model_hp = *s.model_hps.last().unwrap();
        }
    }
    let team = w.players[0].team;
    let point = (cx - 1.0, cz + 2.0);
    w.points = vec![CapturePoint {
        id: 1,
        kind: PointKind::Strategic,
        x: point.0,
        z: point.1,
        sector_id: 0,
        owner_team: Some(team),
        capture_progress: 1.0,
        capturing_team: None,
        contested: false,
    }];
    let body = (cx + 1.0, cz + 3.0);
    w.m72.casualties.push(crate::abilities::ability_orders::Casualty {
        team: 1 - team,
        x: body.0,
        z: body.1,
        secs: 60.0,
    });
    let wreck = (cx + 3.0, cz - 4.0);
    Some(Scene {
        w,
        caster,
        friend,
        friend_tank,
        foe,
        foe_tank,
        body,
        point,
        wreck,
    })
}

/// What an observer can read off the world, as `field -> value`.
pub(crate) fn observe(s: &Scene) -> BTreeMap<String, String> {
    let w = &s.w;
    let mut out = BTreeMap::new();
    for (who, id) in [
        ("self", s.caster),
        ("friend", s.friend),
        ("friend tank", s.friend_tank),
        ("foe", s.foe),
        ("foe tank", s.foe_tank),
    ] {
        let Some(sq) = w.squads.get(&id) else {
            out.insert(format!("{who}.alive"), "no".into());
            continue;
        };
        for (k, v) in traits(w, id) {
            if k != "abilities" {
                out.insert(format!("{who}.{k}"), v);
            }
        }
        let v = sq.vet_mods();
        let mut put = |k: &str, v: String| {
            out.insert(format!("{who}.{k}"), v);
        };
        put("health", format!("{:.1}", sq.model_hps.iter().sum::<f32>()));
        put("place", format!("{:.0},{:.0}", sq.x, sq.z));
        put("suppression", format!("{:.2}", sq.suppression));
        put(
            "toggles",
            format!(
                "hold {} at {} stealth {} heal {}",
                sq.hold_fire, sq.prioritize_vehicles, sq.stealthed, sq.ambulance_heal_active
            ),
        );
        put(
            "state",
            format!(
                "retreat {} engine {}{} gun {} optics {} shock {}",
                sq.retreating,
                sq.engine_damaged,
                sq.engine_destroyed,
                sq.main_gun_destroyed,
                sq.optics_damaged,
                sq.crew_shocked_ticks > 0
            ),
        );
        put(
            "order",
            format!(
                "{:?} throw {} barrage {}",
                sq.order,
                sq.pending_throw.is_some(),
                sq.pending_barrage.is_some() || sq.active_barrage.is_some()
            ),
        );
        put("facing", format!("{:.1}", sq.facing_yaw));
        put("mag", format!("{}", sq.mag_remaining));
        put(
            "live",
            format!(
                "{:?} range{:.1}x{:.2} burst{:.2} scatter{:.2}",
                v.live, v.range_add, v.range_mult, v.burst_length_mult, v.scatter_mult
            ),
        );
        put(
            "buffs",
            format!(
                "{:?}",
                w.m23
                    .squads
                    .get(&id)
                    .map(|m| m
                        .active_buffs
                        .iter()
                        .map(|(k, b)| format!("{k}:{:?}", b.profile))
                        .collect::<Vec<_>>())
                    .unwrap_or_default()
            ),
        );
    }
    let mut put = |k: &str, v: String| {
        out.insert(k.to_string(), v);
    };
    put(
        "world.shells",
        w.grenades
            .iter()
            .map(|g| format!("{:?}", g.payload))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" "),
    );
    put("world.smoke", w.smoke_clouds.len().to_string());
    put("world.fire", w.fire_zones.len().to_string());
    put(
        "world.works",
        w.field_defenses
            .iter()
            .filter(|d| !d.destroyed)
            .map(|d| format!("{:?}", d.kind))
            .collect::<Vec<_>>()
            .join(" "),
    );
    put("world.charges", w.demo_charges.len().to_string());
    put(
        "world.dots",
        w.minimap_contacts(0).len().to_string(),
    );
    put(
        "world.reveals",
        w.recon_reveals
            .iter()
            .map(|r| format!("{:.0}m", r.radius))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" "),
    );
    put("world.flares", w.tripwire_flares.len().to_string());
    put(
        "world.traps",
        format!(
            "{:?}",
            w.m72.traps.iter().map(|t| t.kind).collect::<Vec<_>>()
        ),
    );
    put("world.heals", w.m72.heals.len().to_string());
    put(
        "world.planes",
        (w.active_aircraft.len() + w.m57.loiters.len() + w.m72.spotter_planes.len()).to_string(),
    );
    put(
        "world.shots",
        w.last_shots
            .iter()
            .filter(|x| x.team == w.players[0].team)
            .map(|x| x.weapon_stem.as_str().to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );
    put("world.squads", w.squads.len().to_string());
    put("world.buildings", w.buildings.len().to_string());
    put("world.wrecks", w.wrecks.len().to_string());
    put("world.supervised", format!("{:?}", w.m72.supervising.len()));
    put(
        "world.orders",
        format!(
            "{} {} {}",
            w.m23.counter_battery.len(),
            w.m50.retreat_points.len(),
            w.m44.salvage_jobs.len()
        ),
    );
    put("world.beacons", (w.retail_placed.len() + w.radio_beacons.len()).to_string());
    out
}

/// Where a player would click for `a`, and on whom.
fn click(s: &Scene, a: &RetailAbilitySpec) -> ((f32, f32), Option<SquadId>) {
    use AbilityTargetMode as M;
    let at = |id: SquadId| s.w.squads.get(&id).map_or((20.0, -10.0), |q| (q.x, q.z));
    let me = at(s.caster);
    let stem = a.stem.as_str();
    if crate::abilities::ability_orders::point_trap(stem).is_some() {
        return (s.point, None);
    }
    if stem.ends_with("interrogation") {
        return (s.body, None);
    }
    if stem.contains("salvage") {
        return (s.wreck, None);
    }
    if stem.starts_with("construct_") {
        return (me, None);
    }
    if stem == "captain_supervise" {
        let hq =
            s.w.buildings
                .iter()
                .find(|b| b.owner == 0)
                .map_or(me, |b| (b.x, b.z));
        return (hq, None);
    }
    let own = |dx: f32, dz: f32| (me.0 + dx, me.1 + dz);
    match a.target_mode {
        M::EnemyVehicle => (at(s.foe_tank), Some(s.foe_tank)),
        M::EnemyUnit => (at(s.foe), Some(s.foe)),
        M::FriendlyUnit if matches!(a.archetype, AbilityArchetype::Repair) => {
            (at(s.friend_tank), Some(s.friend_tank))
        }
        M::FriendlyUnit => (at(s.friend), Some(s.friend)),
        _ if matches!(a.archetype, AbilityArchetype::VehicleSelfRepair)
            || stem == "german_hulldown_ability" =>
        {
            (at(s.friend_tank), Some(s.friend_tank))
        }
        _ if stem.contains("wire_cutting")
            || stem.contains("destroy_cover")
            || stem.contains("destroy_barrier") =>
        {
            (own(0.0, 2.0), None)
        }
        // Mines go on open ground, not under an enemy's feet.
        _ if a.archetype == AbilityArchetype::MineLaying => (own(0.0, -7.0), None),
        _ if stem == "garrisoned_squad_facing" => (own(15.0, 0.0), None),
        _ if stem == "sapper_emplacement_tear_down" => (own(0.0, 3.0), None),
        _ if stem == "merge_ability_mp" => (at(s.friend), Some(s.friend)),
        _ => (at(s.foe), None),
    }
}

/// Things some abilities need in reach.
fn props(s: &mut Scene, l: &Live, a: &RetailAbilitySpec) {
    let stem = a.stem.as_str();
    let (x, z) = s.w.squads.get(&s.caster).map(|q| (q.x, q.z)).unwrap();
    if stem.contains("salvage") {
        let tank = s.foe_tank;
        let mut dead = s.w.squads[&tank].clone();
        dead.id = 7700;
        (dead.x, dead.z) = s.wreck;
        s.w.squads.insert(7700, dead);
        let src = DamageSource::labeled(0, "test", SquadRole::LineInfantry, false);
        s.w.hurt_and_record(7700, 1.0e6, &src);
        s.w.cleanup_dead_squads(vec![7700]);
    }
    if stem.contains("wire_cutting") {
        s.w.kit_place_defense(1, 1, FieldDefenseKind::BarbedWire, (x, z + 2.0));
    }
    if stem.contains("destroy_cover") || stem.contains("destroy_barrier") {
        s.w.kit_place_defense(1, 1, FieldDefenseKind::Sandbags, (x, z + 2.0));
    }
    if stem == "sapper_emplacement_tear_down" {
        s.w.kit_place_defense(
            0,
            s.w.players[0].team,
            FieldDefenseKind::Bofors,
            (x, z + 3.0),
        );
    }
    if stem == "officer_stop_retreat_mp" {
        s.w.force_retreat(s.friend);
    }
    if stem == "merge_ability_mp" {
        let f = s.w.squads.get_mut(&s.friend).unwrap();
        f.model_hps.truncate(3);
        f.models = 3;
    }
    if stem == "minesweeper_put_away_mp" {
        s.w.squads.get_mut(&s.caster).unwrap().has_minesweeper = true;
    }
    if stem == "minesweeper_deploy_mp" {
        s.w.squads.get_mut(&s.caster).unwrap().has_minesweeper = false;
    }
    if stem == "construct_armored_infantry_command" {
        // The Schwerer Panzer Headquarters comes after the other two.
        let hq =
            s.w.buildings
                .iter()
                .find(|b| b.owner == 0)
                .cloned()
                .unwrap();
        for (i, kind) in [BuildingKind::Barracks, BuildingKind::SupportDepot]
            .into_iter()
            .enumerate()
        {
            let mut b = hq.clone();
            (b.id, b.kind, b.x) = (8000 + i as u32, kind, hq.x + 30.0 + 20.0 * i as f32);
            s.w.buildings.push(b);
        }
    }
    if stem.starts_with("m3_equip") {
        s.w.squads.get_mut(&s.friend).unwrap().weapon_slots_used = 0;
    }
    if a.archetype == AbilityArchetype::VehicleSelfRepair {
        for id in [s.caster, s.friend_tank] {
            let q = s.w.squads.get_mut(&id).unwrap();
            q.engine_damaged = q.role.is_vehicle();
            q.engine_damaged_ticks = if q.engine_damaged { 4000 } else { 0 };
        }
    }
    // A snare's hit is a roll against the armor: this hull takes every one.
    if a.archetype == AbilityArchetype::AtGrenade {
        let t = s.w.squads.get_mut(&s.foe_tank).unwrap();
        (t.armor_front, t.armor_rear) = (60.0, 60.0);
    }
    if stem == "captain_supervise" || stem.starts_with("construct_") {
        let (hx, hz) =
            s.w.buildings
                .iter()
                .find(|b| b.owner == 0)
                .map(|b| (b.x, b.z))
                .unwrap();
        let toward = if hz > 0.0 { -1.0 } else { 1.0 };
        crate::abilities::execution_audit_tests::put(&mut s.w, s.caster, hx, hz + 18.0 * toward, 0.0);
    }
    if stem.contains("force_reload") {
        s.w.squads.get_mut(&s.caster).unwrap().mag_remaining = 1;
    }
    if stem == "german_hulldown_disable"
        && let Some(parts) = crate::abilities::ability_effects::ability_parts("german_hulldown_tanks_mp")
    {
        s.w.m72_start_parts(s.caster, "german_hulldown_tanks_mp", parts);
    }
    // Reloads of shells already aboard are refused: start on the other ones.
    if stem.contains("ammo_switch_ap") || stem.contains("ammo_switch_ap_shell") {
        let other =
            l.db.squad_kits
                .values()
                .flat_map(|k| &k.abilities)
                .find(|b| {
                    b.stem != a.stem
                        && b.stem.contains("ammo_switch")
                        && b.stem.split("_ammo").next() == stem.split("_ammo").next()
                });
        if let Some(o) = other.cloned() {
            s.w.execute_kit_ability(s.caster, &o, (x, z), None, None);
            for _ in 0..12 * SIM_TICK_HZ {
                s.w.step();
            }
        }
    }
}

/// How far the enemy stands for ability `a`.
fn reach(a: &RetailAbilitySpec) -> f32 {
    let max = if a.range_max > 0.0 { a.range_max } else { 18.0 };
    (max * 0.7).clamp(4.0, 60.0).max(a.range_min + 4.0)
}

fn prepare(l: &Live, stem: &str, a: &RetailAbilitySpec) -> Option<Scene> {
    let mut s = scene(l, stem, reach(a), 11)?;
    let gates: Vec<String> = a.gates.iter().chain(&a.display_gates).cloned().collect();
    let id = s.caster;
    grant(&mut s.w, id, &gates);
    // The Royal Engineers' plain Repair is the button of an army without Hammer.
    if a.forbidden.iter().any(|f| f == "player:company_hammer_mp") {
        s.w.players[0].building_techs.remove(&BuildingTech::BritishHammerSpec);
    }
    let q = s.w.squads.get_mut(&id).unwrap();
    q.vet_level = q.vet_level.max(a.vet_required);
    if a.archetype == AbilityArchetype::HoldFire {
        q.hold_fire = false;
    }
    props(&mut s, l, a);
    // Crew-served guns stand ready.
    if let Some(q) = s.w.squads.get_mut(&id) {
        q.setup_progress = 1.0;
    }
    Some(s)
}

/// Use ability `a` of squad `stem`: every field that came to differ from the twin world
/// within `secs`, with both values at its first difference.
pub(crate) fn use_ability(
    l: &Live,
    stem: &str,
    a: &RetailAbilitySpec,
    secs: u32,
) -> Result<BTreeMap<String, String>, String> {
    use_ability_until(l, stem, a, secs, |_| false)
}

/// [`use_ability`], stopping early once `done` says the differences so far suffice.
fn use_ability_until(
    l: &Live,
    stem: &str,
    a: &RetailAbilitySpec,
    secs: u32,
    done: impl Fn(&BTreeMap<String, String>) -> bool,
) -> Result<BTreeMap<String, String>, String> {
    let mut s = prepare(l, stem, a).ok_or("no scene")?;
    let mut twin = prepare(l, stem, a).ok_or("no scene")?;
    let (aim, on) = click(&s, a);
    let end = Some((aim.0 + 8.0, aim.1));
    if !s
        .w
        .activate_squad_ability(0, s.caster, &a.stem, aim, on, end)
    {
        let q = &s.w.squads[&s.caster];
        let lock = s.w.ability_lock(q, a);
        return Err(format!(
            "refused {lock:?} {:?}",
            s.w.tickers.last().map(|t| t.text.clone())
        ));
    }
    let mut diff = BTreeMap::new();
    for _ in 0..secs * SIM_TICK_HZ {
        s.w.step();
        twin.w.step();
        let (now, was) = (observe(&s), observe(&twin));
        for (k, v) in &now {
            if was.get(k) != Some(v) && !diff.contains_key(k) {
                diff.insert(
                    k.clone(),
                    format!("{} => {v}", was.get(k).map_or("-", String::as_str)),
                );
            }
        }
        for k in was.keys().filter(|k| !now.contains_key(*k)) {
            diff.entry(k.clone()).or_insert_with(|| "gone".into());
        }
        if done(&diff) {
            break;
        }
    }
    Ok(diff)
}

/// `(squad, ability)` of every ability button, once per squad that has it.
pub(crate) fn every_ability(l: &Live) -> Vec<(String, RetailAbilitySpec)> {
    let mut out: Vec<(String, RetailAbilitySpec)> =
        l.db.squad_kits
            .iter()
            .flat_map(|(k, kit)| {
                kit.abilities
                    .iter()
                    .filter(|a| !a.is_passive)
                    .map(move |a| (k.clone(), a.clone()))
            })
            .filter(|(_, a)| !crate::abilities::ability_orders::is_info_icon(&a.stem))
            .collect();
    out.sort_by(|a, b| (&a.1.stem, &a.0).cmp(&(&b.1.stem, &b.0)));
    out
}

#[test]
#[ignore = "prints what every active ability does"]
fn report_m72_abilities() {
    let Some(l) = live() else { return };
    let only = std::env::var("M72_ONLY").unwrap_or_default();
    let all = std::env::var("M72_ALL").is_ok();
    let mut seen = BTreeSet::new();
    let (mut n, mut dead, mut refused) = (0, 0, 0);
    for (stem, a) in every_ability(&l) {
        if !format!("{stem} {}", a.stem).contains(&only) || (!all && !seen.insert(a.stem.clone())) {
            continue;
        }
        n += 1;
        match use_ability(&l, &stem, &a, 30) {
            Ok(d) if d.is_empty() => {
                dead += 1;
                println!(
                    "DEAD {} <{stem}> {:?} {:?}",
                    a.stem, a.archetype, a.target_mode
                );
            }
            Ok(d) => println!(
                "ok   {} <{stem}> {:?}\n{}",
                a.stem,
                a.archetype,
                d.iter()
                    .map(|(k, v)| format!(
                        "       {k}: {}",
                        v.chars().take(170).collect::<String>()
                    ))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Err(e) => {
                refused += 1;
                println!(
                    "FAIL {} <{stem}> {:?} {:?} {e} gates {:?} forbid {:?}",
                    a.stem, a.archetype, a.target_mode, a.gates, a.forbidden
                );
            }
        }
    }
    println!("{n} abilities, {dead} dead, {refused} refused");
}

/// Every active ability button of every squad does something a player can see: not only a
/// step aside, a turn or a running order.
#[test]
fn live_m72_every_active_ability_takes_effect() {
    let Some(l) = live() else { return };
    let all = every_ability(&l);
    let seen: BTreeSet<&str> = all.iter().map(|(_, a)| a.stem.as_str()).collect();
    assert!(
        seen.len() >= 410 && all.len() >= 600,
        "{} abilities on {} buttons",
        seen.len(),
        all.len()
    );
    let telling = |d: &BTreeMap<String, String>| {
        d.keys().any(|k| {
            ![".place", ".facing", ".order", ".mag", "world.shots"]
                .iter()
                .any(|s| k.ends_with(s) || k == s)
        })
    };
    let faults: Vec<String> = crate::commanders::commander_cards_tests::each(&all, |(stem, a)| {
        // Orders whose whole effect is where a squad looks or stands, or a round chambered.
        let quiet = |d: &BTreeMap<String, String>| {
            telling(d) || (!d.is_empty() && matters_only_there(&a.stem))
        };
        match use_ability_until(&l, stem, a, 30, quiet) {
            Ok(d) if quiet(&d) => None,
            Ok(d) => Some(format!("{} <{stem}> {:?}: {d:?}", a.stem, a.archetype)),
            Err(e) => Some(format!("{} <{stem}> {:?}: {e}", a.stem, a.archetype)),
        }
    })
    .into_iter()
    .flatten()
    .filter(|f| !f.starts_with("garrisoned_squad_facing_unset"))
    .collect();
    assert!(
        faults.is_empty(),
        "{} of {}:\n{}",
        faults.len(),
        all.len(),
        faults.join("\n")
    );
}

fn matters_only_there(stem: &str) -> bool {
    stem.starts_with("force_reload_") || stem == "garrisoned_squad_facing"
}

/// Every `(modifier, usage, value)` below `t`, names without folder and extension.
pub(crate) fn modifiers(t: &RgdTable, out: &mut Vec<(String, String, f32)>) {
    let text = |k: &str| {
        t.get(k)
            .and_then(RgdValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let file = text("$REF");
    if let Some(m) = file.strip_prefix("modifiers\\") {
        let v = t.get("value").and_then(RgdValue::as_f32).unwrap_or(0.0);
        out.push((
            m.trim_end_matches(".lua").to_string(),
            text("usage_type"),
            v,
        ));
    }
    for e in &t.entries {
        if let Some(c) = e.value.as_table() {
            modifiers(c, out);
        }
    }
}

fn strings(t: &RgdTable, key: &str, out: &mut Vec<String>) {
    out.extend(t.get(key).and_then(RgdValue::as_str).map(str::to_string));
    for e in &t.entries {
        if let Some(c) = e.value.as_table() {
            strings(c, key, out);
        }
    }
}

/// The modifiers [`crate::abilities::ability_effects::EFFECTS`] applies are those in the abilities'
/// files: same modifier, added or multiplied alike, same number.
#[test]
fn live_m72_ability_numbers_match_the_archive() {
    let Some(l) = live() else { return };
    let files = crate::commanders::commander_cards_tests::Files::under(&l, "attrib/abilities/");
    let auras = crate::commanders::commander_cards_tests::Files::under(&l, "attrib/aura/");
    let mut bad = Vec::new();
    let mut read = 0;
    for (stems, parts) in crate::abilities::ability_effects::EFFECTS {
        for stem in stems
            .iter()
            .filter(|s| **s != crate::abilities::ability_effects::PROPAGANDA_FEAR)
        {
            let Some(path) = files.get(stem, "") else {
                bad.push(format!("{stem}: no file"));
                continue;
            };
            let mut found = Vec::new();
            let root = l.rgd(path).root;
            modifiers(&root, &mut found);
            let mut names = Vec::new();
            strings(&root, "aura", &mut names);
            for aura in names.iter().filter_map(|a| auras.get(a, "")) {
                modifiers(&l.rgd(aura).root, &mut found);
            }
            for (name, add, v) in parts.iter().flat_map(|p| p.mods) {
                read += 1;
                let name = name.split('@').next().unwrap();
                let hit = found.iter().any(|(m, usage, x)| {
                    (m == name || (name == "weapon_scatter_modifier" && m == "weapon_scatter"))
                        && (usage.starts_with("add") == *add)
                        && (x - v).abs() <= 0.006 * v.abs().max(0.001)
                });
                if !hit {
                    let there: Vec<_> = found
                        .iter()
                        .filter(|(m, ..)| m == name)
                        .map(|(_, u, x)| format!("{u} {x}"))
                        .collect();
                    bad.push(format!(
                        "{stem}: {name} add {add} {v}, the file has {there:?}"
                    ));
                }
            }
        }
    }
    assert!(read > 120, "{read} numbers read");
    assert!(
        bad.is_empty(),
        "{} of {read} numbers drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Every barrage, grenade, snare and satchel that carries explosive or fire takes health off
/// the enemy it is aimed at.
#[test]
fn live_m72_every_shell_and_grenade_hurts() {
    use AbilityArchetype as A;
    let Some(l) = live() else { return };
    let all: Vec<_> = every_ability(&l)
        .into_iter()
        .filter(|(_, a)| {
            !a.stem.ends_with("interrogation")
                && a.stem != "terror_officer_force_retreat"
                && !a.stem.contains("toggle")
        })
        .filter(|(_, a)| {
            matches!(
                a.archetype,
                A::BarrageHe
                    | A::BarrageIncendiary
                    | A::BarrageWhitePhosphorus
                    | A::BarrageDelayedFuse
                    | A::BarrageRocket
                    | A::BarrageCreeping
                    | A::GrenadeFrag
                    | A::GrenadeBundle
                    | A::GrenadeIncendiary
                    | A::RifleGrenade
                    | A::AtGrenade
                    | A::Satchel
                    | A::Airburst
                    | A::FlameAttack
            )
        })
        .collect();
    assert!(all.len() >= 140, "{}", all.len());
    let faults: Vec<String> = crate::commanders::commander_cards_tests::each(&all, |(stem, a)| {
        let hurt = |d: &BTreeMap<String, String>| {
            [
                "foe.health",
                "foe.alive",
                "foe tank.health",
                "foe tank.alive",
            ]
            .iter()
            .any(|k| d.contains_key(*k))
        };
        match use_ability_until(&l, stem, a, 60, hurt) {
            Ok(d) if hurt(&d) => None,
            Ok(d) => Some(format!(
                "{} <{stem}> {:?}: {:?}",
                a.stem,
                a.archetype,
                d.keys().collect::<Vec<_>>()
            )),
            Err(e) => Some(format!("{} <{stem}> {:?}: {e}", a.stem, a.archetype)),
        }
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(
        faults.is_empty(),
        "{} of {}:\n{}",
        faults.len(),
        all.len(),
        faults.join("\n")
    );
}

/// BUG-374: a Tulip strike clicked well short of a tank flies on to it, hurts it and stuns its
/// crew; the Pershing's HVAP round goes through one tank into the next.
#[test]
fn live_m72_skill_shots_fly_their_whole_line() {
    let Some(l) = live() else { return };
    for (stem, ability) in [
        (
            "sherman_firefly_squad_mp",
            "firefly_tulip_rocket_barrage_skill_shot_mp",
        ),
        ("m26_pershing_mp", "pershing_hvap_piercing_shot_ability"),
    ] {
        let spec = l.db.squad_kits[stem]
            .ability(ability)
            .expect(ability)
            .clone();
        let mut s = prepare(&l, stem, &spec).unwrap();
        let (x, z) = (s.w.squads[&s.caster].x, s.w.squads[&s.caster].z);
        crate::abilities::execution_audit_tests::put(
            &mut s.w,
            s.foe_tank,
            x,
            z + 30.0,
            std::f32::consts::PI,
        );
        let second = spawn(
            &mut s.w,
            &l,
            1,
            "tiger_squad_mp",
            x,
            z + 45.0,
            std::f32::consts::PI,
        )
        .unwrap();
        let hp = |w: &SimWorld, id| w.squads.get(&id).map_or(0.0, Squad::total_hp);
        let was = (hp(&s.w, s.foe_tank), hp(&s.w, second));
        assert!(s.w.activate_squad_ability(0, s.caster, ability, (x, z + 10.0), None, None));
        let now = (hp(&s.w, s.foe_tank), hp(&s.w, second));
        assert!(
            now.0 < was.0 && now.1 < was.1,
            "{ability}: {was:?} -> {now:?}"
        );
        if stem.starts_with("sherman_firefly") {
            assert!(
                s.w.squads.get(&second).unwrap().crew_shocked_ticks > 0,
                "stunned"
            );
        }
    }
}

/// The scene with ability `stem` of `squad` open and pressed, and whether it was taken.
fn press(l: &Live, squad: &str, stem: &str) -> (Scene, bool) {
    let a = l.db.squad_kits[squad]
        .ability(stem)
        .unwrap_or_else(|| panic!("{squad} has no {stem}"))
        .clone();
    let mut s = prepare(l, squad, &a).unwrap();
    let (aim, on) = click(&s, &a);
    let end = Some((aim.0 + 8.0, aim.1));
    let taken = s.w.activate_squad_ability(0, s.caster, stem, aim, on, end);
    (s, taken)
}

fn run(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).ceil() as u32 {
        w.step();
    }
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, Squad::total_hp)
}

/// BUG-352, BUG-354: questioning a casualty, ordering a retreat and propaganda shells hurt
/// nobody; the last two send the enemy home or frighten him.
#[test]
fn live_m72_words_wound_nobody() {
    let Some(l) = live() else { return };
    for (squad, stem, flees) in [
        ("grenadier_squad_mp", "jaeger_interrogation", false),
        (
            "terror_officer_squad_mp",
            "terror_officer_force_retreat",
            true,
        ),
        (
            "commissar_commander_squad_mp",
            "commissar_propaganda_artillery",
            true,
        ),
    ] {
        if l.db
            .squad_kits
            .get(squad)
            .and_then(|k| k.ability(stem))
            .is_none()
        {
            panic!("{squad} lost {stem}");
        }
        let (mut s, taken) = press(&l, squad, stem);
        assert!(taken, "{stem}");
        let (was, tank) = (hp(&s.w, s.foe), hp(&s.w, s.foe_tank));
        let mut fled = false;
        for _ in 0..30 * SIM_TICK_HZ {
            s.w.step();
            let feared =
                s.w.m23
                    .squads
                    .get(&s.foe)
                    .is_some_and(|m| !m.active_buffs.is_empty());
            fled |= s.w.squads[&s.foe].retreating || feared;
        }
        assert!(
            hp(&s.w, s.foe) >= was && hp(&s.w, s.foe_tank) >= tank,
            "{stem} wounds"
        );
        assert_eq!(fled, flees, "{stem} moves the enemy");
    }
}

/// BUG-353: a trap laid under a captured point waits there and goes off when an enemy takes
/// the point, not by itself.
#[test]
fn live_m72_a_point_trap_waits_for_the_enemy() {
    let Some(l) = live() else { return };
    let (mut s, taken) = press(&l, "combat_engineer_squad_mp", "engineer_booby_trap");
    assert!(taken);
    let was = hp(&s.w, s.foe);
    run(&mut s.w, 20.0);
    assert_eq!(s.w.m72.traps.len(), 1, "armed after 15 s");
    run(&mut s.w, 20.0);
    assert_eq!(
        (s.w.m72.traps.len(), hp(&s.w, s.foe)),
        (1, was),
        "and patient"
    );
    let own = [s.caster, s.friend, s.friend_tank];
    for id in own {
        crate::abilities::execution_audit_tests::put(&mut s.w, id, -90.0, -90.0, 0.0);
    }
    let (foe, point) = (s.foe, s.point);
    crate::abilities::execution_audit_tests::put(&mut s.w, foe, point.0, point.1, 0.0);
    for _ in 0..90 * SIM_TICK_HZ {
        s.w.step();
        if s.w.m72.traps.is_empty() {
            break;
        }
    }
    assert!(s.w.m72.traps.is_empty(), "sprung");
    assert!(hp(&s.w, s.foe) < was, "80 damage within 6 m");
}

/// BUG-355: the info icons of the retail card are no buttons.
#[test]
fn live_m72_info_icons_do_nothing() {
    let Some(l) = live() else { return };
    let mut seen = 0;
    for (squad, kit) in l.db.squad_kits.iter() {
        for a in kit
            .abilities
            .iter()
            .filter(|a| crate::abilities::ability_orders::is_info_icon(&a.stem))
        {
            seen += 1;
            let Some(mut s) = prepare(&l, squad, a) else {
                panic!("{squad}")
            };
            let purse = s.w.players[0].resources.munitions;
            let at = click(&s, a);
            assert!(
                !s.w.activate_squad_ability(0, s.caster, &a.stem, at.0, at.1, None),
                "{squad} {}",
                a.stem
            );
            assert_eq!(s.w.players[0].resources.munitions, purse);
        }
    }
    assert!(seen >= 10, "{seen}");
}

/// BUG-358: repair and healing run at their retail rates instead of filling up at once.
#[test]
fn live_m72_mending_takes_time() {
    let Some(l) = live() else { return };
    let repair = |k: &crate::squad_kits::RetailSquadKit| {
        k.abilities
            .iter()
            .find(|a| a.archetype == AbilityArchetype::Repair && a.stem.contains("repair"))
            .map(|a| a.stem.clone())
    };
    let stem = repair(&l.db.squad_kits["combat_engineer_squad_mp"]).unwrap();
    let (mut s, taken) = press(&l, "combat_engineer_squad_mp", &stem);
    assert!(taken);
    let was = hp(&s.w, s.friend_tank);
    run(&mut s.w, 1.0);
    let full = s.w.squads[&s.friend_tank].hp_per_model;
    assert!(hp(&s.w, s.friend_tank) < full * 0.75, "not at once");
    run(&mut s.w, 19.0);
    let gained = hp(&s.w, s.friend_tank) - was;
    assert!(
        gained > 20.0 && gained < full * 0.5,
        "{gained} health in 20 s"
    );
}

/// BUG-361: the Sturmtiger fires one rocket, then must load the next for its retail time
/// before it can fire again.
#[test]
fn live_m72_the_sturmtiger_loads_its_rockets() {
    use crate::abilities::ability_orders::{STURMTIGER_RELOAD, STURMTIGER_ROCKET};
    let Some(l) = live() else { return };
    let (mut s, taken) = press(&l, "sturmtiger_squad_mp", STURMTIGER_ROCKET);
    assert!(taken);
    run(&mut s.w, 12.0);
    let at = (s.w.squads[&s.caster].x, s.w.squads[&s.caster].z + 30.0);
    let me = s.caster;
    let can = |w: &SimWorld, stem: &str| {
        let sq = &w.squads[&me];
        let a = w.squad_kit(sq).unwrap().ability(stem).unwrap();
        w.ability_lock(sq, a).is_none()
    };
    // Longer than the rocket's own recharge: an empty tube stays empty.
    run(&mut s.w, 90.0);
    assert!(!can(&s.w, STURMTIGER_ROCKET), "empty");
    assert!(can(&s.w, STURMTIGER_RELOAD));
    assert!(s.w.activate_squad_ability(0, s.caster, STURMTIGER_RELOAD, at, None, None));
    run(&mut s.w, 5.0);
    assert!(!can(&s.w, STURMTIGER_ROCKET), "loading");
    run(&mut s.w, 60.0);
    assert!(can(&s.w, STURMTIGER_ROCKET), "loaded");
}

/// BUG-375: a button its commander has not put on the card cannot be pressed: an officer post
/// alone does not give Riflemen Molotovs, flares or Fire Up.
#[test]
fn live_m72_hidden_buttons_cannot_be_pressed() {
    let Some(l) = live() else { return };
    for stem in [
        "molotov_grenade_mp",
        "riflemen_fire_flares_ability_mp",
        "rifleman_fire_up_mp",
    ] {
        let a = l.db.squad_kits["riflemen_squad_mp"]
            .ability(stem)
            .unwrap()
            .clone();
        let mut s = scene(&l, "riflemen_squad_mp", 12.0, 3).unwrap();
        s.w.players[0]
            .building_techs
            .insert(BuildingTech::UsfActivatePlatoon);
        let at = click(&s, &a);
        let purse = s.w.players[0].resources.munitions;
        assert_eq!(
            s.w.ability_lock(&s.w.squads[&s.caster], &a),
            Some(AbilityLockReason::Commander),
            "{stem}"
        );
        assert!(
            !s.w.activate_squad_ability(0, s.caster, stem, at.0, at.1, None),
            "{stem}"
        );
        assert_eq!(s.w.players[0].resources.munitions, purse);
        let id = s.caster;
        grant(&mut s.w, id, &a.display_gates);
        assert!(
            s.w.activate_squad_ability(0, s.caster, stem, at.0, at.1, None),
            "{stem} with its commander"
        );
    }
}
