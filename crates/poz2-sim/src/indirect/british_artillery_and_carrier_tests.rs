//! Milestone 56 Lane A: JD's M56 playtest (BUG-109 to BUG-120), the simulation side.
//!
//! Live tests read the installed game (`/mnt/games/.../Company of Heroes 2`, patch
//! 4.0.24336.0, `AttribArchive.sga`) and return early when it is not mounted; the offline
//! tests always run.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::flamethrowers::{
    sapper_flamethrower, tommy_flamethrower, SAPPER_FLAMETHROWER_WEAPON,
};
use crate::construction::emplacement_rows::{british_emplacement_row, BRITISH_MORTAR_PIT_RGM};
use crate::indirect::base_artillery::{
    british_he_mission, british_he_mission_at, british_he_spotter_recharge_at, british_he_spotters,
    british_post_standing, BRITISH_ANVIL_AIRBURSTS, BRITISH_COMPANY_POST_SALVOS,
    BRITISH_HE_ASSEMBLY_RANGE_M, BRITISH_HE_MUNITIONS, BRITISH_HE_OFFICER_RANGE_M,
    BRITISH_HE_SALVOS, BRITISH_HE_SECTION_RANGE_M, BRITISH_HE_SNIPER_RANGE_M,
    BRITISH_HE_SUPPORT_RANGE_M, BRITISH_HE_SUPPORT_RECHARGE_SECS, BRITISH_HE_UNIT_RECHARGE_SECS,
    BRITISH_PLATOON_POST_SALVOS,
};
use crate::vehicles::universal_carrier::{
    is_uc_upgrade_stem, uc_upgrade_spec, vickers_k_weapon, wasp_weapon, UC_UPGRADE_SECS,
    UC_VICKERS_COST_MUN, UC_VICKERS_STEM, UC_WASP_COST_MUN, UC_WASP_STEM,
};
use poz2_rgd::{RgdTable, RgdValue};

type Live = crate::combat::veterancy_and_ballistics_tests::Live;

// ---- helpers ------------------------------------------------------------------------------

fn assert_cover(ours: &crate::stats::CoverMods, live: &crate::stats::CoverMods, what: &str) {
    let ok = |a: f32, b: f32| (a - b).abs() < 1e-3;
    assert!(
        ok(ours.accuracy_multiplier, live.accuracy_multiplier)
            && ok(ours.damage_multiplier, live.damage_multiplier)
            && ok(ours.suppression_multiplier, live.suppression_multiplier),
        "{what}: ours {:?} live {:?}",
        (
            ours.accuracy_multiplier,
            ours.damage_multiplier,
            ours.suppression_multiplier
        ),
        (
            live.accuracy_multiplier,
            live.damage_multiplier,
            live.suppression_multiplier
        )
    );
}

fn rich(mut w: SimWorld) -> SimWorld {
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn offline_world(f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5656,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn live_pair(f0: Faction, f1: Faction) -> Option<(Live, SimWorld)> {
    let l = crate::combat::veterancy_and_ballistics_tests::live()?;
    let w = rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 5656,
            players: vec![(0, f0), (1, f1)],
        },
    ));
    Some((l, w))
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.retreating = false;
    sq.desired_facing = None;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn spawn_stem(w: &mut SimWorld, player: PlayerId, stem: &str) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}: not fielded"))
        .clone();
    let id = w.spawn_blueprint(player, bp).expect(stem);
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    id
}

/// Every string value anywhere under `t` (lists and tables alike).
fn strings(t: &RgdTable) -> Vec<String> {
    let mut out = Vec::new();
    for e in &t.entries {
        match &e.value {
            RgdValue::String(s) | RgdValue::WString(s) => out.push(s.clone()),
            RgdValue::Table(t) | RgdValue::List(t) => out.extend(strings(t)),
            _ => {}
        }
    }
    out
}

/// A number (float or integer field) at `keys`.
fn f32_at(l: &Live, path: &str, keys: &[&str]) -> f32 {
    l.rgd(path)
        .root
        .get_path(keys)
        .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|i| i as f32)))
        .unwrap_or_else(|| panic!("{path} {keys:?}"))
}

fn str_at(l: &Live, path: &str, keys: &[&str]) -> String {
    l.rgd(path)
        .root
        .get_path(keys)
        .and_then(RgdValue::as_str)
        .unwrap_or_else(|| panic!("{path} {keys:?}"))
        .to_string()
}

/// The first `num_salvo` found anywhere under the ability's start actions.
fn num_salvo(t: &RgdTable) -> Option<f32> {
    for e in &t.entries {
        match &e.value {
            RgdValue::Float(v) if e.key_hash == poz2_rgd::rgd_key_hash("num_salvo") => {
                return Some(*v);
            }
            RgdValue::Table(t) | RgdValue::List(t) => {
                if let Some(v) = num_salvo(t) {
                    return Some(v);
                }
            }
            _ => {}
        }
    }
    None
}

const BRIT_ARTY: &str =
    "attrib/abilities/british/modal_ability/artillery/artillery_barrage_ability";
const BRIT_EMPL: &str = "attrib/ebps/races/british/buildings/emplacements";
const BRIT_BASE: &str = "attrib/ebps/races/british/buildings/base_building";

/// A British world with a standing Platoon Command Post.
fn british_with_platoon_post() -> SimWorld {
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(&mut w, 20.0);
    assert!(british_post_standing(
        &w,
        0,
        crate::base::base_modules::BaseModuleKind::BritishPlatoonPost
    ));
    w
}

/// Rounds a high-explosive call on `(x, z)` puts on the guns (BUG-481: queued, not all
/// fired on the tick of the order).
fn he(w: &mut SimWorld, x: f32, z: f32) -> usize {
    let g0 = w.base_rounds_waiting(0);
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x,
            z,
        }],
    );
    w.base_rounds_waiting(0) - g0
}

// ---- BUG-109: British tech, emplacement locks and base artillery ---------------------------

#[test]
fn bug109_he_barrage_is_a_spotter_call_not_a_free_post_button() {
    let mut w = british_with_platoon_post();
    let mun = w.players[0].resources.munitions;
    assert_eq!(
        he(&mut w, 0.0, 0.0),
        0,
        "no spotter: the post's barrage is not a button"
    );
    assert_eq!(
        w.players[0].resources.munitions, mun,
        "a refused call costs nothing"
    );
    assert_eq!(
        w.base_artillery_cooldown(0, BaseArtilleryMode::HighExplosive),
        0.0
    );

    // A plain Infantry Section is no spotter; pyrotechnics make it one.
    let section = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, section, 20.0, 0.0);
    assert_eq!(he(&mut w, 0.0, 0.0), 0);
    w.squads
        .get_mut(&section)
        .unwrap()
        .installed_upgrades
        .push("tommy_pyrotechnics_supplies".into());
    // The marker reaches 30 m (`qf_25lb_coordinated_fire_order_officer_mp` range).
    put(&mut w, section, 45.0, 0.0);
    assert_eq!(he(&mut w, 0.0, 0.0), 0, "out of marker range");
    // Retreating or pinned spotters cannot throw.
    put(&mut w, section, 20.0, 0.0);
    w.squads.get_mut(&section).unwrap().retreating = true;
    assert_eq!(
        he(&mut w, 0.0, 0.0),
        0,
        "a retreating section throws no marker"
    );
    w.squads.get_mut(&section).unwrap().retreating = false;

    // The call ignores the fog (`can_target_in_fow` true): no reveal is needed.
    assert_eq!(
        he(&mut w, 0.0, 0.0),
        BRITISH_PLATOON_POST_SALVOS as usize,
        "Platoon Post: 4 salvos"
    );
    assert!((w.players[0].resources.munitions - (mun - BRITISH_HE_MUNITIONS)).abs() < 0.01);
    assert_eq!(
        w.base_artillery_cooldown(0, BaseArtilleryMode::HighExplosive),
        BRITISH_HE_UNIT_RECHARGE_SECS
    );
    assert_eq!(he(&mut w, 0.0, 0.0), 0, "on recharge");

    // The Company Post adds its own 5 salvos.
    steps(&mut w, BRITISH_HE_UNIT_RECHARGE_SECS + 1.0);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishCompanyPost,
        }],
    );
    steps(&mut w, 120.0);
    assert!(british_post_standing(
        &w,
        0,
        crate::base::base_modules::BaseModuleKind::BritishCompanyPost
    ));
    put(&mut w, section, 20.0, 0.0);
    assert_eq!(
        he(&mut w, 0.0, 0.0),
        (BRITISH_PLATOON_POST_SALVOS + BRITISH_COMPANY_POST_SALVOS) as usize,
        "both posts answer"
    );
}

#[test]
fn bug109_every_live_spotter_kind_calls_and_the_mortar_pit_does_not() {
    let mut w = british_with_platoon_post();
    assert!(british_he_spotters(&w, 0).is_empty());

    // A finished mortar pit is not a spotter.
    let pit = w.next_fx_id;
    w.next_fx_id += 1;
    let max_hp = FieldDefenseKind::MortarPit.max_hp();
    w.field_defenses.push(FieldDefense {
        id: pit,
        owner: 0,
        team: 0,
        faction: Faction::British,
        kind: FieldDefenseKind::MortarPit,
        x: 10.0,
        z: 0.0,
        yaw: 0.0,
        hp: max_hp,
        max_hp,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    assert!(
        british_he_spotters(&w, 0).is_empty(),
        "the mortar pit fires its own barrages only"
    );
    assert!(british_he_mission(&w, 0).is_none());

    let officer = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.squads.get_mut(&officer).unwrap().retail_squad = "air_support_officer_squad_mp".into();
    put(&mut w, officer, 0.0, 30.0);
    let sniper = w.spawn_squad(0, SquadRole::Sniper).unwrap();
    put(&mut w, sniper, 0.0, -60.0);
    let gun = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    {
        let g = w.squads.get_mut(&gun).unwrap();
        g.retail_squad = "brit_25_pounder_howitzer_squad_mp".into();
        g.installed_upgrades.push("qf_25lb_fire_support_mp".into());
    }
    put(&mut w, gun, -150.0, 0.0);
    let mut kinds: Vec<(f32, f32)> = british_he_spotters(&w, 0)
        .iter()
        .map(|s| (s.range_m, s.recharge_secs))
        .collect();
    kinds.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(
        kinds,
        vec![
            (BRITISH_HE_SNIPER_RANGE_M, BRITISH_HE_UNIT_RECHARGE_SECS),
            (BRITISH_HE_OFFICER_RANGE_M, BRITISH_HE_UNIT_RECHARGE_SECS),
            (BRITISH_HE_SUPPORT_RANGE_M, BRITISH_HE_SUPPORT_RECHARGE_SECS),
        ]
    );
    // The officer reaches (0, 0) from 30 m; the howitzer's 150 s call is the slower clock.
    assert_eq!(
        british_he_spotter_recharge_at(&w, 0, 0.0, 0.0),
        Some(BRITISH_HE_UNIT_RECHARGE_SECS)
    );
    // Only the howitzer (250 m) reaches (-150, 200).
    assert_eq!(
        british_he_spotter_recharge_at(&w, 0, -150.0, 200.0),
        Some(BRITISH_HE_SUPPORT_RECHARGE_SECS)
    );
    assert_eq!(british_he_spotter_recharge_at(&w, 0, 400.0, 400.0), None);

    // The commander 25-pounder answers with its own 6 salvos; Anvil adds 4 airbursts.
    let m = british_he_mission_at(&w, 0, 0.0, 0.0).unwrap();
    assert_eq!(
        (m.gun_shells, m.airburst_shells),
        (BRITISH_PLATOON_POST_SALVOS + BRITISH_HE_SALVOS, 0)
    );
    w.players[0]
        .building_techs
        .insert(BuildingTech::BritishAnvilSpec);
    let m = british_he_mission_at(&w, 0, 0.0, 0.0).unwrap();
    assert_eq!(m.airburst_shells, BRITISH_ANVIL_AIRBURSTS);
    assert_eq!(he(&mut w, 0.0, 0.0), (4 + 6 + 4) as usize);

    // Not British: nobody spots.
    let w2 = offline_world(Faction::Soviet, Faction::Wehrmacht);
    assert!(british_he_spotters(&w2, 0).is_empty());
}

#[test]
fn bug109_british_tech_tree_and_emplacement_locks_offline() {
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    // T1 HQ only: the Company Post needs the Platoon Post first.
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishCompanyPost,
        }],
    );
    assert_eq!(
        w.players[0].company_post_research_secs, 0.0,
        "Company Post before Platoon Post is refused"
    );
    assert_eq!(
        BuildingTech::BritishCompanyPost.prerequisite(),
        Some(BuildingTech::BritishPlatoonPost)
    );
    assert!(
        !w.has_retail_requirement(0, "structure:british_building_1_mp"),
        "mortar pit and Bofors locked"
    );
    assert!(
        !w.has_retail_requirement(0, "structure:british_building_2_mp"),
        "17-pounder locked"
    );

    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(&mut w, 20.0);
    assert!(
        w.has_retail_requirement(0, "structure:british_building_1_mp"),
        "T2 opens the mortar pit"
    );
    assert!(!w.has_retail_requirement(0, "structure:british_building_2_mp"));
    // Hammer and Anvil are researched at the Company Post, which does not stand yet.
    w.apply_commands(
        0,
        &[SimCommand::ResearchBuildingTech {
            tech: BuildingTech::BritishAnvilSpec,
        }],
    );
    steps(&mut w, 40.0);
    assert!(
        !w.has_building_tech(0, BuildingTech::BritishAnvilSpec),
        "no Anvil without the Company Post"
    );

    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishCompanyPost,
        }],
    );
    steps(&mut w, 120.0);
    assert!(
        w.has_retail_requirement(0, "structure:british_building_2_mp"),
        "T3 opens the 17-pounder"
    );
    w.apply_commands(
        0,
        &[SimCommand::ResearchBuildingTech {
            tech: BuildingTech::BritishAnvilSpec,
        }],
    );
    steps(&mut w, 40.0);
    assert!(w.has_building_tech(0, BuildingTech::BritishAnvilSpec));
    assert_eq!(
        BuildingTech::BritishAnvilSpec.exclusive_with(),
        Some(BuildingTech::BritishHammerSpec)
    );

    let req = |ebp: &str| {
        british_emplacement_row(ebp)
            .unwrap_or_else(|| panic!("{ebp}"))
            .spec
            .req_upgrades
    };
    assert_eq!(
        req("brit_3_inch_mortar_emplacement"),
        vec!["structure:british_building_1_mp".to_string()]
    );
    assert_eq!(
        req("brit_17_pounder_pit_mp"),
        vec!["structure:british_building_2_mp".to_string()]
    );
    assert_eq!(
        req("brit_bofors_40mm_autocannon_mp"),
        vec!["platoon_bofors_research_mp+structure:british_building_1_mp".to_string()]
    );
}

#[test]
fn bug109_live_tech_locks_mortar_pit_mesh_and_artillery_chain() {
    let Some((l, _w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };

    // Emplacement locks (`requirement_ext`).
    let pit = format!("{BRIT_EMPL}/brit_3_inch_mortar_emplacement.rgd");
    let req = |p: &str| {
        str_at(
            &l,
            p,
            &[
                "requirement_ext",
                "requirement_table",
                "required_structure",
                "structure_name",
            ],
        )
    };
    assert_eq!(
        req(&pit),
        "british_building_1_mp",
        "mortar pit: Platoon Command Post"
    );
    assert_eq!(
        req(&format!("{BRIT_EMPL}/brit_17_pounder_pit_mp.rgd")),
        "british_building_2_mp"
    );
    let bofors = format!("{BRIT_EMPL}/brit_bofors_40mm_autocannon_mp.rgd");
    assert_eq!(req(&bofors), "british_building_1_mp");
    assert_eq!(
        str_at(
            &l,
            &bofors,
            &[
                "requirement_ext",
                "requirement_table",
                "required_player_upgrade",
                "upgrade_name"
            ]
        ),
        "platoon_bofors_research_mp"
    );
    assert_eq!(
        f32_at(&l, &pit, &["cost_ext", "time_cost", "cost", "manpower"]),
        250.0
    );
    assert_eq!(
        f32_at(&l, &pit, &["cost_ext", "time_cost", "time_seconds"]),
        90.0
    );

    // The mortar pit's mesh, for Lane C.
    assert_eq!(
        str_at(&l, &pit, &["entity_blueprint_ext", "animator"]),
        "armies\\british\\structures\\pit_mortar\\pit_mortar"
    );
    assert!(
        l.vfs.read(BRITISH_MORTAR_PIT_RGM).is_ok(),
        "{BRITISH_MORTAR_PIT_RGM} is in the archive"
    );
    // Its abilities are its own barrages: no 25-pounder spotter call.
    assert!(
        strings(&l.rgd(&pit).root)
            .iter()
            .all(|s| !s.contains("coordinated_fire"))
    );

    // The posts hold the hidden 25-pounder abilities.
    let p1 = strings(
        &l.rgd(&format!("{BRIT_BASE}/british_building_1_mp.rgd"))
            .root,
    );
    let p2 = strings(
        &l.rgd(&format!("{BRIT_BASE}/british_building_2_mp.rgd"))
            .root,
    );
    assert!(p1.iter().any(|s| s == "qf_25lb_coordinated_fire_base_mp"));
    assert!(p2.iter().any(|s| s == "qf_25lb_coordinated_fire_base_2_mp"));
    for (stem, salvos) in [
        (
            "qf_25lb_coordinated_fire_base_mp",
            BRITISH_PLATOON_POST_SALVOS,
        ),
        (
            "qf_25lb_coordinated_fire_base_2_mp",
            BRITISH_COMPANY_POST_SALVOS,
        ),
        ("qf_25lb_coordinated_fire_mp", BRITISH_HE_SALVOS),
    ] {
        let path = format!("{BRIT_ARTY}/{stem}.rgd");
        let rgd = l.rgd(&path);
        assert_eq!(
            num_salvo(&rgd.root),
            Some(salvos as f32),
            "{stem} num_salvo"
        );
        assert_eq!(
            f32_at(&l, &path, &["ability_bag", "cost", "munition"]),
            0.0,
            "{stem}: free, hidden"
        );
        assert_eq!(
            f32_at(&l, &path, &["ability_bag", "ui_position"]),
            -1.0,
            "{stem}: no button"
        );
    }

    // Spotters: their squads carry the order, its cost, recharge and marker range.
    let sbps = |stem: &str| strings(&l.rgd(&l.sbps[stem]).root);
    for (owner, order, recharge, range) in [
        (
            "tommy_squad_mp",
            "qf_25lb_coordinated_fire_order_officer_mp",
            BRITISH_HE_UNIT_RECHARGE_SECS,
            BRITISH_HE_SECTION_RANGE_M,
        ),
        (
            "air_support_officer_squad_mp",
            "qf_25lb_coordinated_fire_order_officer_no_smoke_mp",
            BRITISH_HE_UNIT_RECHARGE_SECS,
            BRITISH_HE_OFFICER_RANGE_M,
        ),
        (
            "sniper_british_squad_mp",
            "qf_25lb_coordinated_fire_order_sniper_mp",
            BRITISH_HE_UNIT_RECHARGE_SECS,
            BRITISH_HE_SNIPER_RANGE_M,
        ),
        (
            "",
            "qf_25lb_coordinated_fire_order_fwd_hq_mp",
            BRITISH_HE_UNIT_RECHARGE_SECS,
            BRITISH_HE_ASSEMBLY_RANGE_M,
        ),
        (
            "",
            "qf_25lb_coordinated_fire_order_mp",
            BRITISH_HE_SUPPORT_RECHARGE_SECS,
            BRITISH_HE_SUPPORT_RANGE_M,
        ),
    ] {
        if !owner.is_empty() {
            assert!(
                sbps(owner).iter().any(|s| s == order),
                "{owner} carries {order}"
            );
        }
        let path = format!("{BRIT_ARTY}/{order}.rgd");
        assert_eq!(
            f32_at(&l, &path, &["ability_bag", "cost", "munition"]),
            BRITISH_HE_MUNITIONS,
            "{order}"
        );
        assert_eq!(
            f32_at(&l, &path, &["ability_bag", "recharge_time"]),
            recharge,
            "{order}"
        );
        assert_eq!(
            f32_at(&l, &path, &["ability_bag", "range"]),
            range,
            "{order}"
        );
    }
    let fwd = strings(&l.rgd(&l.ebps["brit_forward_hq_mp"]).root);
    assert!(
        fwd.iter()
            .any(|s| s == "qf_25lb_coordinated_fire_order_fwd_hq_mp")
    );
    let section_req = strings(
        &l.rgd(&format!(
            "{BRIT_ARTY}/qf_25lb_coordinated_fire_order_officer_mp.rgd"
        ))
        .root,
    );
    assert!(
        section_req
            .iter()
            .any(|s| s == "tommy_pyrotechnics_supplies"),
        "the section needs pyrotechnics"
    );

    // The marker fires the three gun abilities, and four Anvil airbursts.
    let marker = l.rgd("attrib/ebps/projectile/brit_smoke_marker_coordinated_fire_mp.rgd");
    let m = strings(&marker.root);
    for a in [
        "qf_25lb_coordinated_fire_base_mp",
        "qf_25lb_coordinated_fire_mp",
        "qf_25lb_coordinated_fire_base_2_mp",
        "company_anvil_mp",
    ] {
        assert!(m.iter().any(|s| s == a), "marker calls {a}");
    }
    assert_eq!(
        num_salvo(&marker.root),
        Some(BRITISH_ANVIL_AIRBURSTS as f32)
    );
}

// ---- BUG-110: British flamethrowers -------------------------------------------------------

#[test]
fn bug110_live_royal_engineers_get_no_flamethrower_button_without_the_commander_unlock() {
    let Some((l, mut w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };
    let sapper = spawn_stem(&mut w, 0, "sapper_squad_mp");
    put(&mut w, sapper, 0.0, 0.0);
    // Retail: `sapper_squad_mp` `squad_upgrade_ext` lists only the minesweeper and the heavy
    // sapper package. The flamethrower (`sapper_flamethrower`) needs the `flamethrowers`
    // player upgrade of the commander passive `sapper_flamethrowers`, and no British
    // commander in 4.0.24336.0 lists it.
    let ups = strings(&l.rgd(&l.sbps["sapper_squad_mp"]).root);
    assert!(
        !ups.iter().any(|s| s.contains("flame")),
        "no flamethrower on the sapper card"
    );
    let gate = l.rgd("attrib/abilities/british/modal_ability/commander_ability/passive_ability/sapper_flamethrowers.rgd");
    assert!(strings(&gate.root).iter().any(|s| s == "flamethrowers"));
    assert_eq!(
        str_at(
            &l,
            "attrib/upgrade/british/items/sapper_flamethrower.rgd",
            &["upgrade_bag", "actions", "slot_item_add", "slot_item"]
        ),
        "assault_engineer_flamethrower"
    );
    // The sim's offered list (what the UI must show) has no flamethrower, and the order is
    // refused without charging.
    assert!(
        !w.squad_available_upgrades(sapper)
            .contains(&SquadUpgrade::Flamethrower)
    );
    assert!(
        w.squad_available_upgrades(sapper)
            .contains(&SquadUpgrade::MineSweeper)
            || w.squads[&sapper].has_minesweeper
    );
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: sapper,
            upgrade: SquadUpgrade::Flamethrower,
        }],
    );
    assert_eq!(w.squads[&sapper].pending_upgrade, None);
    assert_eq!(w.players[0].resources.munitions, mun);
}

#[test]
fn bug110_sapper_flamethrower_is_the_live_assault_engineer_weapon() {
    let Some((l, w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };
    let path = "attrib/weapon/aef/flame_throwers/assault_engineer_flamethrower.rgd";
    let mut live = WeaponStats::default();
    crate::stats::patch_weapon_from_rgd(&l.vfs, path, &mut live, false);
    let offline = sapper_flamethrower(&WeaponStats::default(), None);
    let from_db = sapper_flamethrower(
        &WeaponStats::default(),
        w.stats.slot_weapon(SAPPER_FLAMETHROWER_WEAPON),
    );
    for (name, wpn) in [("offline", &offline), ("live table", &from_db)] {
        assert_eq!(wpn.weapon_stem, SAPPER_FLAMETHROWER_WEAPON, "{name}");
        assert_eq!(wpn.damage, live.damage, "{name} damage");
        assert_eq!(wpn.range_far, live.range_far, "{name} range");
        assert_eq!(wpn.mag_size, live.mag_size, "{name} reload frequency");
        assert!(
            (wpn.reload_secs - live.reload_secs).abs() < 0.01,
            "{name} reload"
        );
        assert!(
            (wpn.cooldown_secs - live.cooldown_secs).abs() < 0.01,
            "{name} cooldown"
        );
        assert_cover(
            &wpn.cover_table.heavy,
            &live.cover_table.heavy,
            &format!("{name} heavy cover"),
        );
        assert_cover(
            &wpn.cover_table.light,
            &live.cover_table.light,
            &format!("{name} light cover"),
        );
        assert_cover(
            &wpn.cover_table.garrison,
            &live.cover_table.garrison,
            &format!("{name} garrison"),
        );
        assert!(wpn.disable_moving_firing, "{name}");
    }
    assert_eq!(
        live.cover_table.heavy.damage_multiplier, 1.25,
        "not the Tommy flamer's ×2.0"
    );
    // The Tommy flamethrower profile stays the commander sections' weapon.
    let mut tommy = WeaponStats::default();
    crate::stats::patch_weapon_from_rgd(
        &l.vfs,
        "attrib/weapon/british/flame_throwers/tommy_flamethrower.rgd",
        &mut tommy,
        false,
    );
    let t = tommy_flamethrower(&WeaponStats::default());
    assert_eq!(
        (t.damage, t.range_far, t.mag_size),
        (tommy.damage, tommy.range_far, tommy.mag_size)
    );
    assert_cover(&t.cover_table.heavy, &tommy.cover_table.heavy, "cover");
}

#[test]
fn bug110_live_crocodile_and_wasp_fire_flame_shots_that_hurt() {
    let Some((_l, mut w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };
    let croc = spawn_stem(&mut w, 0, "churchill_crocodile_mp");
    put(&mut w, croc, 0.0, 0.0);
    let flames: Vec<String> = w.squads[&croc]
        .secondary_weapons
        .iter()
        .map(|s| s.weapon_stem.clone())
        .chain(std::iter::once(w.squads[&croc].weapon.weapon_stem.clone()))
        .filter(|s| s.contains("flamethrower"))
        .collect();
    assert!(
        flames.iter().any(|s| s == "churchill_flamethrower_mp"),
        "{flames:?}"
    );
    let (shots, dmg) = engage(&mut w, croc, 18.0, 15.0);
    assert!(
        shots
            .iter()
            .any(|(s, n)| s.contains("churchill_flamethrower") && *n > 0),
        "{shots:?}"
    );
    assert!(dmg > 50.0, "the Crocodile burns: {dmg}");

    let (_l, mut w) = live_pair(Faction::British, Faction::Wehrmacht).unwrap();
    w.players[0].unlocked_platoon_post = true;
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp");
    put(&mut w, uc, 0.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: uc,
            upgrade_stem: UC_WASP_STEM.into(),
        }],
    );
    steps(&mut w, UC_UPGRADE_SECS + 1.0);
    let (shots, dmg) = engage(&mut w, uc, 15.0, 15.0);
    assert!(
        shots
            .iter()
            .any(|(s, n)| s == "universal_carrier_ronson_flamethrower_system_mp" && *n > 0),
        "{shots:?}"
    );
    assert!(dmg > 50.0, "the Wasp burns: {dmg}");
}

/// Put an enemy section (holding fire) `dist` m east of `id` and run `secs`: team-0 shots by
/// weapon stem and the damage the enemy took.
fn engage(w: &mut SimWorld, id: SquadId, dist: f32, secs: f32) -> (Vec<(String, u32)>, f32) {
    let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    put(w, enemy, x + dist, z);
    w.squads.get_mut(&enemy).unwrap().hold_fire = true;
    let hp0 = w.squads[&enemy].total_hp();
    let mut shots: std::collections::BTreeMap<String, u32> = Default::default();
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        for s in w.last_shots.iter().filter(|s| s.team == 0) {
            *shots.entry(s.weapon_stem.as_str().to_string()).or_default() += 1;
        }
    }
    (
        shots.into_iter().collect(),
        hp0 - w.squads.get(&enemy).map_or(0.0, |e| e.total_hp()),
    )
}

// ---- BUG-112: Royal Engineer Sten reload ---------------------------------------------------

#[test]
fn bug112_live_sappers_reload_their_stens_at_the_retail_cadence() {
    let Some((l, mut w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };
    let sten =
        "attrib/weapon/british/small_arms/machine_gun/sub_machine_gun/engineer_sten_9mm_smg_mp.rgd";
    let freq_min = f32_at(&l, sten, &["weapon_bag", "reload", "frequency", "min"]);
    let freq_max = f32_at(&l, sten, &["weapon_bag", "reload", "frequency", "max"]);
    let dur_min = f32_at(&l, sten, &["weapon_bag", "reload", "duration", "min"]);
    let dur_max = f32_at(&l, sten, &["weapon_bag", "reload", "duration", "max"]);
    assert_eq!((freq_min, freq_max), (6.0, 8.0));
    let sapper = spawn_stem(&mut w, 0, "sapper_squad_mp");
    let wpn = w.squads[&sapper].weapon.clone();
    assert_eq!(wpn.weapon_stem, "engineer_sten_9mm_smg_mp");
    assert_eq!(
        wpn.mag_size,
        ((freq_min + freq_max) * 0.5).round() as u32 + 1,
        "bursts per clip"
    );
    assert!(
        (wpn.reload_secs - (dur_min + dur_max) * 0.5).abs() < 0.01,
        "reload {}",
        wpn.reload_secs
    );
    // The offline fallback carries the same clip and reload.
    let off = &ArmyStatsDb::defaults().british_engineer.weapon;
    assert_eq!(
        (off.mag_size, off.reload_secs),
        (wpn.mag_size, wpn.reload_secs)
    );

    // In a fight each soldier fires his clip, then pauses for a reload.
    put(&mut w, sapper, 0.0, 0.0);
    let enemy = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, enemy, 18.0, 0.0);
    {
        let e = w.squads.get_mut(&enemy).unwrap();
        e.hold_fire = true;
    }
    let key = crate::combat::soldier_fire_cycles::fire_key(sapper, None);
    let mut reloads = 0;
    let mut bursts = 0;
    let mut prev: Option<Vec<u32>> = None;
    for _ in 0..(40 * SIM_TICK_HZ) {
        w.step();
        if w.squads.get(&enemy).is_none_or(|e| e.models == 0) {
            break;
        }
        let Some(c) = w.m52.fire.get(&key) else {
            continue;
        };
        if let Some(p) = &prev {
            for (k, (&before, &now)) in p.iter().zip(&c.mags).enumerate() {
                if now < before {
                    bursts += 1;
                }
                if before <= 1 && now == wpn.mag_size && before != now {
                    reloads += 1;
                    let cd = c.cooldowns[k];
                    assert!(
                        cd >= wpn.reload_secs * 0.55 - SIM_DT,
                        "soldier {k} reload pause {cd:.2}s"
                    );
                }
            }
        }
        prev = Some(c.mags.clone());
    }
    assert!(bursts >= 8, "the sappers fought: {bursts} bursts");
    assert!(reloads >= 1, "{bursts} bursts but no soldier reloaded");
}

// ---- BUG-115: Universal Carrier packages ---------------------------------------------------

#[test]
fn bug115_carrier_lists_vickers_and_wasp_mutually_exclusive() {
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    let uc = w.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
    {
        let s = w.squads.get_mut(&uc).unwrap();
        s.retail_squad = "universal_carrier_squad_mp".into();
    }
    put(&mut w, uc, 0.0, 0.0);
    let views = w.squad_entity_upgrades(uc);
    let stems: Vec<&str> = views.iter().map(|v| v.spec.stem.as_str()).collect();
    assert_eq!(stems, vec![UC_VICKERS_STEM, UC_WASP_STEM]);
    assert!(
        views
            .iter()
            .all(|v| v.locked_reason == Some(crate::abilities::squad_kit_card::UpgradeLockReason::Tech)),
        "Platoon Post first"
    );
    assert!(!w.purchase_squad_kit_upgrade(0, uc, UC_WASP_STEM));

    w.players[0].unlocked_platoon_post = true;
    let views = w.squad_entity_upgrades(uc);
    assert!(views.iter().all(|v| v.locked_reason.is_none()));
    assert_eq!(
        (views[0].spec.cost_mun, views[1].spec.cost_mun),
        (UC_VICKERS_COST_MUN, UC_WASP_COST_MUN)
    );

    // Other squads list neither.
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(
        w.squad_entity_upgrades(inf)
            .iter()
            .all(|v| !is_uc_upgrade_stem(&v.spec.stem))
    );

    // A passenger rides until the Wasp is fitted.
    let tommies = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, tommies, 2.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::BoardTransport {
            squad_id: tommies,
            transport_id: uc,
        }],
    );
    steps(&mut w, 3.0);
    let rode = w.squads[&tommies].boarded_in.is_some();

    let mun = w.players[0].resources.munitions;
    let bren = w.squads[&uc].weapon.clone();
    let armor = w.squads[&uc].armor_front;
    w.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: uc,
            upgrade_stem: UC_WASP_STEM.into(),
        }],
    );
    assert!((w.players[0].resources.munitions - (mun - UC_WASP_COST_MUN)).abs() < 0.01);
    let views = w.squad_entity_upgrades(uc);
    assert!(views[1].in_progress && !views[1].installed);
    assert_eq!(
        views[0].locked_reason,
        Some(crate::abilities::squad_kit_card::UpgradeLockReason::MutuallyExclusive),
        "queued Wasp excludes Vickers"
    );
    assert!(
        !w.purchase_squad_kit_upgrade(0, uc, UC_VICKERS_STEM),
        "include_queued: no second package"
    );
    assert!(
        !w.squads[&uc]
            .installed_upgrades
            .iter()
            .any(|s| s == UC_WASP_STEM),
        "fitted on completion, not at purchase"
    );
    if rode {
        assert!(
            w.squads[&tommies].boarded_in.is_some(),
            "the hold stays on while the Wasp is fitted"
        );
    }
    steps(&mut w, UC_UPGRADE_SECS + 0.5);
    let sq = &w.squads[&uc];
    assert!(sq.installed_upgrades.iter().any(|s| s == UC_WASP_STEM));
    assert_eq!(
        sq.weapon.weapon_stem, "universal_carrier_ronson_flamethrower_system_mp",
        "the Wasp replaces the Bren"
    );
    assert_ne!(sq.weapon.weapon_stem, bren.weapon_stem);
    assert!((sq.armor_front - (armor + 1.2)).abs() < 0.01, "armor +1.2");
    assert!(
        sq.retail_visuals
            .upgrade_states
            .iter()
            .any(|(u, s)| u == UC_WASP_STEM && s.machine == "variant" && s.state == "flamer")
    );
    assert!(
        w.squads[&tommies].boarded_in.is_none(),
        "the hold is off once fitted"
    );
    let views = w.squad_entity_upgrades(uc);
    assert!(views[1].installed && views[1].progress == 1.0);
    assert_eq!(
        views[0].locked_reason,
        Some(crate::abilities::squad_kit_card::UpgradeLockReason::MutuallyExclusive)
    );
    w.apply_commands(
        0,
        &[SimCommand::BoardTransport {
            squad_id: tommies,
            transport_id: uc,
        }],
    );
    steps(&mut w, 3.0);
    assert!(
        w.squads[&tommies].boarded_in.is_none(),
        "a Wasp carrier carries no one"
    );

    // The Vickers K is a second gun beside the Bren.
    let uc2 = w.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
    w.squads.get_mut(&uc2).unwrap().retail_squad = "universal_carrier_squad_mp".into();
    put(&mut w, uc2, 40.0, 0.0);
    let primary = w.squads[&uc2].weapon.weapon_stem.clone();
    assert!(w.purchase_squad_kit_upgrade(0, uc2, UC_VICKERS_STEM));
    steps(&mut w, UC_UPGRADE_SECS + 0.5);
    let sq = &w.squads[&uc2];
    assert_eq!(sq.weapon.weapon_stem, primary, "the Bren stays");
    assert_eq!(
        sq.slot_weapons
            .iter()
            .filter(|s| s.weapon.weapon_stem == "vickers_k_universal_carrier")
            .count(),
        1
    );
    assert_eq!(
        w.squad_entity_upgrades(uc2)[1].locked_reason,
        Some(crate::abilities::squad_kit_card::UpgradeLockReason::MutuallyExclusive)
    );
}

#[test]
fn bug115_live_carrier_packages_match_the_archive() {
    let Some((l, mut w)) = live_pair(Faction::British, Faction::Wehrmacht) else {
        return;
    };
    let ebps = strings(&l.rgd(&l.ebps["universal_carrier_mp"]).root);
    assert!(
        ebps.iter().any(|s| s == UC_VICKERS_STEM) && ebps.iter().any(|s| s == UC_WASP_STEM),
        "entity upgrades"
    );
    for (stem, mun, weapon) in [
        (
            UC_VICKERS_STEM,
            UC_VICKERS_COST_MUN,
            "vickers_k_universal_carrier",
        ),
        (
            UC_WASP_STEM,
            UC_WASP_COST_MUN,
            "universal_carrier_ronson_flamethrower_system_mp",
        ),
    ] {
        let path = format!("attrib/upgrade/british/items/{stem}.rgd");
        assert_eq!(
            f32_at(&l, &path, &["upgrade_bag", "time_cost", "cost", "munition"]),
            mun,
            "{stem}"
        );
        assert_eq!(
            f32_at(&l, &path, &["upgrade_bag", "time_cost", "time_seconds"]),
            UC_UPGRADE_SECS,
            "{stem}"
        );
        let all = strings(&l.rgd(&path).root);
        assert!(all.iter().any(|s| s == weapon), "{stem} fits {weapon}");
        assert!(
            all.iter().any(|s| s == "british_building_1_mp"),
            "{stem}: Platoon Command Post"
        );
        let other = if stem == UC_WASP_STEM {
            UC_VICKERS_STEM
        } else {
            UC_WASP_STEM
        };
        assert!(all.iter().any(|s| s == other), "{stem} excludes {other}");
        let hold = l
            .rgd(&path)
            .root
            .get_path(&["upgrade_bag", "actions", "enable_hold_action", "switch_on"])
            .cloned();
        assert!(
            matches!(hold, Some(RgdValue::Bool(false))),
            "{stem} turns the hold off: {hold:?}"
        );
        assert_eq!(uc_upgrade_spec(stem).unwrap().cost_mun, mun);
    }
    // Weapon numbers against the loader's reading of the live files.
    for (path, ours) in [
        (
            "attrib/weapon/british/flame_throwers/universal_carrier_ronson_flamethrower_system_mp.rgd",
            wasp_weapon(&WeaponStats::default()),
        ),
        (
            "attrib/weapon/british/small_arms/machine_gun/light_machine_gun/vickers_k_universal_carrier.rgd",
            vickers_k_weapon(&WeaponStats::default()),
        ),
    ] {
        let mut live = WeaponStats::default();
        crate::stats::patch_weapon_from_rgd(&l.vfs, path, &mut live, true);
        assert_eq!(ours.damage, live.damage, "{path} damage");
        assert_eq!(ours.range_far, live.range_far, "{path} range");
        assert_eq!(ours.mag_size, live.mag_size, "{path} clip");
        assert!(
            (ours.reload_secs - live.reload_secs).abs() < 0.01,
            "{path} reload"
        );
        assert!(
            (ours.cooldown_secs - live.cooldown_secs).abs() < 0.01,
            "{path} cooldown"
        );
        assert_cover(
            &ours.cover_table.heavy,
            &live.cover_table.heavy,
            &format!("{path} heavy cover"),
        );
        assert_cover(
            &ours.cover_table.light,
            &live.cover_table.light,
            &format!("{path} light cover"),
        );
        assert_cover(
            &ours.cover_table.garrison,
            &live.cover_table.garrison,
            &format!("{path} garrison cover"),
        );
        assert_cover(
            &ours.cover_table.negative,
            &live.cover_table.negative,
            &format!("{path} open ground"),
        );
    }
    // Both fire in the live sim.
    w.players[0].unlocked_platoon_post = true;
    let uc = spawn_stem(&mut w, 0, "universal_carrier_squad_mp");
    put(&mut w, uc, 0.0, 0.0);
    assert!(w.purchase_squad_kit_upgrade(0, uc, UC_VICKERS_STEM));
    steps(&mut w, UC_UPGRADE_SECS + 0.5);
    let (shots, dmg) = engage(&mut w, uc, 20.0, 15.0);
    assert!(
        shots
            .iter()
            .any(|(s, n)| s == "vickers_k_universal_carrier" && *n > 0),
        "{shots:?}"
    );
    assert!(dmg > 0.0);
}

// ---- BUG-117: anti-tank gun carriage ------------------------------------------------------

#[test]
fn bug117_live_at_guns_roll_on_their_carriage_rates_and_mg_teams_do_not() {
    let Some((l, w)) = live_pair(Faction::Wehrmacht, Faction::Soviet) else {
        return;
    };
    for (sbps, ebps) in [
        ("pak40_75mm_at_gun_squad_mp", "pak40_75mm_at_gun_mp"),
        ("brit_6_pounder_at_gun_squad_mp", "brit_6_pounder_at_gun_mp"),
        (
            "m1942_zis-3_76mm_at_gun_squad_mp",
            "m1942_76mm_divisional_gun_zis-3_mp",
        ),
        ("m1_57mm_at_gun_squad_mp", "m1_57mm_antitank_gun_mp"),
        (
            "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
            "raketenwerfer43_88mm_puppchen_antitank_gun_mp",
        ),
    ] {
        let path = &l.ebps[ebps];
        let mv = |k: &str| f32_at(&l, path, &["moving_ext", k]);
        // Relic's `-1` means the engine default; the Pak 40's 3.0 / 4.0 stand in for it.
        let acc = if mv("acceleration") < 0.0 {
            3.0
        } else {
            mv("acceleration")
        };
        let dec = if mv("deceleration") < 0.0 {
            4.0
        } else {
            mv("deceleration")
        };
        let bp = w
            .stats
            .retail_unit_blueprint(sbps)
            .unwrap_or_else(|| panic!("{sbps}"));
        assert_eq!(bp.role, SquadRole::AtGun, "{sbps}");
        assert!(
            (bp.speed - mv("speed_max")).abs() < 0.01,
            "{sbps} speed {}",
            bp.speed
        );
        assert_eq!((bp.acceleration, bp.deceleration), (acc, dec), "{sbps}");
        assert_eq!(
            bp.rotation_rate_deg,
            mv("rotation_rate"),
            "{sbps}: carriage turn, not the 870 traverse"
        );
        assert_eq!(mv("rotation_rate_stand"), 870.0);
    }
    // An MG42 team keeps its crew's walk: the gun entity authors no carriage.
    let mg = w
        .stats
        .retail_unit_blueprint("mg42_heavy_machine_gun_squad_mp")
        .unwrap();
    assert_eq!(
        f32_at(&l, &l.ebps["mg42_hmg_mp"], &["moving_ext", "speed_max"]),
        0.0
    );
    assert!(
        mg.acceleration > 5.0,
        "MG42 crew acceleration {}",
        mg.acceleration
    );
}

#[test]
fn bug117_an_at_gun_eases_into_motion_and_turns_at_75_degrees_a_second() {
    let mut w = offline_world(Faction::Wehrmacht, Faction::Soviet);
    let pak = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    {
        let s = &w.squads[&pak];
        assert_eq!((s.acceleration, s.deceleration), (3.0, 4.0));
        assert!((s.rotation_rate_rad - 75f32.to_radians()).abs() < 0.01);
        assert!((s.speed - 3.6).abs() < 0.01);
    }
    put(&mut w, pak, 0.0, 0.0);
    // Facing down its path: since Milestone 57 (BUG-128) a gun more than 30 degrees off its
    // path pivots in place before it rolls. Trails already up (BUG-254, m68 tests).
    w.squads.get_mut(&pak).unwrap().facing_yaw = std::f32::consts::FRAC_PI_2;
    w.squads.get_mut(&pak).unwrap().setup_progress = 0.0;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: pak,
            x: 40.0,
            z: 0.0,
            facing: None,
        }],
    );
    w.step();
    let v1 = w.squads[&pak].cur_speed;
    assert!(v1 <= 3.0 * SIM_DT + 1e-3, "no snap to full speed: {v1}");
    steps(&mut w, 0.5);
    let v = w.squads[&pak].cur_speed;
    assert!(v > v1 && v < 3.6, "still accelerating: {v}");
    steps(&mut w, 2.0);
    assert!((w.squads[&pak].cur_speed - 3.6).abs() < 0.05);

    // About-face: 180 degrees at 75 deg/s takes over two seconds.
    let yaw0 = w.squads[&pak].facing_yaw;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: pak,
            x: -60.0,
            z: 0.0,
            facing: None,
        }],
    );
    w.step();
    let turned = wrap_angle(w.squads[&pak].facing_yaw - yaw0).abs();
    assert!(
        turned <= 75f32.to_radians() * SIM_DT + 1e-3,
        "turned {:.1} deg in a tick",
        turned.to_degrees()
    );

    // An MG team keeps the infantry curve (it packs its gun up before it walks).
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    let s = &w.squads[&mg];
    assert!(
        s.acceleration >= 9.5 && s.deceleration >= 13.0,
        "MG team {} / {}",
        s.acceleration,
        s.deceleration
    );
}

// ---- BUG-118: houses are walls ------------------------------------------------------------

fn house(id: u32, x: f32, z: f32, half_w: f32, half_d: f32, yaw: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: half_w.max(half_d) * std::f32::consts::SQRT_2,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 6,
        num_squad_slots: 1,
        half_w,
        half_d,
        footprint_yaw: yaw,
        ..Default::default()
    }
}

/// Whether any intact house holds a non-garrisoned squad centre or soldier slot.
fn inside_a_house(w: &SimWorld) -> Option<(SquadId, u32, (f32, f32))> {
    for sq in w
        .squads
        .values()
        .filter(|s| s.models > 0 && s.garrisoned_in.is_none())
    {
        let skip = w.pending_garrison.get(&sq.id).copied();
        let pts = std::iter::once((sq.x, sq.z))
            .chain(sq.slot_offsets.iter().map(|o| (sq.x + o.0, sq.z + o.1)));
        for p in pts {
            if let Some(b) = w.world_buildings.iter().find(|b| {
                !b.destroyed && Some(b.id) != skip && b.footprint_contains(p.0, p.1, -0.05)
            }) {
                return Some((sq.id, b.id, p));
            }
        }
    }
    None
}

#[test]
fn bug118_a_rotated_house_is_baked_onto_the_grid_and_reopens_when_destroyed() {
    let mut w = offline_world(Faction::Wehrmacht, Faction::Soviet);
    w.world_buildings.push(house(9001, 0.0, 0.0, 8.0, 4.0, 0.6));
    w.bake_house_nav();
    let (c, s) = (0.6f32.pcos(), 0.6f32.psin());
    // Along the rotated long axis, 7 m out: inside. Along the short axis 7 m: outside.
    assert!(w.nav.is_house_world(7.0 * c, 7.0 * s));
    assert!(
        w.nav
            .is_blocked_world_for(7.0 * c, 7.0 * s, NavAgent::Infantry)
    );
    assert!(!w.nav.is_house_world(-7.0 * s, 7.0 * c));
    let path = w
        .nav
        .find_path_for(-20.0, 0.0, 20.0, 0.0, NavAgent::Infantry);
    let mut from = (-20.0, 0.0);
    for &p in &path {
        for t in 0..=20 {
            let f = t as f32 / 20.0;
            let q = (from.0 + (p.0 - from.0) * f, from.1 + (p.1 - from.1) * f);
            assert!(
                !w.world_buildings[w.world_buildings.len() - 1].footprint_contains(q.0, q.1, -0.25),
                "path cuts the house at {q:?}"
            );
        }
        from = p;
    }
    let n = w.world_buildings.len();
    w.world_buildings[n - 1].destroyed = true;
    w.bake_house_nav();
    assert!(
        !w.nav.is_house_world(7.0 * c, 7.0 * s),
        "a destroyed house opens"
    );
}

#[test]
fn bug118_squads_walk_around_a_house_and_still_garrison_it() {
    let mut w = offline_world(Faction::Wehrmacht, Faction::Soviet);
    let mut b = house(9002, 0.0, 0.0, 6.0, 5.0, 0.3);
    b.door_markers = vec![(0.0, -5.4)];
    w.world_buildings.push(b);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, -25.0, 0.0);
    w.squads.get_mut(&gren).unwrap().hold_fire = true;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gren,
            x: 25.0,
            z: 0.0,
            facing: None,
        }],
    );
    for t in 0..(30 * SIM_TICK_HZ) {
        w.step();
        assert_eq!(inside_a_house(&w), None, "tick {t}");
    }
    assert!(
        dist_sq(w.squads[&gren].x, w.squads[&gren].z, 25.0, 0.0) < 9.0,
        "arrived"
    );

    // A squad dropped inside a wall is pushed out at once.
    let conscripts = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, conscripts, 1.0, 1.0);
    w.squads.get_mut(&conscripts).unwrap().hold_fire = true;
    w.step();
    assert_eq!(inside_a_house(&w), None);

    // Garrison still walks in through the door.
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: gren,
            building_id: 9002,
        }],
    );
    steps(&mut w, 30.0);
    assert_eq!(
        w.squads[&gren].garrisoned_in,
        Some(9002),
        "the garrison order still enters"
    );
}

#[test]
fn bug118_live_maps_no_squad_walks_through_a_house() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (map, query) in [
        ("langres", "(2-4)_langres/langres"),
        ("minsk_pocket", "4p_minsk_pocket_frontline"),
        ("city_17", "8p_coh2_city_17_spring_frontline"),
        ("angoville_farms", "2p_angoville_farms"),
    ] {
        let Ok(scenario) = ScenarioMap::load_from_vfs(&l.vfs, query) else {
            panic!("{map}: {query}")
        };
        let mut w = rich(SimWorld::from_map_with_setup(
            scenario,
            l.db.clone(),
            &MatchSetup {
                seed: 5656,
                players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)],
            },
        ));
        w.bake_house_nav();
        let houses: Vec<WorldBuilding> = w
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .cloned()
            .collect();
        assert!(!houses.is_empty(), "{map} has houses");
        // One squad per house walks straight across it, from one side to the other.
        let mut orders = Vec::new();
        for (i, b) in houses.iter().enumerate() {
            // Along the house, or across it where a hedge or another house is in the way.
            let (hw, hd) = b.footprint_half_extents();
            let (c, s) = (b.footprint_yaw.pcos(), b.footprint_yaw.psin());
            let open = |p: (f32, f32)| !w.nav.is_blocked_world_for(p.0, p.1, NavAgent::Infantry);
            let ways = [(c, s, hw + 12.0), (-s, c, hd + 12.0)];
            let Some((from, to)) = ways
                .map(|(ax, az, r)| ((b.x - ax * r, b.z - az * r), (b.x + ax * r, b.z + az * r)))
                .into_iter()
                .find(|(from, to)| open(*from) && open(*to))
            else {
                continue;
            };
            let id = w
                .spawn_squad((i % 2) as PlayerId, SquadRole::LineInfantry)
                .unwrap();
            put(&mut w, id, from.0, from.1);
            w.squads.get_mut(&id).unwrap().hold_fire = true;
            orders.push((id, to));
            if orders.len() == 10 {
                break;
            }
        }
        assert!(
            orders.len() >= 2,
            "{map}: {} usable crossings",
            orders.len()
        );
        for &(id, to) in &orders {
            let owner = w.squads[&id].owner;
            w.apply_commands(
                owner,
                &[SimCommand::Move {
                    squad_id: id,
                    x: to.0,
                    z: to.1,
                    facing: None,
                }],
            );
        }
        let mut arrived = 0;
        for t in 0..(45 * SIM_TICK_HZ) {
            w.step();
            if let Some(hit) = inside_a_house(&w) {
                panic!(
                    "{map}: tick {t}: squad {} inside house {} at {:?}",
                    hit.0, hit.1, hit.2
                );
            }
        }
        for &(id, to) in &orders {
            if w.squads
                .get(&id)
                .is_some_and(|s| dist_sq(s.x, s.z, to.0, to.1) < 16.0)
            {
                arrived += 1;
            }
        }
        assert!(
            arrived * 10 >= orders.len() * 7,
            "{map}: only {arrived} of {} squads got round",
            orders.len()
        );
    }
}

// ---- BUG-119 / BUG-120: right-click helpers for Lane C -------------------------------------

#[test]
fn bug119_dropped_weapon_at_finds_the_nearest_live_slot_item() {
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    assert_eq!(w.dropped_weapon_at(0.0, 0.0, 5.0), None);
    w.dropped_slot_items.push(DroppedSlotItem {
        id: 71,
        upgrade: SquadUpgrade::Bren,
        x: 3.0,
        z: 0.0,
        ttl_ticks: 100,
    });
    w.dropped_slot_items.push(DroppedSlotItem {
        id: 72,
        upgrade: SquadUpgrade::Piat,
        x: 1.0,
        z: 1.0,
        ttl_ticks: 100,
    });
    w.dropped_slot_items.push(DroppedSlotItem {
        id: 73,
        upgrade: SquadUpgrade::Bren,
        x: 0.5,
        z: 0.0,
        ttl_ticks: 0,
    });
    assert_eq!(
        w.dropped_weapon_at(0.0, 0.0, 5.0),
        Some(72),
        "nearest live one; an expired drop is gone"
    );
    assert_eq!(w.dropped_weapon_at(3.2, 0.0, 1.0), Some(71));
    assert_eq!(w.dropped_weapon_at(20.0, 0.0, 5.0), None);

    // The id it returns is what `PickupSlotItem` takes.
    let tommies = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, tommies, 6.0, 0.0);
    let item = w.dropped_weapon_at(3.0, 0.0, 1.0).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::PickupSlotItem {
            squad_id: tommies,
            item_id: item,
        }],
    );
    steps(&mut w, 10.0);
    assert!(
        w.dropped_slot_items.iter().all(|i| i.id != item),
        "picked up"
    );
    assert!(
        w.squads[&tommies]
            .squad_upgrades
            .contains(&SquadUpgrade::Bren)
    );
}

#[test]
fn bug120_right_click_repair_only_for_damaged_friendly_vehicles_and_buildings() {
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    let sappers = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let tommies = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let enemy_tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, sappers, 0.0, 0.0);
    put(&mut w, tommies, 2.0, 0.0);
    put(&mut w, tank, 10.0, 0.0);
    put(&mut w, enemy_tank, 60.0, 0.0);

    assert!(
        !w.engineer_right_click_repair_target(&[sappers], tank),
        "a whole tank: board or follow, not repair"
    );
    let damage = |w: &mut SimWorld, id: SquadId| {
        let s = w.squads.get_mut(&id).unwrap();
        let hp = s.hp_per_model * 0.6;
        s.model_hps.fill(hp);
        s.current_model_hp = hp;
    };
    damage(&mut w, tank);
    damage(&mut w, enemy_tank);
    assert!(w.engineer_right_click_repair_target(&[sappers], tank));
    assert!(
        w.engineer_right_click_repair_target(&[tommies, sappers], tank),
        "any repairer in the selection"
    );
    assert!(
        !w.engineer_right_click_repair_target(&[tommies], tank),
        "infantry sections cannot repair"
    );
    assert!(
        !w.engineer_right_click_repair_target(&[sappers], enemy_tank),
        "never the enemy's"
    );
    assert!(
        !w.engineer_right_click_repair_target(&[sappers], tommies),
        "infantry are not repaired"
    );
    assert!(!w.engineer_right_click_repair_target(&[], tank));
    assert!(!w.engineer_right_click_repair_target(&[sappers], 9_999_999));
    w.squads.get_mut(&sappers).unwrap().retreating = true;
    assert!(
        !w.engineer_right_click_repair_target(&[sappers], tank),
        "a retreating squad does not repair"
    );
    w.squads.get_mut(&sappers).unwrap().retreating = false;

    // The commands it hands Lane C are the ones the sim accepts.
    let cmds = w.engineer_right_click_repair_commands(&[tommies, sappers], tank);
    assert_eq!(
        cmds,
        vec![SimCommand::RepairVehicle {
            squad_id: sappers,
            target_squad_id: tank
        }]
    );
    let hp0 = w.squads[&tank].total_hp();
    w.apply_commands(0, &cmds);
    steps(&mut w, 15.0);
    assert!(w.squads[&tank].total_hp() > hp0, "the sappers repair it");

    // A damaged friendly building is repaired through `ConstructBuilding`.
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.hp > 0.0)
        .map(|b| b.id)
        .unwrap();
    if !w.squads.contains_key(&hq) {
        assert!(
            !w.engineer_right_click_repair_target(&[sappers], hq),
            "a whole building"
        );
        let b = w.buildings.iter_mut().find(|b| b.id == hq).unwrap();
        b.hp = b.max_hp * 0.5;
        assert_eq!(
            w.engineer_right_click_repair_commands(&[sappers, tommies], hq),
            vec![SimCommand::ConstructBuilding {
                squad_id: sappers,
                building_id: hq
            }]
        );
    }
}
