//! Milestone 54b (BUG-095): commander-unlocked engineer constructions, the simulation side.
//!
//! JD (M53 playtest): "Ml20 is missing from the engineer". The ML-20, B-4, both leFH 18s,
//! the PaK 43 and the Soviet Field Camp are bare retail upgrades the doctrine table filed as
//! call-ins or an emplacement, so buying the card fielded the gun or placed a bunker and the
//! engineer's row stayed locked. Live tests read the installed game (patch 4.0.24336.0) and
//! return early when it is not mounted; the offline tests always run.
use std::collections::BTreeSet;

use crate::*;
use crate::doctrine::{CONSTRUCTION_UNLOCK_UPGRADES, DoctrineAbility, DoctrineEffect};
use crate::commanders::commander_constructions::*;

const ML20: &str = "m1937_152mm_ml_20_artillery_mp";
const B4: &str = "m1931_203mm_b-4_howitzer_artillery_commander_mp";
const LEFH: &str = "howitzer_105mm_le_fh18_mp";
const OKW_LEFH: &str = "okw_howitzer_105mm_le_fh18_mp";
const PAK43: &str = "pak43_88mm_at_gun_mp";
const OKW_PAK43: &str = "pak43_88mm_at_gun_westgerman_mp";
const REPAIR_BUNKER: &str = "concrete_repair_bunker_commander_mp";

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn world_with(db: ArmyStatsDb, faction: Faction) -> SimWorld {
    let other = if faction == Faction::Soviet {
        Faction::Wehrmacht
    } else {
        Faction::Soviet
    };
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 5454,
            players: vec![(0, faction), (1, other)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn builder(w: &mut SimWorld, sbps: &str) -> SquadId {
    let id = w.spawn_squad(0, SquadRole::Pioneer).expect("engineer");
    w.squads.get_mut(&id).unwrap().retail_squad = sbps.to_string();
    id
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn view(w: &SimWorld, eng: SquadId, ebp: &str) -> RetailConstructionView {
    w.squad_retail_constructions(eng)
        .into_iter()
        .find(|v| v.spec.ebp == ebp)
        .unwrap_or_else(|| panic!("{ebp} is on the menu"))
}

/// Lock in `server_id`, reach `cp` command points and let the doctrine upkeep run; a passive
/// card that costs something is bought through its slot, as the HUD does.
fn reach_cp(w: &mut SimWorld, server_id: u32, cp: u32) {
    if w.players[0].active_retail_commander != Some(server_id) {
        // The commander is one of the player's three loadout picks.
        w.players[0].retail_commanders = [Some(server_id), None, None];
        w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id }]);
    }
    assert_eq!(
        w.players[0].active_retail_commander,
        Some(server_id),
        "{server_id} locks in"
    );
    w.players[0].command_points = cp;
    steps(w, 1.5);
    let commander = RetailCommander::by_server_id(server_id).unwrap();
    for (slot, row) in commander.doctrine().iter().enumerate() {
        let gate = w
            .stats
            .doctrine_ability(row.rgd_path)
            .map_or(row.cp, |s| s.cp_required);
        if row.is_passive() && gate <= cp && !w.players[0].doctrine_unlocks.contains(row.rgd_path) {
            w.apply_commands(
                0,
                &[SimCommand::UseRetailCommanderAbility {
                    slot: slot as u8,
                    x: 0.0,
                    z: 0.0,
                }],
            );
        }
    }
    steps(w, 0.5);
}

/// The live archive's builder menus and each construction's requirements are the embedded
/// table's, clause for clause (`concrete_repair_bunker_commander_mp` needs either upgrade).
#[test]
fn live_builder_menus_and_requirements_match_the_embedded_table() {
    let Some(vfs) = live_vfs() else {
        eprintln!("CoH2 not installed; skipping");
        return;
    };
    let table = offline_retail_constructions();
    for faction in Faction::all() {
        let builder = retail_builder_sbps(faction);
        assert!(table.iter().any(|r| r.builder_sbps == builder));
    }
    // M69 (BUG-276): the infantry squads' menus too.
    let builders: BTreeSet<(&str, Faction)> = table
        .iter()
        .map(|r| (r.builder_sbps.as_str(), r.faction))
        .collect();
    for (builder, faction) in builders {
        // BUG-232 (M66): the British caches moved off the Sappers by JD's call.
        let live: BTreeSet<String> = live_builder_menu(&vfs, builder)
            .expect(builder)
            .into_iter()
            .filter(|ebp| {
                !crate::construction::resource_caches::MOVED_CONSTRUCTIONS
                    .iter()
                    .any(|(e, from, _)| e == ebp && *from == builder)
            })
            .filter(|ebp| {
                !(builder == "tommy_squad_mp" && crate::construction::resource_caches::SECTION_CACHES.contains(&ebp.as_str()))
            })
            .collect();
        let ours: BTreeSet<String> = table
            .iter()
            .filter(|r| r.builder_sbps == builder)
            .map(|r| r.spec.ebp.clone())
            .filter(|ebp| {
                !crate::construction::resource_caches::MOVED_CONSTRUCTIONS
                    .iter()
                    .any(|(e, _, to)| e == ebp && *to == builder)
            })
            .collect();
        assert_eq!(live, ours, "{builder} menu");
        for row in table.iter().filter(|r| r.builder_sbps == builder) {
            let live =
                live_construction_requirements(&vfs, &row.rgd_path, faction).expect(&row.rgd_path);
            let mut ours: Vec<String> = row
                .spec
                .req_upgrades
                .iter()
                .map(|e| {
                    let mut t: Vec<&str> = e.split('+').collect();
                    t.sort_unstable();
                    t.join("+")
                })
                .collect();
            ours.sort();
            assert_eq!(ours, live, "{} requirements", row.spec.ebp);
        }
    }
    let rb = table.iter().find(|r| r.spec.ebp == REPAIR_BUNKER).unwrap();
    assert_eq!(
        rb.spec.req_upgrades,
        [
            "advanced_defensive_fortifications",
            "forward_repair_station"
        ]
    );
}

/// Every retail commander card that opens an engineer construction, read from the live
/// archive (the table JD asked for, printed with `--nocapture`), and every one of them in
/// the multiplayer catalog opens it in the sim: the card is a free passive the player owns
/// at its CP (or, for a card with its own ability, its upgrade is granted at that CP), the
/// row unlocks, and the builder places it.
#[test]
fn every_commander_construction_unlock_opens_the_builder_row_in_the_sim() {
    let Some(vfs) = live_vfs() else {
        eprintln!("CoH2 not installed; skipping");
        return;
    };
    let unlocks = live_commander_construction_unlocks(&vfs);
    for u in &unlocks {
        eprintln!(
            "{:<10} {:>6} {:<48} {:<58} ability={:<26} upgrade={:<34} -> {} ({})",
            u.faction.code(),
            u.server_id,
            u.commander,
            u.card,
            format!("{:?}", u.ability),
            u.upgrade,
            u.ebp,
            if u.in_catalog {
                "catalog"
            } else {
                "not in the MP catalog"
            }
        );
    }
    let has = |id: u32, ebp: &str| unlocks.iter().any(|u| u.server_id == id && u.ebp == ebp);
    // The retail table (AttribArchive.sga, patch 4.0.24336.0).
    let golden: &[(u32, &str)] = &[
        // ML-20: Guard Rifle Combined Arms, Terror Tactics, the two 1941 ToW armies.
        (5576, ML20),
        (5925, ML20),
        (6120, ML20),
        (6121, ML20),
        // B-4: Counterattack, Tank Hunter.
        (7246, B4),
        (7545, B4),
        // leFH 18: Storm, Joint Operations, ToW Mechanized; OKW Fortifications, Overwatch.
        (5929, LEFH),
        (5930, LEFH),
        (6117, LEFH),
        (259929, OKW_LEFH),
        (450495, OKW_LEFH),
        // PaK 43: Festung Armor, Joint Operations, Defensive (Community); OKW Fortifications.
        (5570, PAK43),
        (5930, PAK43),
        (7541, PAK43),
        (259929, OKW_PAK43),
        // Soviet: Field Camp, Rally Point, Repair Station, tank traps, PMD-6M, DShK nest.
        (7247, "soviet_forward_hq_urban_defense_mp"),
        (452461, "soviet_rally_point_airbourne_mp"),
        (7543, "repair_station_mp"),
        (5576, "tanktrap"),
        (5926, "tanktrap"),
        (7546, "tanktrap"),
        (7545, "tanktrap"),
        (7546, "anti_personnel_mines"),
        (7545, "light_anti_vehicle_mines"),
        (7546, "dshk_38_commander_machine_gun_nest_mp"),
        // Wehrmacht: Defensive Fortifications, Forward Supply Station, Entrenching Tools.
        (7541, "concrete_bunker_commander_mp"),
        (7541, REPAIR_BUNKER),
        (7541, "tank_trap__construction__"),
        (7541, "slit_trench_german_mp"),
        (5571, REPAIR_BUNKER),
        (5930, REPAIR_BUNKER),
        (7539, REPAIR_BUNKER),
        (7249, "slit_trench_german_mp"),
        // OKW Heavy Fortifications: flak, S-mine field, tank traps, trench.
        (186418, "flak_emplacement"),
        (259929, "flak_emplacement"),
        (259929, "mine_field_westgerman_mp"),
        (259929, "tank_trap__construction__"),
        (259929, "slit_trench_german_mp"),
        // British Defensive Operations: sandbags, trench.
        (450553, "brit_sandbag_fence_sapper__construction__"),
        (450553, "slit_trench_sapper_mp"),
    ];
    for (id, ebp) in golden {
        assert!(has(*id, ebp), "the archive lists {id} opening {ebp}");
    }
    // Every bare-upgrade construction card is a free passive in the doctrine engine, and no
    // other doctrine row hides a construction behind a call-in.
    for u in &unlocks {
        let Some(row) = DoctrineAbility::by_path(&u.card) else {
            assert!(!u.in_catalog, "{} is a catalog card", u.card);
            continue;
        };
        assert_eq!(row.upgrade, u.upgrade, "{}", u.card);
        if u.ability.is_empty() {
            assert!(
                row.is_passive(),
                "{} grants {} as a passive",
                u.card,
                u.upgrade
            );
            assert!(!matches!(row.effect(), DoctrineEffect::CallIn { .. }));
        }
    }
    for up in CONSTRUCTION_UNLOCK_UPGRADES {
        assert!(
            unlocks
                .iter()
                .any(|u| u.upgrade == up && u.ability.is_empty()),
            "{up}"
        );
    }

    let db = ArmyStatsDb::load_from_vfs(&vfs);
    let mut checked = 0;
    for u in unlocks.iter().filter(|u| u.in_catalog) {
        let commander = RetailCommander::by_server_id(u.server_id).unwrap();
        let row = commander
            .doctrine()
            .into_iter()
            .find(|r| r.upgrade == u.upgrade)
            .unwrap_or_else(|| panic!("{} slots a card granting {}", u.commander, u.upgrade));
        let spec = db.doctrine_ability(row.rgd_path).unwrap();
        if u.ability.is_empty() {
            assert_eq!(
                (spec.cost_mp, spec.cost_mun, spec.cost_fuel),
                (0.0, 0.0, 0.0),
                "{} is a free retail upgrade",
                row.rgd_path
            );
            assert!(
                spec.is_passive && !spec.needs_map_target,
                "{}",
                row.rgd_path
            );
        }
        let mut w = world_with(db.clone(), u.faction);
        let eng = builder(&mut w, &u.builder_sbps);
        // Before any CP the card's own row stays shut (when no 0-CP card opens it).
        let min_cp = unlocks
            .iter()
            .filter(|o| o.server_id == u.server_id && o.ebp == u.ebp)
            .filter_map(|o| {
                commander
                    .doctrine()
                    .into_iter()
                    .find(|r| r.upgrade == o.upgrade)
            })
            .map(|r| {
                db.doctrine_ability(r.rgd_path)
                    .map_or(r.cp, |s| s.cp_required)
            })
            .min()
            .unwrap_or(0);
        if min_cp > 0 {
            reach_cp(&mut w, u.server_id, 0);
            assert!(
                !view(&w, eng, &u.ebp).unlocked,
                "{} {} locked at 0 CP",
                u.commander,
                u.ebp
            );
        }
        let squads_before = w.squads.len();
        reach_cp(&mut w, u.server_id, spec.cp_required);
        let v = view(&w, eng, &u.ebp);
        assert!(
            v.unlocked,
            "{} ({}) opens {} at {} CP",
            u.commander, u.server_id, u.ebp, spec.cp_required
        );
        // The card fielded nothing of its own: an unlock is not a call-in.
        if u.ability.is_empty() {
            assert_eq!(
                w.squads.len(),
                squads_before,
                "{} fields no squad",
                row.rgd_path
            );
        }
        if v.simulated {
            let before = w.field_defenses.len();
            w.apply_commands(
                0,
                &[SimCommand::BuildRetailConstruction {
                    squad_id: eng,
                    ebp: u.ebp.clone(),
                    x: 6.0,
                    z: -40.0,
                    yaw: 0.0,
                }],
            );
            assert_eq!(
                w.field_defenses.len(),
                before + 1,
                "{} places {}",
                u.commander,
                u.ebp
            );
        }
        checked += 1;
    }
    assert!(checked >= 40, "{checked} catalog unlocks checked");
}

/// The ML-20 card of Guard Rifle Combined Arms Tactics (5576) is a free 8-CP passive: at
/// 8 CP the Combat Engineers' ML-20 row unlocks with no gun fielded and nothing spent, and
/// casting the slot again is refused as already bought.
#[test]
fn ml20_card_unlocks_the_engineer_row_instead_of_fielding_the_gun() {
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet);
    let eng = builder(&mut w, "combat_engineer_squad_mp");
    let row = DoctrineAbility::by_key("ml_20_howitzer_unlock").unwrap();
    assert!(row.is_passive() && row.is_construction_unlock());
    assert_eq!(
        row.effect(),
        DoctrineEffect::Passive(crate::doctrine::PassiveProfile::NEUTRAL)
    );
    let spec = w.stats.doctrine_ability(row.rgd_path).unwrap().clone();
    assert_eq!(
        (
            spec.cost_mp,
            spec.cost_mun,
            spec.cost_fuel,
            spec.cp_required
        ),
        (0.0, 0.0, 0.0, 8)
    );
    reach_cp(&mut w, 5576, 7);
    assert!(!view(&w, eng, ML20).unlocked, "locked below 8 CP");
    reach_cp(&mut w, 5576, 8);
    assert!(w.players[0].doctrine_unlocks.contains(row.rgd_path));
    let v = view(&w, eng, ML20);
    assert!(v.unlocked && v.simulated);
    assert_eq!((v.cost_mp, v.cost_fuel), (160.0, 50.0));
    assert_eq!(
        w.squads.len(),
        w.squads.values().filter(|s| s.retail_squad != ML20).count(),
        "no ML-20 fielded"
    );
    let slot = RetailCommander::by_server_id(5576)
        .unwrap()
        .doctrine()
        .iter()
        .position(|r| r.rgd_path == row.rgd_path)
        .unwrap() as u8;
    assert_eq!(
        w.retail_ability_block(0, slot),
        Some(DoctrineBlock::AlreadyBought)
    );
    // The same holds for the B-4 (Counterattack, 7246) and the Soviet Field Camp (Urban
    // Defense, 7247, 2 CP, free: the old 250/40 modal ability is not the card).
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet);
    let eng = builder(&mut w, "combat_engineer_squad_mp");
    reach_cp(&mut w, 7246, 8);
    assert!(view(&w, eng, B4).unlocked);
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet);
    let eng = builder(&mut w, "combat_engineer_squad_mp");
    let hq = DoctrineAbility::by_key("forward_hq").unwrap();
    assert!(hq.is_passive());
    let spec = w.stats.doctrine_ability(hq.rgd_path).unwrap();
    assert_eq!(
        (spec.cost_mp, spec.cost_fuel, spec.cp_required),
        (0.0, 0.0, 2),
        "Forward Headquarters is free"
    );
    let defenses = w.field_defenses.len();
    reach_cp(&mut w, 7247, 2);
    assert!(view(&w, eng, "soviet_forward_hq_urban_defense_mp").unlocked);
    assert_eq!(
        w.field_defenses.len(),
        defenses,
        "the card places no structure itself"
    );
}

/// leFH 18 and PaK 43 for both German armies; a howitzer is not a bunker, so unlocking one
/// opens no `Bunker` field tile.
#[test]
fn german_howitzer_and_pak43_cards_unlock_their_builder_rows() {
    for (server_id, faction, sbps, ebps) in [
        (
            5930,
            Faction::Wehrmacht,
            "pioneer_squad_mp",
            &[LEFH, PAK43][..],
        ),
        (5929, Faction::Wehrmacht, "pioneer_squad_mp", &[LEFH][..]),
        (
            259929,
            Faction::Okw,
            "assault_pioneer_squad_mp",
            &[OKW_LEFH, OKW_PAK43][..],
        ),
        (
            450495,
            Faction::Okw,
            "assault_pioneer_squad_mp",
            &[OKW_LEFH][..],
        ),
    ] {
        let mut w = world_with(ArmyStatsDb::defaults(), faction);
        let eng = builder(&mut w, sbps);
        for ebp in ebps {
            assert!(!view(&w, eng, ebp).unlocked, "{server_id} {ebp}");
        }
        reach_cp(&mut w, server_id, 8);
        for ebp in ebps {
            assert!(view(&w, eng, ebp).unlocked, "{server_id} {ebp}");
        }
        if faction == Faction::Okw {
            assert!(
                !w.m53_retail_row_unlocks(eng, FieldDefenseKind::Bunker),
                "leFH is no OKW bunker"
            );
        }
    }
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Soviet);
    let eng = builder(&mut w, "combat_engineer_squad_mp");
    reach_cp(&mut w, 5576, 8);
    assert!(view(&w, eng, ML20).unlocked);
    assert!(
        !w.m53_retail_row_unlocks(eng, FieldDefenseKind::Bunker),
        "ML-20 is no Soviet bunker"
    );
}

/// Retail `concrete_repair_bunker_commander_mp` accepts either upgrade: Defensive Doctrine's
/// Defensive Fortifications, or the Forward Supply Station card of Festung Support, Joint
/// Operations and Urban Assault, whose upgrade is granted at its 5 CP.
#[test]
fn reinforced_repair_bunker_needs_either_upgrade() {
    for (server_id, cp) in [(7541, 2u32), (5571, 5), (5930, 5), (7539, 5)] {
        let mut w = world_with(ArmyStatsDb::defaults(), Faction::Wehrmacht);
        let eng = builder(&mut w, "pioneer_squad_mp");
        reach_cp(&mut w, server_id, cp.saturating_sub(1));
        assert!(
            !view(&w, eng, REPAIR_BUNKER).unlocked,
            "{server_id} below {cp} CP"
        );
        reach_cp(&mut w, server_id, cp);
        assert!(
            view(&w, eng, REPAIR_BUNKER).unlocked,
            "{server_id} at {cp} CP"
        );
    }
    // A commander without either upgrade never opens it.
    let mut w = world_with(ArmyStatsDb::defaults(), Faction::Wehrmacht);
    let eng = builder(&mut w, "pioneer_squad_mp");
    reach_cp(&mut w, 5929, 15);
    assert!(!view(&w, eng, REPAIR_BUNKER).unlocked);
}
