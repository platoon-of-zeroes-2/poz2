//! Milestone 72: the base. Every research of every headquarters, every commander squad
//! package and every bunker and Forward Assembly upgrade is bought in a live [`SimWorld`]
//! beside a twin that buys nothing; what differs is what the player paid for. The Centaur,
//! the trucks' Goliaths and the British post prices are read off the archive here too.
use poz2_map::portable_math::PortableMath;
use crate::commanders::commander_cards_tests::num;
use crate::abilities::execution_audit_tests::{army_of, put, range_world, spawn, traits};
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use std::collections::BTreeSet;

const ROLES: [SquadRole; 13] = [
    SquadRole::LineInfantry,
    SquadRole::Pioneer,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).ceil() as u32 {
        w.step();
    }
}

fn raise(w: &mut SimWorld, kind: BuildingKind, x: f32, z: f32) {
    let id = w.next_building_id;
    w.next_building_id += 1;
    let mut b = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    (b.id, b.kind, b.x, b.z) = (id, kind, x, z);
    b.hp = building_max_hp(kind);
    b.max_hp = b.hp;
    b.build_progress = 1.0;
    b.production_queue.clear();
    w.buildings.push(b);
}

/// A base of `army` holding one of every squad the army fields, hurt and out of combat, next
/// to the building (if any) that researches `tech`.
fn base(l: &Live, tech: BuildingTech) -> (SimWorld, Vec<(String, SquadId)>) {
    let army = tech.faction();
    let mut w = range_world(&l.db, army, 3);
    let (x, z) = (0.0, 0.0);
    w.buildings.retain(|b| b.kind == BuildingKind::Hq);
    if tech.owner_building() != BuildingKind::Hq {
        raise(&mut w, tech.owner_building(), x, z);
    }
    if tech == BuildingTech::OkwRetreatPoint {
        raise(&mut w, BuildingKind::SupportDepot, 40.0, 0.0);
    }
    // A post that stands was researched.
    w.players[0].unlocked_platoon_post |=
        army == Faction::British && tech.owner_building() != BuildingKind::Hq;
    w.players[0].unlocked_company_post |=
        army == Faction::British && tech.owner_building() == BuildingKind::MotorPool;
    let mut pre = tech.prerequisite();
    while let Some(p) = pre {
        w.players[0].building_techs.insert(p);
        w.players[0].unlocked_platoon_post |= p == BuildingTech::BritishPlatoonPost;
        w.players[0].unlocked_company_post |= p == BuildingTech::BritishCompanyPost;
        if p == BuildingTech::BritishPlatoonPost && tech.owner_building() != BuildingKind::Barracks
        {
            raise(&mut w, BuildingKind::Barracks, -30.0, 0.0);
        }
        if let Some(f) = p.as_faction_tech() {
            w.players[0].faction_techs.insert(f);
        }
        pre = p.prerequisite();
    }
    if tech == BuildingTech::UsfActivateBattalion {
        w.players[0].building_techs.extend([
            BuildingTech::UsfActivatePlatoon,
            BuildingTech::UsfActivateCompany,
        ]);
        raise(&mut w, BuildingKind::Barracks, -20.0, 0.0);
        raise(&mut w, BuildingKind::SupportDepot, -40.0, 0.0);
    }
    let mut squads = Vec::new();
    let mut stems: Vec<&String> =
        l.db.squad_kits
            .keys()
            .filter(|s| army_of(&l.db, s) == army)
            .collect();
    stems.sort();
    let centre = w
        .buildings
        .iter()
        .find(|b| b.kind == tech.owner_building())
        .map_or((x, z), |b| (b.x, b.z));
    for (i, stem) in stems.into_iter().enumerate() {
        let a = i as f32 * 0.7;
        let Some(id) = spawn(
            &mut w,
            l,
            0,
            stem,
            centre.0 + 14.0 * a.psin(),
            centre.1 + 14.0 * a.pcos(),
            0.0,
        ) else {
            continue;
        };
        let s = w.squads.get_mut(&id).unwrap();
        s.model_hps.iter_mut().for_each(|h| *h *= 0.5);
        s.current_model_hp = *s.model_hps.last().unwrap();
        squads.push((stem.clone(), id));
    }
    (w, squads)
}

/// Everything a player can build, train, buy and use, and how every squad is doing.
fn menu(w: &SimWorld, squads: &[(String, SquadId)]) -> BTreeSet<String> {
    use BuildingKind as B;
    let army = w.players[0].faction;
    let mut out = BTreeSet::new();
    for kind in [B::Barracks, B::SupportDepot, B::MotorPool, B::TankDepot] {
        if w.building_unlocked(0, kind) {
            out.insert(format!("may build {kind:?}"));
        }
        if w.has_building(0, kind) {
            out.insert(format!("has {kind:?}"));
        }
        for u in building_roster(army, kind)
            .into_iter()
            .chain(building_roster(army, B::Hq))
        {
            if w.roster_unit_unlocked(0, u) {
                out.insert(format!("trains {}", u.sbps));
            }
        }
    }
    for role in ROLES {
        if w.role_unlocked(0, role) {
            out.insert(format!("trains a {role:?}"));
        }
    }
    for u in crate::base::british_company_tanks::BRITISH_SPEC_ROSTER
        .iter()
        .filter(|u| w.roster_unit_unlocked(0, u))
    {
        out.insert(format!("trains {}", u.sbps));
    }
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    if w.retreat_destination(0, 5.0, 5.0) != (hx, hz) {
        out.insert("a retreat point".into());
    }
    out.insert(format!(
        "{} squads",
        w.squads.values().filter(|s| s.owner == 0).count()
    ));
    for (stem, id) in squads {
        let Some(s) = w.squads.get(id) else { continue };
        for (k, v) in traits(w, *id)
            .into_iter()
            .filter(|(k, _)| *k != "abilities")
        {
            out.insert(format!("{stem} {k}: {v}"));
        }
        out.insert(format!("{stem} health {:.0}", s.total_hp()));
        out.insert(format!(
            "{stem} reinforces for {:?}",
            w.reinforce_cost_and_time(army, *id)
        ));
        let spent = Some(AbilityLockReason::Cooldown);
        out.extend(
            w.squad_retail_abilities(*id)
                .into_iter()
                .filter(|a| a.locked_reason.is_none() || a.locked_reason == spent)
                .map(|a| format!("{stem} may use {}", a.spec.stem)),
        );
        out.extend(
            w.squad_retail_upgrades(*id)
                .into_iter()
                .filter(|u| u.locked_reason.is_none())
                .map(|u| format!("{stem} may buy {}", u.spec.stem)),
        );
        out.insert(format!("{stem} earns x{:.2}", s.bulletin_mods.experience));
        out.extend(
            w.squad_available_upgrades(*id)
                .into_iter()
                .map(|u| format!("{stem} may take {u:?}")),
        );
        out.extend(
            w.commander_unlocked_squad_upgrades(0, *id)
                .into_iter()
                .map(|u| format!("{stem} may take {u:?}")),
        );
        out.extend(
            w.squad_retail_constructions(*id)
                .into_iter()
                .filter(|c| c.unlocked)
                .map(|c| format!("{stem} may build {}", c.spec.ebp)),
        );
    }
    out
}

/// Research `tech` and list what came of it.
fn research(l: &Live, tech: BuildingTech) -> Result<Vec<String>, String> {
    let (mut w, squads) = base(l, tech);
    let (mut twin, _) = base(l, tech);
    let purse = w.players[0].resources.clone();
    if !w.can_research_building_tech(0, tech) {
        return Err("not on offer".into());
    }
    w.apply_commands(0, &[SimCommand::ResearchBuildingTech { tech }]);
    let paid = (
        purse.manpower - w.players[0].resources.manpower,
        purse.munitions - w.players[0].resources.munitions,
        purse.fuel - w.players[0].resources.fuel,
    );
    if paid != tech.cost() {
        return Err(format!("paid {paid:?}, costs {:?}", tech.cost()));
    }
    steps(&mut w, tech.research_secs() - 0.5);
    if w.has_building_tech(0, tech) {
        return Err("done early".into());
    }
    steps(&mut w, 8.0);
    steps(&mut twin, tech.research_secs() - 0.5);
    steps(&mut twin, 8.0);
    if !w.has_building_tech(0, tech) {
        return Err("never finished".into());
    }
    Ok(menu(&w, &squads)
        .difference(&menu(&twin, &squads))
        .cloned()
        .collect())
}

#[test]
#[ignore = "prints what every base research opens"]
fn report_m72_base_research() {
    let Some(l) = live() else { return };
    for tech in BuildingTech::ALL {
        match research(&l, tech) {
            Ok(d) => println!(
                "{tech:?}: {} changes\n    {}",
                d.len(),
                d.iter()
                    .take(14)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n    ")
            ),
            Err(e) => println!("{tech:?}: FAIL {e}"),
        }
    }
}

/// Every one of the 27 headquarters researches takes its price and its time and opens or
/// changes something a player can use.
#[test]
fn live_m72_every_base_research_takes_effect() {
    let Some(l) = live() else { return };
    let faults: Vec<String> =
        crate::commanders::commander_cards_tests::each(&BuildingTech::ALL, |&tech| match research(&l, tech) {
            Ok(d) if d.is_empty() => Some(format!("{tech:?} changes nothing")),
            Ok(_) => None,
            Err(e) => Some(format!("{tech:?}: {e}")),
        })
        .into_iter()
        .flatten()
        .collect();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// A world of `army` that owns every card and every research.
fn owns_all(l: &Live, army: Faction) -> SimWorld {
    let mut w = range_world(&l.db, army, 5);
    w.buildings.retain(|b| b.kind == BuildingKind::Hq);
    let p = &mut w.players[0];
    p.building_techs.extend(
        BuildingTech::ALL
            .iter()
            .copied()
            .filter(|t| t.faction() == army),
    );
    p.faction_techs.extend(
        FactionTech::ALL
            .iter()
            .copied()
            .filter(|t| t.faction() == army),
    );
    p.doctrine_unlocks.extend(
        crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
            .iter()
            .map(|r| r.rgd_path.to_string()),
    );
    w
}

/// Every commander package a squad can be sold is paid for, fitted and changes the squad.
#[test]
fn live_m72_every_commander_squad_package_takes_effect() {
    let Some(l) = live() else { return };
    let mut stems: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    stems.sort();
    let mut faults = Vec::new();
    for up in CommanderSquadUpgrade::ALL {
        let mut sold = 0;
        for stem in &stems {
            let buy = |go: bool| -> Option<std::collections::BTreeMap<&'static str, String>> {
                let mut w = owns_all(&l, army_of(&l.db, stem));
                let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
                let toward = if hz > 0.0 { -1.0 } else { 1.0 };
                let id = spawn(&mut w, &l, 0, stem, hx + 8.0, hz + 14.0 * toward, 0.0)?;
                if !w.commander_unlocked_squad_upgrades(0, id).contains(&up) {
                    return None;
                }
                if go {
                    w.apply_commands(
                        0,
                        &[SimCommand::UpgradeSquadCommander {
                            squad_id: id,
                            upgrade: up,
                        }],
                    );
                }
                steps(&mut w, up.install_secs() + 12.0);
                let mut t = traits(&w, id);
                t.insert(
                    "mends",
                    format!("{:?}", w.squads[&id].commander_upgrades.contains(&up)),
                );
                Some(t)
            };
            let (Some(with), Some(without)) = (buy(true), buy(false)) else {
                continue;
            };
            sold += 1;
            let changed: Vec<&&str> = with
                .iter()
                .filter(|(k, v)| **k != "mends" && without.get(**k) != Some(*v))
                .map(|(k, _)| k)
                .collect();
            if with["mends"] != "true" {
                faults.push(format!("{up:?} on {stem} never fitted"));
            } else if changed.is_empty() {
                faults.push(format!("{up:?} on {stem} changes nothing"));
            }
        }
        if sold == 0 {
            faults.push(format!("{up:?} is sold to nobody"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The three upgrades of a field bunker cost 60 munitions and 20 s each and do their work:
/// the MG hurts what comes near, the medics heal, the command post reinforces.
#[test]
fn live_m72_every_bunker_upgrade_takes_effect() {
    let Some(l) = live() else { return };
    for upgrade in [
        BunkerUpgrade::Mg,
        BunkerUpgrade::Medic,
        BunkerUpgrade::Command,
    ] {
        let mut w = range_world(&l.db, Faction::Wehrmacht, 9);
        let team = w.players[0].team;
        w.kit_place_defense(0, team, FieldDefenseKind::Bunker, (20.0, -20.0));
        let id = w.field_defenses.last().unwrap().id;
        let friend = spawn(&mut w, &l, 0, "grenadier_squad_mp", 20.0, -26.0, 0.0).unwrap();
        let foe = spawn(
            &mut w,
            &l,
            1,
            "conscript_squad_mp",
            20.0,
            0.0,
            std::f32::consts::PI,
        )
        .unwrap();
        for s in w.squads.values_mut() {
            s.hold_fire = true;
            s.model_hps.iter_mut().for_each(|h| *h *= 0.5);
            s.current_model_hp = *s.model_hps.last().unwrap();
        }
        let hp = |w: &SimWorld, id| w.squads.get(&id).map_or(0.0, Squad::total_hp);
        let (was_friend, was_foe) = (hp(&w, friend), hp(&w, foe));
        let purse = w.players[0].resources.munitions;
        w.apply_commands(
            0,
            &[SimCommand::UpgradeBunker {
                defense_id: id,
                upgrade,
            }],
        );
        assert_eq!(
            purse - w.players[0].resources.munitions,
            60.0,
            "{upgrade:?}"
        );
        steps(&mut w, 19.0);
        assert!(!w.bunker_upgrade_status(id).done, "{upgrade:?} takes 20 s");
        assert_eq!(
            (hp(&w, friend), hp(&w, foe)),
            (was_friend, was_foe),
            "nothing before it is ready"
        );
        assert!(!w.can_reinforce_at(0, 20.0, -26.0));
        steps(&mut w, 12.0);
        assert_eq!(
            hp(&w, foe) < was_foe,
            upgrade == BunkerUpgrade::Mg,
            "{upgrade:?} fires"
        );
        assert_eq!(
            hp(&w, friend) > was_friend,
            upgrade == BunkerUpgrade::Medic,
            "{upgrade:?} heals"
        );
        assert_eq!(
            w.can_reinforce_at(0, 20.0, -26.0),
            upgrade == BunkerUpgrade::Command,
            "{upgrade:?} reinforces"
        );
    }
}

/// The British posts cost what the research on the HQ card costs (180 / 30, 280 / 115). The
/// 360 / 115 and 0 / 0 in the archive stand in `cost_ext` of the pads those posts rise on,
/// which nobody buys.
#[test]
fn live_m72_british_posts_cost_what_their_research_costs() {
    let Some(l) = live() else { return };
    let upgrades = crate::commanders::commander_cards_tests::Files::under(&l, "attrib/upgrade/british/");
    let ebps = crate::commanders::commander_cards_tests::Files::under(&l, "attrib/ebps/races/british/");
    for (tech, stem, mp, fuel, secs) in [
        (
            BuildingTech::BritishPlatoonPost,
            "tech_structure_1_mp",
            180.0,
            30.0,
            17.5,
        ),
        (
            BuildingTech::BritishCompanyPost,
            "tech_structure_2_mp",
            280.0,
            115.0,
            45.0,
        ),
    ] {
        let root = l.rgd(upgrades.get(stem, "british").unwrap()).root;
        let at = |leaf: &[&str]| num(&root, &[&["upgrade_bag", "time_cost"], leaf].concat());
        assert_eq!(
            (
                at(&["cost", "manpower"]),
                at(&["cost", "fuel"]),
                at(&["time_seconds"])
            ),
            (mp, fuel, secs),
            "{stem}"
        );
        assert_eq!(
            (tech.cost(), tech.research_secs()),
            ((mp, 0.0, fuel), secs),
            "{tech:?}"
        );
    }
    // The HQ's card lists the research, and no engineer's menu lists the buildings.
    for c in l.db.retail_constructions.iter() {
        assert!(
            !c.spec.ebp.starts_with("british_building_"),
            "{} sells {}",
            c.builder_sbps,
            c.spec.ebp
        );
    }
    assert!(ebps.get("british_building_2_mp", "british").is_some());
}

/// BUG-146: the Centaur AA Mk. II trains at the Company Command Post at its retail price and
/// time, arrives as itself with its quad 20 mm guns, and shoots infantry and a plane's worth
/// of light armour to pieces.
#[test]
fn live_m72_the_centaur_trains_and_fights() {
    const SBPS: &str = "centaur_aa_mk2_squad_mp";
    let Some(l) = live() else { return };
    let root = l.rgd(&l.ebps["centaur_aa_mk2_mp"]).root;
    let cost = |leaf: &[&str]| num(&root, &[&["cost_ext", "time_cost"], leaf].concat());
    let mut w = range_world(&l.db, Faction::British, 13);
    let order = [SimCommand::ProduceRetail { sbps: SBPS.into() }];
    w.apply_commands(0, &order);
    assert!(
        w.buildings.iter().all(|b| b.production_queue.is_empty()),
        "not without the post"
    );
    raise(&mut w, BuildingKind::MotorPool, 0.0, 0.0);
    w.players[0].unlocked_platoon_post = true;
    w.players[0].unlocked_company_post = true;
    let purse = w.players[0].resources.clone();
    w.apply_commands(0, &order);
    let left = &w.players[0].resources;
    assert_eq!(
        (purse.manpower - left.manpower, purse.fuel - left.fuel),
        (cost(&["cost", "manpower"]), cost(&["cost", "fuel"]))
    );
    assert_eq!(
        (purse.manpower - left.manpower, purse.fuel - left.fuel),
        (320.0, 100.0)
    );
    steps(&mut w, cost(&["time_seconds"]) - 1.0);
    assert!(w.squads.is_empty(), "55 s");
    steps(&mut w, 2.0);
    let (id, tank) = w
        .squads
        .iter()
        .next()
        .map(|(i, s)| (*i, s.clone()))
        .expect("it rolled out");
    assert_eq!(
        (tank.retail_squad.as_str(), tank.owner, tank.popcap),
        (SBPS, 0, 10)
    );
    let direct = spawn(&mut w, &l, 0, SBPS, 60.0, 60.0, 0.0).unwrap();
    assert_eq!(
        format!("{:?}", tank.weapon),
        format!("{:?}", w.squads[&direct].weapon),
        "trained and called in alike"
    );
    // The trained tank is still driving in from the map edge; its twin does the shooting.
    w.squads.remove(&id);
    let id = direct;
    put(&mut w, id, 20.0, -20.0, 0.0);
    let foe = spawn(
        &mut w,
        &l,
        1,
        "grenadier_squad_mp",
        20.0,
        0.0,
        std::f32::consts::PI,
    )
    .unwrap();
    let car = spawn(
        &mut w,
        &l,
        1,
        "scoutcar_sdkfz222_mp",
        28.0,
        0.0,
        std::f32::consts::PI,
    )
    .unwrap();
    for e in [foe, car] {
        w.squads.get_mut(&e).unwrap().hold_fire = true;
    }
    let mut shots = 0;
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        shots += w
            .last_shots
            .iter()
            .filter(|s| s.weapon_stem.as_str() == tank.weapon.weapon_stem)
            .count();
        w.squads.get_mut(&id).unwrap().model_hps = tank.model_hps.clone();
    }
    assert!(shots > 5, "{shots} bursts of {}", tank.weapon.weapon_stem);
    assert!(
        !w.squads.contains_key(&foe) || w.squads[&foe].retreating || w.squads[&foe].models < 4,
        "infantry cut down"
    );
    assert!(
        w.squads
            .get(&car)
            .is_none_or(|c| c.total_hp() < c.hp_per_model),
        "the armoured car is holed"
    );
}

/// BUG-350: with the Goliath unlocked each of the three trucks' headquarters trains one at its
/// retail price, with no other building standing.
#[test]
fn live_m72_every_okw_truck_trains_goliaths() {
    let Some(l) = live() else { return };
    let row = roster_unit("goliath_mp").unwrap();
    for kind in row.trains_at() {
        let mut w = owns_all(&l, Faction::Okw);
        let key = crate::base::commander_roster::commander_build("goliath_mp")
            .unwrap()
            .unlocks[0];
        let (commander, _) =
            crate::commanders::commander_cards_tests::carrier_of(DoctrineAbility::by_key(key).unwrap()).unwrap();
        w.players[0].active_retail_commander = Some(commander.server_id);
        if *kind != BuildingKind::Hq {
            w.buildings.retain(|b| b.owner != 0);
            let mut b = owns_all(&l, Faction::Okw)
                .buildings
                .iter()
                .find(|b| b.owner == 0)
                .unwrap()
                .clone();
            (b.id, b.kind, b.x, b.z, b.build_progress) = (900, *kind, 0.0, 0.0, 1.0);
            b.max_hp = building_max_hp(*kind);
            b.hp = b.max_hp;
            w.buildings.push(b);
        }
        assert!(w.roster_unit_unlocked(0, row), "{kind:?}");
        let mun = w.players[0].resources.munitions;
        w.apply_commands(
            0,
            &[SimCommand::ProduceRetail {
                sbps: "goliath_mp".into(),
            }],
        );
        assert_eq!(
            mun - w.players[0].resources.munitions,
            row.munitions,
            "{kind:?}"
        );
        steps(&mut w, row.build_secs + 1.0);
        assert!(
            w.squads
                .values()
                .any(|s| s.owner == 0 && s.retail_squad == "goliath_mp"),
            "none from {kind:?}"
        );
    }
    // The archive lists it on all three.
    for truck in [
        "infantry_support_mp",
        "light_armor_support_mp",
        "heavy_armor_support_mp",
        "west_german_hq_mp",
    ] {
        let text = format!("{:?}", l.rgd(&l.ebps[truck]).root.get("spawner_ext"));
        assert!(text.contains("goliath_mp"), "{truck}");
    }
}
