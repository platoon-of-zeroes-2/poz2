//! Milestone 72 Lane A: the five-army execution audit. Every gate here runs the thing it
//! names in a live [`SimWorld`] and reads the result off the world, never off a table:
//!
//! 1. every weapon of every playable squad finds a target, fires, hits and hurts it;
//! 2. every squad and building upgrade changes something once bought;
//! 3. every commander ability runs;
//! 4. every active ability runs, and the cover / suppression / movement / garrison / flank /
//!    veterancy matrix moves combat the way the archive says.
//!
//! The live tests return early when the install is not mounted. The `report_*` tests print
//! the whole tables:
//! `cargo test -p poz2-sim --lib report_m72 -- --ignored --nocapture`.
use crate::vehicles::vehicle_secondary_weapons::GunUnlock;
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use std::collections::{BTreeMap, BTreeSet};

// ---- the range ----------------------------------------------------------------------------

pub(crate) fn army_of(db: &ArmyStatsDb, stem: &str) -> Faction {
    db.squad_kits
        .get(stem)
        .and_then(|k| Faction::from_code(&k.faction))
        .unwrap_or(Faction::Soviet)
}

/// An enemy army for `army` on the other team.
pub(crate) fn foe_of(army: Faction) -> Faction {
    if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    }
}

/// The flat test map (256 m square, 2 m cells) with two rich players and no squads.
pub(crate) fn range_world(db: &ArmyStatsDb, army: Faction, seed: u64) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        db.clone(),
        &MatchSetup {
            seed,
            players: vec![(0, army), (1, foe_of(army))],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 900;
    }
    w.squads.clear();
    // Base guns would join the duel.
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    w
}

pub(crate) fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32, yaw: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = yaw;
    sq.turret_yaw = yaw;
    sq.desired_facing = None;
}

pub(crate) fn spawn(
    w: &mut SimWorld,
    l: &Live,
    pid: PlayerId,
    stem: &str,
    x: f32,
    z: f32,
    yaw: f32,
) -> Option<SquadId> {
    let bp = l.try_blueprint(stem)?;
    let id = w.spawn_blueprint(pid, bp)?;
    w.squads.get_mut(&id)?.retail_squad = stem.to_string();
    put(w, id, x, z, yaw);
    Some(id)
}

// ---- 1. weapons ---------------------------------------------------------------------------

/// What a gun shoots at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Infantry,
    LightVehicle,
    Medium,
    Heavy,
    Structure,
}

const MARKS: [Mark; 5] = [
    Mark::Infantry,
    Mark::LightVehicle,
    Mark::Medium,
    Mark::Heavy,
    Mark::Structure,
];

impl Mark {
    fn stem(self, foe: Faction) -> &'static str {
        let axis = matches!(foe, Faction::Wehrmacht | Faction::Okw);
        match (self, axis) {
            (Mark::Infantry, true) => "grenadier_squad_mp",
            (Mark::Infantry, false) => "conscript_squad_mp",
            (Mark::LightVehicle, true) => "scoutcar_sdkfz222_mp",
            (Mark::LightVehicle, false) => "m3a1_scout_car_squad_mp",
            (Mark::Medium, true) => "panzer_iv_squad_mp",
            (Mark::Medium, false) => "t_34_76_squad_mp",
            (Mark::Heavy, true) => "tiger_squad_mp",
            (Mark::Heavy, false) => "is-2_mp",
            (Mark::Structure, _) => "",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Tally {
    shots: u32,
    hits: u32,
    pens: u32,
}

/// One gun on one mark for `secs`: shots per weapon stem and the hit points it took off.
fn duel(
    l: &Live,
    stem: &str,
    mark: Mark,
    secs: u32,
    seed: u64,
) -> Option<(BTreeMap<String, Tally>, f32, Squad)> {
    fight(l, stem, mark, Side::Front, None, secs, seed).map(|f| (f.tally, f.lost, f.sq))
}

/// Where the mark stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Front,
    Behind,
    Right,
    Left,
}

/// What one gun did to one mark.
struct Fight {
    tally: BTreeMap<String, Tally>,
    /// Hit points taken off the mark.
    lost: f32,
    /// Lobbed rounds (mortars and howitzers make no shot event).
    lobbed: u32,
    sq: Squad,
}

/// `only` takes every gun but that secondary off the squad.
fn fight(
    l: &Live,
    stem: &str,
    mark: Mark,
    side: Side,
    only: Option<&str>,
    secs: u32,
    seed: u64,
) -> Option<Fight> {
    let army = army_of(&l.db, stem);
    let foe = foe_of(army);
    let mut w = range_world(&l.db, army, seed);
    let a = spawn(&mut w, l, 0, stem, 20.0, -20.0, 0.0)?;
    {
        // Eyes on the mark, free to shoot at anything, set up, with the engine running.
        let s = w.squads.get_mut(&a).unwrap();
        s.vision_radius = s.vision_radius.max(90.0);
        s.prioritize_vehicles = false;
        s.hold_fire = false;
        s.setup_progress = 1.0;
        s.facing_yaw = match side {
            Side::Front => 0.0,
            Side::Behind => std::f32::consts::PI,
            Side::Right => -std::f32::consts::FRAC_PI_2,
            Side::Left => std::f32::consts::FRAC_PI_2,
        };
        s.turret_yaw = s.facing_yaw;
        // A crew with the rank its guns ask for.
        let ranks = s.secondary_weapons.iter().filter_map(|g| match g.unlock {
            GunUnlock::Rank(r) => Some(r),
            _ => None,
        });
        if let Some(rank) = ranks.max() {
            crate::sandbox::set_veterancy(s, rank);
        }
        if let Some(gun) = only {
            s.secondary_weapons.retain(|g| g.weapon_stem == gun);
            s.slot_weapons.clear();
            s.weapon.damage = 0.0;
            s.weapon.aoe_radius = 0.0;
        }
    }
    let sq = w.squads[&a].clone();
    let rule = crate::squads::retail_roster_tables::fire_rule(&sq.retail_squad, &sq.weapon);
    // A howitzer that only fires barrages keeps its machine gun for what comes close.
    let min = if crate::squads::retail_roster_tables::primary_holds_auto_fire(sq.role, rule) {
        0.0
    } else {
        crate::squads::retail_roster_tables::primary_min_range(rule, &sq.weapon)
    };
    // Close enough for every gun aboard, outside the main gun's minimum range.
    let shortest = std::iter::once(sq.weapon.range_far)
        .chain(sq.slot_weapons.iter().map(|s| s.weapon.range_far))
        .chain(
            sq.secondary_weapons
                .iter()
                .filter(|s| s.is_stock())
                .map(|s| s.weapon.range_far),
        )
        .filter(|r| *r > 1.0)
        .fold(f32::INFINITY, f32::min);
    let d = (shortest * 0.6).min(25.0).max(min + 3.0);
    let (tz, mut building) = (-20.0 + d, None);
    let victim = if mark == Mark::Structure {
        // A finished enemy production building.
        w.buildings.retain(|b| b.team == sq.team);
        let mut b = w.buildings[0].clone();
        b.id = 9001;
        b.owner = 1;
        b.team = w.players[1].team;
        b.kind = BuildingKind::Barracks;
        b.x = 20.0;
        b.z = tz;
        b.hp = 1.0e6;
        b.max_hp = 1.0e6;
        w.buildings.push(b);
        building = Some(9001);
        None
    } else {
        let v = spawn(&mut w, l, 1, mark.stem(foe), 20.0, tz, std::f32::consts::PI)?;
        let s = w.squads.get_mut(&v).unwrap();
        s.hold_fire = true;
        Some(v)
    };
    let mut tally: BTreeMap<String, Tally> = BTreeMap::new();
    let mut lost = 0.0f32;
    let mut lobbed = BTreeSet::new();
    if let Some(b) = building {
        w.apply_commands(
            0,
            &[SimCommand::AttackBuilding {
                squad_id: a,
                building_id: b,
            }],
        );
    }
    for _ in 0..secs * SIM_TICK_HZ {
        if let Some(s) = victim.and_then(|v| w.squads.get_mut(&v)) {
            s.model_hps.iter_mut().for_each(|h| *h = 5000.0);
            s.current_model_hp = 5000.0;
            s.retreating = false;
            s.suppression = 0.0;
            s.hold_fire = true;
        }
        let before = w
            .buildings
            .iter()
            .find(|b| b.id == 9001)
            .map_or(0.0, |b| b.hp);
        let men = |w: &SimWorld| victim.and_then(|v| w.squads.get(&v)).map_or(0, |s| s.models);
        let stood = men(&w);
        w.step();
        // A sniper's round kills whoever it hits, however many hit points he has.
        lost += 5000.0 * stood.saturating_sub(men(&w)) as f32;
        if let Some(s) = victim.and_then(|v| w.squads.get(&v)) {
            lost += s
                .model_hps
                .iter()
                .map(|h| (5000.0 - h).max(0.0))
                .sum::<f32>();
        } else if let Some(b) = building.and_then(|id| w.buildings.iter().find(|b| b.id == id)) {
            lost += (before - b.hp).max(0.0);
        }
        lobbed.extend(
            w.grenades
                .iter()
                .filter(|g| g.owner_team == sq.team)
                .map(|g| g.id),
        );
        for s in w.last_shots.iter().filter(|s| s.team == sq.team) {
            let t = tally.entry(s.weapon_stem.as_str().to_string()).or_default();
            t.shots += 1;
            t.hits += u32::from(s.hit);
            t.pens += u32::from(s.penetrated);
        }
    }
    Some(Fight {
        tally,
        lost,
        lobbed: lobbed.len() as u32,
        sq,
    })
}

/// Every weapon `sq` fires on its own at spawn: the primary, carried slot weapons, stock
/// secondaries.
fn own_weapons(sq: &Squad) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if !crate::squads::retail_roster_tables::primary_holds_auto_fire(
        sq.role,
        crate::squads::retail_roster_tables::fire_rule(&sq.retail_squad, &sq.weapon),
    ) && sq.weapon.damage > 0.0
    {
        out.insert(sq.weapon.weapon_stem.clone());
    }
    out.extend(sq.slot_weapons.iter().map(|s| s.weapon.weapon_stem.clone()));
    out.extend(
        sq.secondary_weapons
            .iter()
            .filter(|s| s.is_stock() && s.unlock != GunUnlock::Never)
            .map(|s| s.weapon_stem.clone()),
    );
    out
}

#[test]
#[ignore = "prints the whole weapon table"]
fn report_m72_weapons() {
    let Some(l) = live() else { return };
    let only = std::env::var("M72_ONLY").unwrap_or_default();
    let mut stems: Vec<String> =
        l.db.squad_kits
            .keys()
            .filter(|k| k.contains(&only))
            .cloned()
            .collect();
    stems.sort();
    for stem in stems {
        for mark in MARKS {
            let Some((tally, lost, sq)) = duel(&l, &stem, mark, 30, 72) else {
                println!("{stem:<50} NO SPAWN");
                break;
            };
            let row: Vec<String> = tally
                .iter()
                .map(|(k, t)| {
                    format!(
                        "{}:{}/{}/{}",
                        if k.is_empty() { "<none>" } else { k },
                        t.shots,
                        t.hits,
                        t.pens
                    )
                })
                .collect();
            let silent: Vec<String> = own_weapons(&sq)
                .into_iter()
                .filter(|w| !tally.contains_key(w))
                .collect();
            println!(
                "{stem:<46} {mark:?} dmg={lost:.0} {} {}",
                row.join(" "),
                if silent.is_empty() {
                    String::new()
                } else {
                    format!("SILENT {silent:?}")
                }
            );
        }
    }
}

/// Squads whose retail guns never pick a target from the factory: transports, the Dodge
/// before its .50 cal is bought, the glider, the Goliath (it detonates) and the launchers and
/// guns that only fire barrages. `live_m72_every_shell_and_grenade_hurts` proves the last.
const UNARMED: &[&str] = &[
    "brit_land_mattress_launcher_squad_mp",
    "dodge_wc51_50cal_squad_mp",
    "dodge_wc51_ambulance_squad_mp",
    "glider_commandos_only_mp",
    "goliath_mp",
    "katyusha_bm-13n_squad_mp",
    "opel_blitz_squad_mp",
    "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
    "sexton_spg_squad_mp",
    // Its close-defence grenades answer to an ability alone.
    "sturmtiger_squad_mp",
    "sws_halftrack_squad_mp",
    "zis_6_supply_truck_mp",
];

/// Why some gun of `stem` is dead: every weapon it carries from the factory must fire, hit
/// and take health off a mark it is meant for.
fn gun_fault(l: &Live, stem: &str) -> Option<String> {
    let mut want: Option<BTreeSet<String>> = None;
    let mut hurt: BTreeSet<Mark> = BTreeSet::new();
    let mut seen: BTreeMap<String, Tally> = BTreeMap::new();
    let mut lobbed = 0;
    // Hull guns, rear mounts and fixed casemates each have their own arc.
    let sides = [Side::Front, Side::Behind, Side::Right, Side::Left];
    let runs = MARKS
        .into_iter()
        .map(|m| (m, Side::Front))
        .chain(sides[1..].iter().map(|s| (Mark::Infantry, *s)));
    for (mark, side) in runs {
        let Some(f) = fight(l, stem, mark, side, None, 30, 72) else {
            return Some("no spawn".into());
        };
        let want = want.get_or_insert_with(|| own_weapons(&f.sq));
        if f.lost > 0.0 {
            hurt.insert(mark);
        }
        lobbed += f.lobbed;
        for (k, t) in f.tally {
            let s = seen.entry(k).or_default();
            s.shots += t.shots;
            s.hits += t.hits;
            s.pens += t.pens;
        }
        let quiet = want
            .iter()
            .any(|w| seen.get(w).is_none_or(|t| t.hits == 0 || t.pens == 0));
        if !quiet && hurt.len() > 1 {
            return None;
        }
    }
    let want = want.unwrap_or_default();
    // A close-defence grenade has no accuracy of its own (retail 0): it lands beside the men
    // and its blast does the work, so it counts when it alone hurts them.
    let blast = |gun: &str| {
        seen.get(gun).is_some_and(|t| t.shots > 0)
            && fight(l, stem, Mark::Infantry, Side::Front, Some(gun), 30, 72)
                .is_some_and(|f| f.lost > 0.0)
    };
    let dead: Vec<String> = want
        .iter()
        .filter(|w| seen.get(*w).is_none_or(|t| t.hits == 0 || t.pens == 0) && !blast(w))
        .map(|w| format!("{w} {:?}", seen.get(w).cloned().unwrap_or_default()))
        .collect();
    if (dead.is_empty() || (lobbed > 0 && dead.len() == 1)) && !hurt.is_empty() {
        return None;
    }
    if want.is_empty() && UNARMED.contains(&stem) {
        return None;
    }
    Some(format!(
        "dead {dead:?}, hurt {hurt:?}, lobbed {lobbed}, carries {want:?}"
    ))
}

/// Every gun of every playable squad, secondary mounts included, finds a target, fires, hits
/// and hurts it.
#[test]
fn live_m72_every_weapon_fires_and_hurts() {
    let Some(l) = live() else { return };
    let mut stems: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    stems.sort();
    assert!(stems.len() >= 170);
    let faults: Vec<String> =
        crate::commanders::commander_cards_tests::each(&stems, |s| gun_fault(&l, s).map(|f| format!("{s}: {f}")))
            .into_iter()
            .flatten()
            .collect();
    assert!(
        faults.is_empty(),
        "{} of {}:\n{}",
        faults.len(),
        stems.len(),
        faults.join("\n")
    );
}

#[test]
#[ignore = "prints every squad's role and guns"]
fn report_m72_roster() {
    let Some(l) = live() else { return };
    let mut stems: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    stems.sort();
    for stem in stems {
        let army = army_of(&l.db, &stem);
        let mut w = range_world(&l.db, army, 1);
        let Some(id) = spawn(&mut w, &l, 0, &stem, 20.0, -20.0, 0.0) else {
            println!("{stem} NO SPAWN");
            continue;
        };
        let s = &w.squads[&id];
        let path = l.sbps.get(&stem).cloned().unwrap_or_default();
        println!(
            "{stem}|{:?}|{}|models {}|hp {}|armor {}/{}|{}|aoe {}|pen {}|dmg {}|sec {:?}|slot {:?}",
            s.role,
            path.split('/').nth(3).unwrap_or(""),
            s.models,
            s.hp_per_model,
            s.armor_front,
            s.armor_rear,
            s.weapon.weapon_stem,
            s.weapon.aoe_radius,
            s.weapon.pen_near,
            s.weapon.damage,
            s.secondary_weapons
                .iter()
                .map(|x| format!(
                    "{}:{:?}:hp{}:{}aoe{}",
                    x.weapon_stem,
                    x.mount,
                    x.hardpoint,
                    if x.is_stock() { "" } else { "UPG " },
                    x.weapon.aoe_radius
                ))
                .collect::<Vec<_>>(),
            s.slot_weapons
                .iter()
                .map(|x| format!("{}x{}", x.weapon.weapon_stem, x.carriers))
                .collect::<Vec<_>>(),
        );
    }
}

// ---- 2. upgrades --------------------------------------------------------------------------

/// Player 0 gets a finished building of `kind`, far from the action.
pub(crate) fn raise(w: &mut SimWorld, kind: BuildingKind) {
    let mut b = w.buildings[0].clone();
    b.id = 9000 + w.buildings.len() as u32;
    (b.owner, b.team, b.kind) = (0, 0, kind);
    (b.x, b.z, b.build_progress) = (-100.0, -100.0, 1.0);
    w.buildings.push(b);
}

/// Give player 0 every tech, and every retail upgrade a gate list names.
pub(crate) fn grant(w: &mut SimWorld, sq_id: SquadId, gates: &[String]) {
    let army = w.players[0].faction;
    w.players[0].building_techs.extend(
        BuildingTech::ALL
            .iter()
            .copied()
            .filter(|t| t.faction() == army),
    );
    w.players[0].faction_techs.extend(
        FactionTech::ALL
            .iter()
            .copied()
            .filter(|t| t.faction() == army),
    );
    w.players[0].unlocked_molotov = true;
    w.players[0].unlocked_weapon_racks = true;
    w.players[0].unlocked_medics = true;
    // A commander's package asks for its command points beside its unlock.
    w.players[0].command_points = w.players[0].command_points.max(20);
    for g in gates
        .iter()
        .flat_map(|g| g.strip_prefix("any:").unwrap_or(g).split('|'))
    {
        if let Some(up) = g.strip_prefix("player:") {
            w.players[0]
                .doctrine_unlocks
                .insert(format!("attrib/upgrade/test/{up}.rgd"));
        } else if let Some(up) = g.strip_prefix("squad:") {
            w.m23
                .squads
                .entry(sq_id)
                .or_default()
                .installed_kit_upgrades
                .insert(up.to_string());
            if let Some(sq) = w.squads.get_mut(&sq_id) {
                sq.installed_upgrades.push(up.to_string());
            }
        } else if let Some(kind) = g
            .strip_prefix("structure:")
            .and_then(crate::behavioral_parity::retail_structure_kind)
        {
            raise(w, kind);
        } else if let Some(item) = g.strip_prefix("slot:") {
            // The package that hands the item out.
            let package = w
                .squads
                .get(&sq_id)
                .and_then(|s| w.squad_kit(s))
                .and_then(|k| {
                    k.upgrades
                        .iter()
                        .find(|u| u.grants_slot_items.iter().any(|i| i == item))
                        .cloned()
                });
            if let Some(u) = package {
                w.install_kit_upgrade(sq_id, &u);
            }
        }
    }
}

/// Everything a player or a shot can tell about a squad, as `field -> value`.
pub(crate) fn traits(w: &SimWorld, id: SquadId) -> BTreeMap<&'static str, String> {
    let s = &w.squads[&id];
    let v = s.vet_mods();
    let mut out = BTreeMap::new();
    let mut put = |k, x: String| {
        out.insert(k, x);
    };
    put("soldiers", format!("{}/{}", s.models, s.max_models));
    put("hp", format!("{:.1}", s.hp_per_model));
    put(
        "armor",
        format!("{:.2}/{:.2}", v.armor(s.armor_front), v.armor(s.armor_rear)),
    );
    put("speed", format!("{:.2}", s.speed));
    put("turn", format!("{:.3}", s.rotation_rate_rad));
    put(
        "accel",
        format!("{:.2}/{:.2}", s.acceleration, s.deceleration),
    );
    put("sight", format!("{:.1}", s.vision_radius));
    put(
        "target",
        format!(
            "{:.3}",
            s.target_size * v.received_accuracy_mult * v.received_damage_mult
        ),
    );
    put(
        "gun",
        format!(
            "{} {:.1} {:.1}",
            s.weapon.weapon_stem, s.weapon.damage, s.weapon.range_far
        ),
    );
    put(
        "slots",
        s.slot_weapons
            .iter()
            .map(|x| format!("{}x{}", x.weapon.weapon_stem, x.carriers))
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "mounts",
        s.secondary_weapons
            .iter()
            .filter(|x| s.secondary_fitted(x))
            .map(|x| x.weapon_stem.clone())
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "shot",
        format!(
            "acc{:.3} cd{:.3} rl{:.3} pen{:.3} dmg{:.3}+{:.0}",
            v.accuracy_mult,
            v.cooldown_mult,
            v.reload_mult,
            v.penetration_mult,
            v.damage_mult,
            v.damage_add
        ),
    );
    put(
        "squad",
        format!(
            "cap{:.2}/{:.2} mp{:.2} xp{:.2} camo{:.0}",
            v.capture_rate_mult,
            v.capture_revert_rate_mult,
            v.squad_cost_mp_mult,
            s.xp_gain_mult(),
            crate::visibility::camouflage::squad_camo_detection_radius(s)
        ),
    );
    put("sweeper", s.has_minesweeper.to_string());
    put("flame", s.has_flamethrower.to_string());
    put("camo", format!("{} {:?}", s.vehicle_camo, s.squad_upgrades));
    put(
        "abilities",
        w.squad_retail_abilities(id)
            .iter()
            .filter(|a| {
                !matches!(
                    a.locked_reason,
                    Some(AbilityLockReason::Tech | AbilityLockReason::Commander)
                )
            })
            .map(|a| format!("{}@{:.0}", a.spec.stem, a.spec.cost_mun))
            .collect::<Vec<_>>()
            .join(" "),
    );
    out
}

/// Buy upgrade `u` on a squad `stem` and let it finish: what changed against a twin squad
/// that did not buy it, or why it would not start.
fn buy_upgrade(
    l: &Live,
    stem: &str,
    u: &RetailSquadUpgradeSpec,
    cover: bool,
    left: Option<u32>,
) -> Result<Vec<String>, String> {
    let army = army_of(&l.db, stem);
    let mut w = range_world(&l.db, army, 7);
    let (hx, hz) = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .map(|b| (b.x, b.z))
        .unwrap();
    let toward = if hz > 0.0 { -1.0 } else { 1.0 };
    let a = spawn(&mut w, l, 0, stem, hx + 12.0, hz + 16.0 * toward, 0.0).ok_or("no spawn")?;
    let b = spawn(&mut w, l, 0, stem, hx - 12.0, hz + 16.0 * toward, 0.0).ok_or("no spawn")?;
    let gates: Vec<String> = u.gates.iter().chain(&u.display_gates).cloned().collect();
    for id in [a, b] {
        grant(&mut w, id, &gates);
        let s = w.squads.get_mut(&id).unwrap();
        s.vet_level = s.vet_level.max(u.vet_required);
        // After a firefight: `left` of this package's weapons are still in the squad's hands.
        if let Some(left) = left {
            let _scope = crate::combat::live_slot_weapons::LiveSlotWeaponScope::enter(l.db.live_slot_weapons.clone());
            s.slot_weapons.clear();
            s.weapon_slots_used = left as u8;
            if left > 0 {
                push_slot_weapon(s, &u.weapon_stem, left, None, None);
            }
        }
    }
    if cover {
        std::sync::Arc::make_mut(&mut w.map)
            .cover
            .cells
            .iter_mut()
            .for_each(|c| *c = 2);
    }
    let mun = w.players[0].resources.munitions;
    let cash = w.players[0].resources.manpower + mun + w.players[0].resources.fuel;
    w.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: a,
            upgrade_stem: u.stem.clone(),
        }],
    );
    let paid = cash
        - (w.players[0].resources.manpower
            + w.players[0].resources.munitions
            + w.players[0].resources.fuel);
    let cost = u.cost_mp + u.cost_mun + u.cost_fuel;
    if paid + 0.01 < cost
        || (cost == 0.0
            && w.squad_retail_upgrades(a)
                .iter()
                .all(|v| v.spec.stem != u.stem || !(v.installed || v.in_progress)))
    {
        let why = w
            .squad_retail_upgrades(a)
            .into_iter()
            .find(|v| v.spec.stem == u.stem)
            .map(|v| v.locked_reason);
        return Err(format!("refused: {why:?}"));
    }
    if (paid - cost).abs() > 1.0 {
        return Err(format!("took {paid} of {cost}"));
    }
    for _ in 0..((u.time_secs + 12.0) * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
    if !w.squads.contains_key(&a) {
        return Err("squad gone".into());
    }
    let (after, twin) = (traits(&w, a), traits(&w, b));
    Ok(after
        .iter()
        .filter(|(k, v)| twin[*k] != **v)
        .map(|(k, v)| format!("{k}: {} -> {v}", twin[k]))
        .collect())
}

/// [`buy_upgrade`] on a fresh squad, else on one that lost some or all of the package's
/// weapons (the single-weapon rebuys are on the card only then).
fn buy_any(l: &Live, stem: &str, u: &RetailSquadUpgradeSpec) -> Result<Vec<String>, String> {
    [None, Some(1), Some(0)]
        .into_iter()
        .map(|left| buy_upgrade(l, stem, u, false, left))
        .reduce(|a, b| if a.is_ok() { a } else { b })
        .unwrap()
}

/// `(squad, upgrade)` of every kit upgrade, by squad stem.
fn every_upgrade(l: &Live) -> Vec<(String, RetailSquadUpgradeSpec)> {
    let mut out: Vec<(String, RetailSquadUpgradeSpec)> =
        l.db.squad_kits
            .iter()
            .flat_map(|(k, kit)| kit.upgrades.iter().map(move |u| (k.clone(), u.clone())))
            .collect();
    out.sort_by(|a, b| (&a.0, &a.1.stem).cmp(&(&b.0, &b.1.stem)));
    out
}

#[test]
#[ignore = "prints every squad upgrade's delta"]
fn report_m72_upgrades() {
    let Some(l) = live() else { return };
    let only = std::env::var("M72_ONLY").unwrap_or_default();
    let (mut n, mut dead, mut refused) = (0, 0, 0);
    for (stem, u) in every_upgrade(&l) {
        if !format!("{stem} {}", u.stem).contains(&only) {
            continue;
        }
        n += 1;
        let r = buy_any(&l, &stem, &u);
        match r {
            Ok(d) if d.is_empty() => {
                dead += 1;
                println!(
                    "DEAD {stem} {} [{}] {:?}",
                    u.stem, u.display_name, u.effects
                );
            }
            Ok(d) => println!(
                "ok   {stem} {} [{}]\n       {}",
                u.stem,
                u.display_name,
                d.join("\n       ")
            ),
            Err(e) => {
                refused += 1;
                println!(
                    "FAIL {stem} {} [{}] {e} gates {:?} forbid {:?}",
                    u.stem, u.display_name, u.gates, u.forbidden
                );
            }
        }
    }
    println!("{n} upgrades, {dead} dead, {refused} refused");
}

/// Every squad and vehicle package of the five armies, bought and finished, changes the
/// squad that bought it and costs its price.
#[test]
fn live_m72_every_squad_upgrade_takes_effect() {
    let Some(l) = live() else { return };
    let all = every_upgrade(&l);
    assert!(all.len() >= 152, "{} upgrades", all.len());
    let faults: Vec<String> =
        crate::commanders::commander_cards_tests::each(&all, |(stem, u)| match buy_any(&l, stem, u) {
            Ok(d) if d.is_empty() => Some(format!("{stem} {}: nothing changed", u.stem)),
            Ok(_) => None,
            Err(e) => Some(format!("{stem} {}: {e}", u.stem)),
        })
        .into_iter()
        .flatten()
        // Its card is the Wehrmacht's; no OKW commander can ever open it.
        .filter(|f| !f.starts_with("jaeger_light_infantry_recon_squad_mp light_infantry_package"))
        .collect();
    assert!(
        faults.is_empty(),
        "{} of {}:\n{}",
        faults.len(),
        all.len(),
        faults.join("\n")
    );
}
