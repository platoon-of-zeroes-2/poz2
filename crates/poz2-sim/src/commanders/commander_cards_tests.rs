//! Milestone 72: every one of the commander cards of the 67 retail commanders, cast (or
//! bought) through the player command in a live [`SimWorld`] beside a twin world where
//! nobody does. Whatever differs is the card's effect.
use crate::abilities::ability_effects_tests::{observe, scene, Scene};
use crate::abilities::execution_audit_tests::{foe_of, spawn};
use crate::*;
use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeMap, BTreeSet};

/// `(commander, slot)` of the first commander that carries `row`.
pub(crate) fn carrier_of(row: &DoctrineAbility) -> Option<(&'static RetailCommander, u8)> {
    crate::protocol::RETAIL_COMMANDERS.iter().find_map(|c| {
        c.doctrine()
            .iter()
            .position(|r| r.rgd_path == row.rgd_path)
            .map(|i| (c, i as u8))
    })
}

fn caster_stem(army: Faction) -> &'static str {
    match army {
        Faction::Soviet => "conscript_squad_mp",
        Faction::UsForces => "riflemen_squad_mp",
        Faction::British => "tommy_squad_mp",
        Faction::Wehrmacht => "grenadier_squad_mp",
        Faction::Okw => "volksgrenadier_squad_mp",
    }
}

/// The field before `row` is used: its commander locked in, command points and stores full.
pub(crate) fn card_scene(l: &Live, row: &DoctrineAbility) -> Option<(Scene, u8)> {
    let (commander, slot) = carrier_of(row)?;
    let mut s = scene(l, caster_stem(commander.faction), 22.0, 31)?;
    let p = &mut s.w.players[0];
    p.active_retail_commander = Some(commander.server_id);
    p.command_points = 20;
    p.doctrine_cooldowns.clear();
    Some((s, slot))
}

/// The player's purse, orders and whatever came down by parachute.
fn stores(s: &Scene) -> BTreeMap<String, String> {
    let w = &s.w;
    let r = &w.players[0].resources;
    let mut out = BTreeMap::new();
    let mut put = |k: &str, v: String| {
        out.insert(k.to_string(), v);
    };
    put(
        "stores.purse",
        format!("{:.0} {:.0} {:.0}", r.manpower, r.munitions, r.fuel),
    );
    put(
        "stores.cards",
        w.m72
            .cards
            .running
            .iter()
            .map(|c| c.key.clone())
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "stores.command vehicle",
        format!("{:?}", w.m72.cards.command_vehicles),
    );
    put(
        "stores.crates",
        w.supply_crates
            .iter()
            .map(|c| format!("{}/{}/{}", c.manpower, c.munitions, c.fuel))
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "stores.guns",
        w.dropped_weapons
            .iter()
            .map(|g| g.retail_squad.clone())
            .collect::<Vec<_>>()
            .join(" "),
    );
    out
}

/// Everything the player's army may build, train, buy and use that waits for a commander.
pub(crate) fn openings(l: &Live, w: &SimWorld) -> BTreeSet<String> {
    let faction = w.players[0].faction;
    let mut out = BTreeSet::new();
    for u in
        l.db.squad_kits
            .keys()
            .filter_map(|s| crate::roster_unit(s))
            .filter(|u| u.faction == faction)
    {
        if w.commander_build_shown(0, u.sbps) {
            out.insert(format!("unit {}", u.sbps));
        }
    }
    for c in l.db.retail_constructions.iter() {
        if crate::abilities::execution_audit_tests::army_of(&l.db, &c.builder_sbps) == faction
            && w.retail_construction_unlocked(0, &c.spec)
        {
            out.insert(format!("build {} by {}", c.spec.ebp, c.builder_sbps));
        }
    }
    for u in CommanderSquadUpgrade::ALL {
        if w.commander_upgrade_unlocked(0, u) {
            out.insert(format!("upgrade {u:?}"));
        }
    }
    let owned = w.player_retail_upgrades(0);
    for (stem, kit) in
        l.db.squad_kits
            .iter()
            .filter(|(s, _)| crate::abilities::execution_audit_tests::army_of(&l.db, s) == faction)
    {
        let met = |gates: &[String]| {
            gates.iter().any(|g| {
                owned
                    .iter()
                    .any(|o| g.split(['|', '+', ':']).any(|t| t == o))
            })
        };
        out.extend(
            kit.upgrades
                .iter()
                .filter(|u| met(&u.gates))
                .map(|u| format!("{stem} may buy {}", u.stem)),
        );
        out.extend(
            kit.abilities
                .iter()
                .filter(|a| met(&a.gates))
                .map(|a| format!("{stem} may use {}", a.stem)),
        );
    }
    out
}

/// What owning passive `row` opens that the army did not have.
pub(crate) fn passive_opens(l: &Live, row: &DoctrineAbility) -> Vec<String> {
    let Some((mut s, _)) = card_scene(l, row) else {
        return vec![];
    };
    s.w.players[0].command_points = 0;
    let before = openings(l, &s.w);
    s.w.players[0]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
    openings(l, &s.w).difference(&before).cloned().collect()
}

pub(crate) struct Outcome {
    pub diff: BTreeMap<String, String>,
    pub arrived: Vec<String>,
    pub hurt: f32,
    pub shells: usize,
    pub paid: [f32; 3],
}

/// Use `row` at the enemy (or where `aim` says) and play `secs`.
pub(crate) fn use_card(
    l: &Live,
    row: &DoctrineAbility,
    aim: Option<(f32, f32)>,
    secs: u32,
) -> Result<Outcome, String> {
    let (mut s, slot) = card_scene(l, row).ok_or("no commander carries it")?;
    let (mut twin, _) = card_scene(l, row).ok_or("no scene")?;
    twin.w.players[0].command_points = 0;
    let passive = s.w.doctrine_terms(0, row).ok_or("no terms")?.is_passive;
    let foe = (s.w.squads[&s.foe].x + 3.0, s.w.squads[&s.foe].z);
    let own = match row.key() {
        "command_vehicle" => Some((s.w.squads[&s.friend_tank].x, s.w.squads[&s.friend_tank].z)),
        "air_drop_resources" => {
            for w in [&mut s.w, &mut twin.w] {
                w.points[0].kind = PointKind::Fuel;
            }
            Some(s.point)
        }
        _ => None,
    };
    let (x, z) = aim.or(own).unwrap_or(foe);
    let before = s.w.players[0].resources.clone();
    let known: BTreeSet<SquadId> = s.w.squads.keys().copied().collect();
    s.w.apply_commands(0, &[SimCommand::UseRetailCommanderAbility { slot, x, z }]);
    let after = s.w.players[0].resources.clone();
    let used = if passive {
        s.w.players[0].doctrine_unlocks.contains(row.rgd_path)
    } else {
        s.w.players[0].doctrine_cooldowns.contains_key(row.rgd_path)
    };
    if !used {
        return Err(format!(
            "refused: {:?} {:?}",
            s.w.retail_ability_block(0, slot),
            s.w.tickers.last().map(|t| t.text.clone())
        ));
    }
    let mut out = Outcome {
        diff: BTreeMap::new(),
        arrived: vec![],
        hurt: 0.0,
        shells: 0,
        paid: [
            before.manpower - after.manpower,
            before.munitions - after.munitions,
            before.fuel - after.fuel,
        ],
    };
    let hp = |s: &Scene| {
        [s.foe, s.foe_tank]
            .iter()
            .map(|i| {
                s.w.squads
                    .get(i)
                    .map_or(0.0, |q| q.model_hps.iter().sum::<f32>())
            })
            .sum::<f32>()
    };
    let mut seen = BTreeSet::new();
    for tick in 0..secs * SIM_TICK_HZ {
        s.w.step();
        twin.w.step();
        for g in &s.w.grenades {
            if seen.insert(g.id) {
                out.shells += 1;
            }
        }
        out.hurt = out.hurt.max(hp(&twin) - hp(&s));
        let (mut now, mut was) = (observe(&s), observe(&twin));
        if tick % SIM_TICK_HZ == 0 {
            now.extend(stores(&s));
            was.extend(stores(&twin));
        }
        for (k, v) in &now {
            let old = was.get(k).cloned();
            if old.as_ref() != Some(v) && !out.diff.contains_key(k) {
                out.diff
                    .insert(k.clone(), format!("{} => {v}", old.unwrap_or("-".into())));
            }
        }
    }
    out.arrived =
        s.w.squads
            .iter()
            .filter(|(id, q)| !known.contains(id) && q.owner == 0)
            .map(|(_, q)| q.retail_squad.clone())
            .collect();
    Ok(out)
}

#[test]
#[ignore = "prints what every commander card does"]
fn report_m72_commanders() {
    let Some(l) = live() else { return };
    let only = std::env::var("M72_ONLY").unwrap_or_default();
    let (mut n, mut dead, mut refused) = (0, 0, 0);
    for row in RETAIL_DOCTRINE_ABILITIES
        .iter()
        .filter(|r| r.rgd_path.contains(&only))
    {
        n += 1;
        let t = card_scene(&l, row).and_then(|(s, _)| s.w.doctrine_terms(0, row));
        let head = format!(
            "{} {} {:?} {}",
            row.race().map_or("?", |f| f.code()),
            row.key(),
            row.kind,
            t.map_or("no terms".into(), |t| format!(
                "cp{} {}/{}/{} rc{} target {} passive {}",
                t.cp_required,
                t.manpower,
                t.munitions,
                t.fuel,
                t.recharge_secs,
                t.needs_target,
                t.is_passive
            )),
        );
        let opens = if row.is_passive() {
            passive_opens(&l, row)
        } else {
            vec![]
        };
        if !opens.is_empty() {
            println!("OPEN {}: {}", row.key(), opens.join("; "));
        }
        match use_card(&l, row, None, 40) {
            Ok(o) if o.diff.is_empty() && !opens.is_empty() => println!("ok   {head}"),
            Ok(o) if o.diff.is_empty() => {
                dead += 1;
                println!("DEAD {head}");
            }
            Ok(o) => println!(
                "ok   {head} paid {:?} arrived {:?} hurt {:.0} shells {}\n{}",
                o.paid,
                o.arrived,
                o.hurt,
                o.shells,
                o.diff
                    .iter()
                    .map(|(k, v)| format!(
                        "       {k}: {}",
                        v.chars().take(230).collect::<String>()
                    ))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Err(e) => {
                refused += 1;
                println!("FAIL {head} {e}");
            }
        }
    }
    let _ = foe_of(Faction::Soviet);
    println!("{n} cards, {dead} dead, {refused} refused");
}

#[test]
#[ignore = "prints every commander card's retail text"]
fn report_m72_commander_texts() {
    let Some(l) = live() else { return };
    for row in RETAIL_DOCTRINE_ABILITIES {
        let d =
            l.db.doctrine_ability(row.rgd_path)
                .map(|s| s.description.clone())
                .unwrap_or_default();
        println!(
            "TEXT {:?} {} | {}",
            row.kind,
            row.key(),
            d.replace('\n', " / ")
        );
    }
}

/// Run `f` over `items` on up to eight threads, in order.
pub(crate) fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { return };
                    let r = f(item);
                    out.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// Cards whose effect waits for something the open field does not offer. Each has a test of
/// its own below.
const TESTED_APART: &[&str] = &[
    "british_hold_the_line",
    "for_the_father_land",
    "relief_infantry",
    "rapid_conscription",
    "radio_intercept",
    "advanced_assembly",
    "order227",
];

/// Why `row` fails to do what its retail card promises; `None` when it does.
fn card_fault(l: &Live, row: &DoctrineAbility) -> Option<String> {
    let key = row.key();
    let faction = row.race()?;
    if TESTED_APART.contains(&key) {
        return None;
    }
    if row.is_passive() {
        if key == "elite_vehicle_crews" {
            return None;
        }
        // A card a commander has from the start (0 CP) opens its unit at once.
        let units = crate::commander_row_units(row);
        if !units.is_empty() {
            let (mut s, _) = card_scene(l, row)?;
            let gate = |w: &SimWorld| units.iter().all(|u| w.commander_build_shown(0, u.sbps));
            let with = gate(&s.w);
            s.w.players[0].active_retail_commander = None;
            return (!with || gate(&s.w)).then(|| format!("unlocks nothing: shown with {with}"));
        }
        return passive_opens(l, row)
            .is_empty()
            .then(|| "opens nothing".into());
    }
    let terms = card_scene(l, row)?.0.w.doctrine_terms(0, row)?;
    let secs = if matches!(row.effect(), crate::doctrine::DoctrineEffect::CallIn { .. }) {
        12
    } else {
        32
    };
    let o = match use_card(l, row, None, secs) {
        Ok(o) => o,
        Err(e) => return Some(e),
    };
    let paid = [terms.manpower, terms.munitions, terms.fuel];
    let back = match key {
        "manpower_blitz" => [500.0, 0.0, 0.0],
        "munition_blitz" => [0.0, 75.0, 0.0],
        _ => [0.0; 3],
    };
    if (0..3).any(|i| (o.paid[i] - (paid[i] - back[i])).abs() > 0.01) {
        return Some(format!("paid {:?}, priced {paid:?}", o.paid));
    }
    let has = |k: &str| o.diff.keys().any(|d| d.contains(k));
    use crate::doctrine::DoctrineEffect as E;
    let done = match row.effect() {
        E::CallIn { .. } => {
            let want: Vec<String> = row
                .fielded_squads()
                .iter()
                .map(|p| crate::doctrine::sbps_stem(p).to_string())
                .collect();
            // A crewless gun lands for anyone to man.
            let guns = o.diff.get("stores.guns").cloned().unwrap_or_default();
            // The glider sets its Commandos down and stays a wreck.
            let want: Vec<String> = want
                .into_iter()
                .map(|w| {
                    if key == "glider_commandos_only" {
                        "commando_squad_mp".into()
                    } else {
                        w
                    }
                })
                .collect();
            want.iter()
                .all(|w| o.arrived.contains(w) || guns.contains(w.as_str()))
                && !want.is_empty()
        }
        E::Barrage {
            payload: crate::doctrine::StrikePayload::Smoke,
            ..
        } => has("world.smoke"),
        E::Barrage { .. } if key == "fear_propaganda" => has("foe.state"),
        // Three incendiary shells in a 15 m circle: the burning ground is the effect.
        E::Barrage {
            payload: crate::doctrine::StrikePayload::Incendiary,
            ..
        } => o.hurt > 1.0 || has("world.fire"),
        E::Barrage { .. } => o.hurt > 1.0,
        E::Recon { .. } => has("world.reveals") || has("world.planes"),
        E::Supply { .. } | E::Medical { .. } => has("stores.crates"),
        E::Structure(_) | E::Mines { .. } => has("world.works"),
        E::MarkTarget => has("foe tank.buffs") && has("world.reveals"),
        E::Buff(_) => match key {
            "spy_network" | "tank_detection" => has("world.reveals"),
            "manpower_blitz" | "munition_blitz" => has("stores.cards"),
            _ => has(".buffs") && o.diff.len() > 3,
        },
        E::Passive(_) => false,
    };
    (!done).then(|| {
        format!(
            "{faction:?} {:?}: {:?} arrived {:?} hurt {}",
            row.effect(),
            o.diff,
            o.arrived,
            o.hurt
        )
    })
}

/// All 218 cards of the 67 commanders: a call-in brings its retail squads, a strike hurts,
/// a recon flight reveals, an order changes the squads it names, a passive opens a unit, a
/// construction, an upgrade or an ability; and each costs what it says.
#[test]
fn live_m72_every_commander_card_takes_effect() {
    let Some(l) = live() else { return };
    assert_eq!(RETAIL_DOCTRINE_ABILITIES.len(), 218);
    let faults: Vec<String> = each(RETAIL_DOCTRINE_ABILITIES, |row| {
        card_fault(&l, row).map(|f| format!("{}: {f}", row.rgd_path))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(
        faults.is_empty(),
        "{} cards:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

// ---- numbers against the installed game -----------------------------------------------------

/// Paths of the archive's files under `dir` by stem, `race`'s own first.
pub(crate) struct Files(BTreeMap<String, Vec<String>>);

impl Files {
    pub(crate) fn under(l: &Live, dir: &str) -> Self {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for e in l.vfs.iter() {
            let p = e.vfs_path.as_str();
            if p.starts_with(dir) && p.ends_with(".rgd") {
                let stem = p.rsplit('/').next().unwrap().trim_end_matches(".rgd");
                out.entry(stem.to_string()).or_default().push(p.to_string());
            }
        }
        Self(out)
    }

    pub(crate) fn get(&self, stem: &str, race: &str) -> Option<&str> {
        let all = self.0.get(stem)?;
        all.iter()
            .find(|p| p.split('/').nth(2) == Some(race))
            .or(all.first())
            .map(String::as_str)
    }
}

pub(crate) fn num(t: &RgdTable, path: &[&str]) -> f32 {
    t.get_path(path).and_then(RgdValue::as_f32).unwrap_or(0.0)
}

/// Whether some string below `t` is `word`.
fn says(t: &RgdTable, word: &str) -> bool {
    t.entries.iter().any(|e| {
        e.value.as_str().is_some_and(|s| {
            s.rsplit(['/', '\\'])
                .next()
                .map(|s| s.trim_end_matches(".rgd"))
                == Some(word)
        }) || e.value.as_table().is_some_and(|c| says(c, word))
    })
}

/// Whether some `key` below `t` is `v`.
fn holds(t: &RgdTable, key: &str, v: f32) -> bool {
    t.get(key)
        .and_then(RgdValue::as_f32)
        .is_some_and(|x| (x - v).abs() < 0.01)
        || t.entries
            .iter()
            .any(|e| e.value.as_table().is_some_and(|c| holds(c, key, v)))
}

#[test]
fn live_m72_card_numbers_match_the_archive() {
    use crate::commanders::commander_cards as card;
    let Some(l) = live() else { return };
    let abilities = Files::under(&l, "attrib/abilities/");
    let weapons = Files::under(&l, "attrib/weapon/");
    let mut bad = Vec::new();
    let mut check = |what: String, sim: f32, retail: f32| {
        if (sim - retail).abs() > 0.011 * retail.abs().max(1.0) {
            bad.push(format!("{what}: sim {sim}, retail {retail}"));
        }
    };
    let bag_of = |key: &str, ability: &str| {
        let row = DoctrineAbility::by_key(key).unwrap_or_else(|| panic!("{key}"));
        let race = row.rgd_path.split('/').nth(2).unwrap();
        l.rgd(
            abilities
                .get(ability, race)
                .unwrap_or_else(|| panic!("{ability}")),
        )
        .root
    };
    for c in card::CARD_ABILITIES {
        let root = bag_of(c.key, c.ability);
        for (i, res) in ["manpower", "munition", "fuel"].into_iter().enumerate() {
            check(
                format!("{} {res}", c.key),
                c.cost[i],
                num(&root, &["ability_bag", "cost", res]),
            );
        }
        check(
            format!("{} recharge", c.key),
            c.recharge,
            num(&root, &["ability_bag", "recharge_time"]),
        );
    }
    for e in card::ARMY_EFFECTS {
        // What the card tells the player, not the archive's number: see `VALIANT_ASSAULT_SECS`.
        if e.key == "valiant_assault" {
            assert_eq!(e.secs, card::VALIANT_ASSAULT_SECS);
            let ucs = poz2_rgd::UcsTable::load_from_coh2_dir(&l.vfs.root_dir, "english").unwrap();
            let words = ucs.get(11_065_286).expect("the card's text");
            assert!(words.contains(&format!("Duration {} seconds", e.secs)), "{words}");
            continue;
        }
        let root = bag_of(e.key, e.ability);
        // The modifiers may outlive the ability's own clock (For Mother Russia: 60 of 45 s).
        let retail = if holds(&root, "duration", e.secs) {
            e.secs
        } else {
            num(&root, &["ability_bag", "duration_time"])
        };
        check(format!("{} duration", e.key), e.secs, retail);
    }
    for p in card::AIR_PLANS {
        let key = if p.key == "british_hold_the_line_typhoons" {
            "british_hold_the_line"
        } else {
            p.key
        };
        let root = bag_of(key, p.ability);
        for s in p.sorties {
            check(
                format!("{} flies {}", p.key, s.squad),
                1.0,
                f32::from(u8::from(says(&root, s.squad))),
            );
            let w = l
                .rgd(
                    weapons
                        .get(s.gun.weapon, "")
                        .unwrap_or_else(|| panic!("{}", s.gun.weapon)),
                )
                .root;
            let of = |path: &[&str]| num(&w, &[&["weapon_bag"], path].concat());
            let name = format!("{} {}", p.key, s.gun.weapon);
            check(
                format!("{name} damage"),
                s.gun.damage,
                of(&["damage", "max"]),
            );
            check(
                format!("{name} blast"),
                s.gun.aoe,
                of(&["area_effect", "area_info", "radius"]),
            );
            check(
                format!("{name} suppression"),
                s.gun.suppression,
                of(&["suppression", "amount"]),
            );
        }
    }
    for (key, squad) in card::RECHARGE_WAITS {
        let ability = DoctrineAbility::by_key(key)
            .unwrap()
            .cast_ability()
            .unwrap();
        let root = bag_of(key, ability);
        let t = root
            .get_path(&["ability_bag", "requirements_self_recharge"])
            .and_then(RgdValue::as_table);
        check(
            format!("{key} waits for {squad}"),
            1.0,
            f32::from(u8::from(t.is_some_and(|t| says(t, squad)))),
        );
    }
    assert!(
        bad.is_empty(),
        "{} numbers drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

// ---- cards that wait for something ----------------------------------------------------------

/// The scene of `key` with its card in hand, and that card's slot.
pub(crate) fn holding(l: &Live, key: &str) -> (Scene, u8) {
    card_scene(l, DoctrineAbility::by_key(key).unwrap()).unwrap()
}

pub(crate) fn cast(s: &mut Scene, slot: u8, x: f32, z: f32) {
    s.w.apply_commands(0, &[SimCommand::UseRetailCommanderAbility { slot, x, z }]);
}

pub(crate) fn run(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
}

/// Where the first player's base stands, a little before its headquarters.
pub(crate) fn own_ground(s: &Scene) -> (f32, f32) {
    let p = &s.w.players[0];
    (
        p.hq_x - p.hq_x.signum() * 14.0,
        p.hq_z - p.hq_z.signum() * 14.0,
    )
}

fn kill_men(s: &mut Scene, id: SquadId, n: usize) {
    let src = DamageSource::labeled(1, "test", SquadRole::LineInfantry, false);
    for _ in 0..n {
        let hp = s.w.squads[&id].current_model_hp;
        s.w.hurt_and_record(id, hp + 0.1, &src);
    }
}

#[test]
fn live_m72_orders_on_own_ground_protect_infantry_there_only() {
    let Some(l) = live() else { return };
    for (key, kept) in [
        ("for_the_father_land", 0.65),
        ("british_hold_the_line", 0.8),
    ] {
        let (mut s, slot) = holding(&l, key);
        let (hx, hz) = own_ground(&s);
        crate::abilities::execution_audit_tests::put(&mut s.w, s.friend, hx, hz, 0.0);
        let (home, away) = (s.friend, s.caster);
        let base = s.w.squads[&home].vet_mods().received_accuracy_mult;
        cast(&mut s, slot, 0.0, 0.0);
        run(&mut s.w, 1.0);
        let at = |id: SquadId, w: &SimWorld| w.squads[&id].vet_mods().received_accuracy_mult;
        assert!(
            (at(home, &s.w) / base - kept).abs() < 0.001,
            "{key}: {} of {base}",
            at(home, &s.w)
        );
        assert!(
            (at(away, &s.w) / base - 1.0).abs() < 0.001,
            "{key}: away from base"
        );
    }
}

#[test]
fn live_m72_hold_the_line_sends_typhoons_at_an_intruder() {
    let Some(l) = live() else { return };
    let (mut s, slot) = holding(&l, "british_hold_the_line");
    let (hx, hz) = own_ground(&s);
    crate::abilities::execution_audit_tests::put(&mut s.w, s.foe, hx, hz, 0.0);
    let before: f32 = s.w.squads[&s.foe].model_hps.iter().sum();
    cast(&mut s, slot, 0.0, 0.0);
    run(&mut s.w, 18.0);
    assert!(s.w.m57.loiters.is_empty(), "the planes need 20 s");
    run(&mut s.w, 22.0);
    let after: f32 =
        s.w.squads
            .get(&s.foe)
            .map_or(0.0, |q| q.model_hps.iter().sum());
    assert!(after < before, "strafed: {before} -> {after}");
}

#[test]
fn live_m72_losses_bring_one_relief_squad() {
    let Some(l) = live() else { return };
    for (key, losses, stem) in [
        ("rapid_conscription", 6, "conscript_squad_mp"),
        ("relief_infantry", 5, "ostruppen_squad_mp"),
    ] {
        let (mut s, slot) = holding(&l, key);
        let count = |w: &SimWorld| {
            w.squads
                .values()
                .filter(|q| q.owner == 0 && q.models > 0 && q.retail_squad == stem)
                .count()
        };
        cast(&mut s, slot, 0.0, 0.0);
        s.w.step();
        let start = count(&s.w);
        let (friend, caster) = (s.friend, s.caster);
        kill_men(&mut s, friend, 3);
        kill_men(&mut s, caster, losses - 4);
        run(&mut s.w, 1.0);
        assert_eq!(count(&s.w), start, "{key}: one loss short");
        kill_men(&mut s, caster, 1);
        run(&mut s.w, 12.0);
        assert_eq!(count(&s.w), start + 1, "{key}: the relief came");
    }
}

#[test]
fn live_m72_blitzes_and_order_227_change_the_income() {
    let Some(l) = live() else { return };
    let mp = |w: &SimWorld| w.players[0].resources.manpower;
    // A minute without any card.
    let plain = |key: &str| {
        let (mut s, _) = holding(&l, key);
        // Order 227 runs from 0 CP; the Blitz's own commander carries it too.
        if key == "order227" {
            s.w.players[0].active_retail_commander = None;
        }
        s.w.players[0].command_points = 0;
        let a = mp(&s.w);
        run(&mut s.w, 60.0);
        mp(&s.w) - a
    };
    let (mut s, slot) = holding(&l, "manpower_blitz");
    let before = s.w.players[0].resources.clone();
    cast(&mut s, slot, 0.0, 0.0);
    let paid = s.w.players[0].resources.clone();
    assert_eq!(
        (
            paid.manpower - before.manpower,
            before.munitions - paid.munitions,
            before.fuel - paid.fuel
        ),
        (500.0, 65.0, 40.0)
    );
    run(&mut s.w, 60.0);
    assert!(
        (mp(&s.w) - paid.manpower - (plain("manpower_blitz") - 40.0)).abs() < 1.0,
        "-40 a minute: {} against {}",
        mp(&s.w) - paid.manpower,
        plain("manpower_blitz")
    );
    // Three may run at once, no more.
    for n in 0..3 {
        s.w.players[0].doctrine_cooldowns.clear();
        cast(&mut s, slot, 0.0, 0.0);
        assert_eq!(s.w.m72.cards.running.len(), (n + 2).min(3));
    }

    let (mut s, _) = holding(&l, "order227");
    let a = mp(&s.w);
    run(&mut s.w, 60.0);
    let more = mp(&s.w) - a - plain("order227");
    assert!((45.0..=50.5).contains(&more), "+50 a minute, got {more}");
    let id = s.caster;
    s.w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
    assert!(!s.w.squads[&id].retreating, "not one step back");
}

#[test]
fn live_m72_a_heavy_tank_in_the_field_stops_its_card() {
    let Some(l) = live() else { return };
    let (mut s, slot) = holding(&l, "tiger_tank");
    let path = DoctrineAbility::by_key("tiger_tank").unwrap().rgd_path;
    let aim = (s.point.0, s.point.1);
    cast(&mut s, slot, aim.0, aim.1);
    run(&mut s.w, 10.0);
    let tiger =
        *s.w.squads
            .iter()
            .find(|(_, q)| q.retail_squad == "tiger_squad_mp")
            .expect("a Tiger")
            .0;
    let left = s.w.players[0].doctrine_cooldowns[path];
    run(&mut s.w, 10.0);
    assert_eq!(
        s.w.players[0].doctrine_cooldowns[path], left,
        "the recharge stands still"
    );
    s.w.squads.remove(&tiger);
    run(&mut s.w, 10.0);
    assert!(
        (left - s.w.players[0].doctrine_cooldowns[path] - 10.0).abs() < 0.3,
        "and runs on after it"
    );
    // An officer may not be called twice, recharged or not.
    let (mut s, slot) = holding(&l, "assault_field_officer");
    cast(&mut s, slot, aim.0, aim.1);
    run(&mut s.w, 10.0);
    s.w.players[0].doctrine_cooldowns.clear();
    let n = s.w.squads.len();
    cast(&mut s, slot, aim.0, aim.1);
    run(&mut s.w, 10.0);
    assert_eq!(s.w.squads.len(), n, "one officer at a time");
}

#[test]
fn live_m72_locked_supply_trucks_earn_their_point() {
    let Some(l) = live() else { return };
    for (key, stem) in [
        ("zis_6_supply_truck", "zis_6_supply_truck_mp"),
        ("supply_truck_lockdown", "opel_blitz_supply_squad"),
    ] {
        let earned = |lock: bool| {
            let (mut s, slot) = holding(&l, key);
            s.w.points[0].kind = PointKind::Fuel;
            let (px, pz) = s.point;
            cast(&mut s, slot, px, pz);
            run(&mut s.w, 10.0);
            let truck =
                *s.w.squads
                    .iter()
                    .find(|(_, q)| q.retail_squad == stem)
                    .unwrap_or_else(|| panic!("{stem}"))
                    .0;
            crate::abilities::execution_audit_tests::put(&mut s.w, truck, s.point.0 + 3.0, s.point.1, 0.0);
            if lock {
                let a =
                    s.w.squad_kit(&s.w.squads[&truck])
                        .and_then(|k| {
                            k.abilities
                                .iter()
                                .find(|a| a.stem == "supply_truck_lockdown_soviet_mp")
                        })
                        .cloned()
                        .expect("the lockdown button");
                s.w.execute_kit_ability(truck, &a, s.point, None, None);
            }
            let before = s.w.players[0].resources.fuel;
            run(&mut s.w, 65.0);
            s.w.players[0].resources.fuel - before
        };
        let more = earned(true) - earned(false);
        assert!(
            (6.0..=7.6).contains(&more),
            "{stem}: +7 fuel a minute, got {more}"
        );
    }
}

#[test]
fn live_m72_crates_hold_what_their_planes_dropped() {
    let Some(l) = live() else { return };
    // Weapons Crate: four SVT-40s for Conscripts.
    let (mut s, slot) = holding(&l, "weapon_crate_drop");
    let (x, z) = (s.w.squads[&s.caster].x, s.w.squads[&s.caster].z);
    assert_eq!(s.w.squads[&s.caster].retail_squad, "conscript_squad_mp");
    cast(&mut s, slot, x, z);
    run(&mut s.w, 16.0);
    let armed = [s.caster, s.friend]
        .iter()
        .filter(|id| s.w.squads[id].slot_weapons.iter().any(|g| g.carriers == 4))
        .count();
    assert_eq!(armed, 1, "one squad took the rifles");
    // Medical Supplies: wounds close and the aura steadies the men.
    let (mut s, slot) = holding(&l, "air_drop_medical_supplies");
    let (x, z) = (s.w.squads[&s.caster].x, s.w.squads[&s.caster].z);
    let hurt: f32 = s.w.squads[&s.caster].model_hps.iter().sum();
    cast(&mut s, slot, x + 6.0, z);
    run(&mut s.w, 14.0);
    assert!(
        s.w.squads[&s.caster].model_hps.iter().sum::<f32>() > hurt + 50.0,
        "27 health a man"
    );
    assert!(s.w.squads[&s.caster].vet_mods().received_accuracy_mult < 0.9);
}

#[test]
fn live_m72_forward_posts_serve_as_their_cards_say() {
    let Some(l) = live() else { return };
    // The Forward Supply Station mends and quickens vehicles, and reinforces.
    let (mut s, slot) = holding(&l, "forward_repair_station");
    let tank = s.friend_tank;
    let (x, z) = (s.w.squads[&tank].x + 8.0, s.w.squads[&tank].z - 8.0);
    assert!(!s.w.can_reinforce_at(0, x, z));
    let hurt: f32 = s.w.squads[&tank].model_hps.iter().sum();
    cast(&mut s, slot, x, z);
    run(&mut s.w, 20.0);
    assert!(s.w.can_reinforce_at(0, x, z));
    assert!(
        s.w.squads[&tank].model_hps.iter().sum::<f32>() > hurt,
        "repaired"
    );
    assert!(
        (s.w.squads[&tank].vet_mods().reload_mult - 0.85).abs() < 0.001,
        "reloads faster"
    );
    // The glider takes retreating squads in.
    let (mut s, slot) = holding(&l, "glider_headquarters");
    let (x, z) = (s.w.squads[&s.caster].x, s.w.squads[&s.caster].z + 4.0);
    cast(&mut s, slot, x, z);
    s.w.step();
    assert!(s.w.can_reinforce_at(0, x, z));
    assert_eq!(s.w.forward_assembly_retreat_points(0), vec![(x, z)]);
}

#[test]
fn live_m72_advanced_assembly_keeps_engineers() {
    let Some(l) = live() else { return };
    let (mut s, _) = holding(&l, "advanced_assembly");
    let (x, z) = (
        s.w.squads[&s.friend_tank].x + 8.0,
        s.w.squads[&s.friend_tank].z - 8.0,
    );
    s.w.m72_raise_post(0, "command_hq", x, z);
    let id = s.w.field_defenses.last().unwrap().id;
    s.w.retail_placed.get_mut(&id).unwrap().ebp = "brit_forward_hq_mp".into();
    s.w.players[0].command_points = 0;
    s.w.players[0].doctrine_unlocks.clear();
    let ask = [SimCommand::UpgradeBunker {
        defense_id: id,
        upgrade: BunkerUpgrade::Command,
    }];
    s.w.apply_commands(0, &ask);
    assert!(s.w.m72.cards.assemblies.is_empty(), "the card opens it");
    s.w.players[0].doctrine_unlocks.insert(
        DoctrineAbility::by_key("advanced_assembly")
            .unwrap()
            .rgd_path
            .into(),
    );
    let purse = s.w.players[0].resources.clone();
    s.w.apply_commands(0, &ask);
    assert_eq!(purse.manpower - s.w.players[0].resources.manpower, 100.0);
    assert_eq!(purse.munitions - s.w.players[0].resources.munitions, 45.0);
    assert!(
        !s.w.start_forward_assembly_upgrade(
            0,
            id,
            crate::base::forward_assembly::ForwardAssemblyUpgrade::MedicStation
        ),
        "one of the three"
    );
    let tank = s.friend_tank;
    let hurt: f32 = s.w.squads[&tank].model_hps.iter().sum();
    run(&mut s.w, 24.0);
    assert_eq!(
        s.w.squads[&tank].model_hps.iter().sum::<f32>(),
        hurt,
        "25 s of research"
    );
    run(&mut s.w, 16.0);
    assert!(
        s.w.squads[&tank].model_hps.iter().sum::<f32>() > hurt,
        "the engineers are at it"
    );
}

#[test]
fn live_m72_radio_intercept_names_new_enemy_squads() {
    let Some(l) = live() else { return };
    let (mut s, _) = holding(&l, "radio_intercept");
    run(&mut s.w, 2.0);
    let told = |w: &SimWorld| {
        w.tickers
            .iter()
            .filter(|t| t.text.starts_with("INTERCEPT"))
            .count()
    };
    assert_eq!(told(&s.w), 0, "nothing new yet");
    spawn(&mut s.w, &l, 1, "panzer_iv_squad_mp", 60.0, 60.0, 0.0).unwrap();
    s.w.step();
    assert_eq!(told(&s.w), 1);
    spawn(&mut s.w, &l, 0, "t_34_76_squad_mp", -60.0, -60.0, 0.0).unwrap();
    s.w.step();
    assert_eq!(told(&s.w), 1, "own squads are no news");
}

/// Elite Vehicle Crews (0 CP, always on): vehicles learn 15% faster, riflemen do not.
#[test]
fn live_m72_elite_vehicle_crews_learn_faster() {
    let Some(l) = live() else { return };
    let (mut s, _) = holding(&l, "elite_vehicle_crews");
    let tank = spawn(&mut s.w, &l, 0, "m4a3_sherman_squad_mp", -60.0, -60.0, 0.0).unwrap();
    let foot = spawn(&mut s.w, &l, 0, "riflemen_squad_mp", -50.0, -60.0, 0.0).unwrap();
    run(&mut s.w, 1.0);
    assert!(
        (s.w.squads[&tank].xp_gain_mult() - 1.15).abs() < 1e-3,
        "{}",
        s.w.squads[&tank].xp_gain_mult()
    );
    assert!((s.w.squads[&foot].xp_gain_mult() - 1.0).abs() < 1e-3);
}
