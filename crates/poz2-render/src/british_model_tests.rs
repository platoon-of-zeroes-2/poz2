//! The drawn models of British pieces.
//!
//! * BUG-228: the Forward Assembly (`brit_forward_hq_mp`) draws its retail `base_fwd_hq`,
//!   not the US fighting position every British bunker fell back to.
//! * BUG-246b / BUG-248c: the Bofors and 17-pounder emplacements stand in their retail
//!   sandbag pits (`pit_small`, `pit_large`) under the camo net.
//! * BUG-247: the stock Sherman Firefly hides its Tulip rails and rockets; the
//!   `firefly_tulip_rocket` upgrade shows them.
//! * BUG-248a: British mines draw the retail `m6_antitank_mine_batch` their ebps animate,
//!   not the Soviet `mine_tm35_planted`.
//! * BUG-248b: Sexton (and Priest) barrage rounds fly as crisp howitzer shells on a high
//!   arc with an artillery impact, not as rockets with smoke trails.
//!
//! Live-archive tests skip cleanly when the retail install is absent.

use super::*;
use crate::units::{
    BRITISH_FORWARD_ASSEMBLY_RGM, BRITISH_PIT_LARGE_RGM, BRITISH_PIT_SMALL_RGM, FIREFLY_TULIP_UPGRADE,
    M6_MINE_BATCH_RGM, M66_RETAIL_KINDS, TULIP_UPGRADE_MACHINE, ToggleCtx, VisualToggle, VisualToggleTag,
    apply_tulip_state, emplacement_pit_art, healthy_structure_strip_visible, m66_retail_rgm,
    parse_healthy_structure_rgm, read_mesh_sets, render_visual_states,
};
use poz2_art::{RgoCondition, RgoMeshSet};
use poz2_rgd::{RgdFile, RgdValue};
use poz2_sim::{ActiveGrenade, GrenadePayload};

const FIREFLY_RGM: &str = "data/art/armies/british/vehicles/sherman_firefly/sherman_firefly.rgm";

fn cond(machine: &str, state: &str, negate: bool) -> RgoCondition {
    RgoCondition { machine: machine.into(), state: Some(state.into()), negate }
}

fn set(name: &str, strips: &[&str], conditions: Vec<RgoCondition>) -> RgoMeshSet {
    RgoMeshSet { name: name.into(), strips: strips.iter().map(|s| s.to_string()).collect(), conditions }
}

pub(crate) fn lib_with(kinds: &[UnitArtKind]) -> UnitRenderLibrary {
    let mut lib = UnitRenderLibrary::default();
    for k in kinds {
        lib.parts.insert(*k, Vec::new());
    }
    lib
}

fn flat_map() -> poz2_map::ScenarioMap {
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
    let start = |x: f32, owner_id| MapPoint { x, y: 0.0, owner_id, ebp_name: "starting_position".into() };
    ScenarioMap {
        vfs_base: "test".into(),
        info: ScenarioInfo {
            scenario_name: "test".into(),
            max_players: 2,
            playable_width: 256.0,
            playable_height: 256.0,
            points: vec![start(-80.0, 0), start(80.0, 1)],
        },
        heightfield: Heightfield {
            width: 2,
            height: 2,
            cell_size: 256.0,
            heights: vec![0.0; 4],
            min_height: 0.0,
            max_height: 0.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid { width: 32, height: 32, cells: vec![0u8; 32 * 32], objects: Vec::new() },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

/// A squad's render visual states with `retail_squad` and `upgrades`.
fn squad_states(retail_squad: &str, upgrades: &[&str]) -> (poz2_sim::SimWorld, poz2_sim::SquadId) {
    let mut w = poz2_sim::SimWorld::from_map(flat_map(), 66);
    let id = w.spawn_squad(0, SquadRole::TankDestroyer).expect("tank");
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = retail_squad.into();
    sq.installed_upgrades.extend(upgrades.iter().map(|u| u.to_string()));
    (w, id)
}

fn shell(role: SquadRole, name: &str, mortar: bool) -> ActiveGrenade {
    ActiveGrenade {
        id: 66,
        owner_team: 0,
        start_x: -40.0,
        start_z: 0.0,
        target_x: 40.0,
        target_z: 10.0,
        fuse_total: 4.0,
        fuse_remaining: 2.0,
        payload: GrenadePayload::Shell { radius_dm: 50, damage: 120 },
        source_player: 0,
        source_name: name.into(),
        source_role: role,
        source_mortar: mortar,
        source_squad: Some(7),
    }
}

// ---------------------------------------------------------------------------------------
// Offline
// ---------------------------------------------------------------------------------------

/// BUG-228: every Forward Assembly blueprint draws `base_fwd_hq`; other bunkers keep their
/// art, and without the mesh the old fighting position stands in.
#[test]
fn m66_bug228_forward_assembly_draws_base_fwd_hq() {
    for ebp in ["brit_forward_hq_mp", "brit_forward_hq_commander_mp", "brit_forward_hq_repair_mp"] {
        assert_eq!(
            construction_art_for_ebp(FieldDefenseKind::Bunker, ebp),
            Some(UnitArtKind::BritishForwardAssembly),
            "{ebp}"
        );
    }
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::Bunker, "soviet_forward_hq_urban_defense_mp"), None);
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::Bunker, "fighting_position_mp"), None);
    // PT-07: the OKW's Flak Emplacement is a gun, not a bunker.
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::Bunker, "flak_emplacement"), Some(UnitArtKind::OkwBaseFlak));
    // The sim lands the Forward Assembly as a bunker.
    assert_eq!(
        poz2_sim::construction_runtime("brit_forward_hq_mp").field_kind(),
        Some(FieldDefenseKind::Bunker)
    );
    assert_eq!(m66_retail_rgm(UnitArtKind::BritishForwardAssembly), Some(BRITISH_FORWARD_ASSEMBLY_RGM));
    assert!(
        PreloadedUnitArt::retail_targets()
            .iter()
            .any(|(k, p)| *k == UnitArtKind::BritishForwardAssembly && *p == BRITISH_FORWARD_ASSEMBLY_RGM)
    );
    // The placement ghost is the retail model too.
    let index = input::retail_construction_index("brit_forward_hq_mp").expect("forward assembly is in the menu");
    let mode = PlacementMode::BuildRetail(index);
    assert_eq!(
        placement_ghost_art(mode, Faction::British, &lib_with(&[UnitArtKind::BritishForwardAssembly])),
        Some(UnitArtKind::BritishForwardAssembly)
    );
    assert_eq!(
        placement_ghost_art(mode, Faction::British, &lib_with(&[])),
        Some(UnitArtKind::FightingPosition),
        "missing mesh: the old stand-in"
    );
}

/// BUG-246b / BUG-248c: the Bofors and the 17-pounder get their retail pits; nothing else
/// does.
#[test]
fn m66_bug246b_248c_bofors_and_17_pounder_stand_in_their_pits() {
    assert_eq!(emplacement_pit_art(FieldDefenseKind::Bofors), Some(UnitArtKind::BritishPitSmall));
    assert_eq!(emplacement_pit_art(FieldDefenseKind::SeventeenPounder), Some(UnitArtKind::BritishPitLarge));
    for k in [
        FieldDefenseKind::Pak43,
        FieldDefenseKind::MortarPit,
        FieldDefenseKind::Bunker,
        FieldDefenseKind::LandMine,
        FieldDefenseKind::Sandbags,
    ] {
        assert_eq!(emplacement_pit_art(k), None, "{k:?}");
    }
    // The guns themselves are still the gun models.
    assert_eq!(
        defense_art_kind(FieldDefenseKind::Bofors, Faction::British, &lib_with(&[])),
        UnitArtKind::BritishBofors
    );
    assert_eq!(
        defense_art_kind(FieldDefenseKind::SeventeenPounder, Faction::British, &lib_with(&[])),
        UnitArtKind::BritishSeventeenPounder
    );
    assert_eq!(m66_retail_rgm(UnitArtKind::BritishPitSmall), Some(BRITISH_PIT_SMALL_RGM));
    assert_eq!(m66_retail_rgm(UnitArtKind::BritishPitLarge), Some(BRITISH_PIT_LARGE_RGM));
}

/// The healthy look of a retail structure: the green net and crates show, damaged nets,
/// debris (`_physics_debug`) and the upgrade flag do not; unnamed strips always show.
#[test]
fn m66_healthy_structure_strips_follow_the_green_damage_state() {
    let sets = vec![
        set("net_healthy", &["dmg00_net_01", "dmg00_net_02"], vec![cond("damage_state", "green", false)]),
        set("net_dmg01", &["dmg01_net_01"], vec![cond("damage_state", "yellow", false)]),
        set(
            "dmg_state_yellow",
            &["dmg01_crate_01"],
            vec![cond("damage_state", "green", false), cond("damage_state", "yellow", false)],
        ),
        set("dmg_state_red", &["dmg02_sandbags_bot"], vec![cond("damage_state", "dead", true)]),
        set(
            "dmg01_debris",
            &["dmg01_debris01"],
            vec![cond("_physics_debug", "debug", false), cond("damage_state", "yellow", false)],
        ),
        set(
            "flag_upgrade",
            &["flag_upgrade", "flagpole_upgrade"],
            vec![cond("upgrade_state", "on", false), cond("damage_state", "dead", true)],
        ),
        set("flag", &["flagpole"], vec![cond("damage_state", "dead", true), cond("upgrade_state", "off", false)]),
    ];
    for shown in ["dmg00_net_01", "DMG00_NET_02", "dmg01_crate_01", "dmg02_sandbags_bot", "flagpole", "pit"] {
        assert!(healthy_structure_strip_visible(shown, &sets), "{shown}");
    }
    for hidden in ["dmg01_net_01", "dmg01_debris01", "flag_upgrade", "flagpole_upgrade"] {
        assert!(!healthy_structure_strip_visible(hidden, &sets), "{hidden}");
    }
}

/// BUG-247: the stock Firefly's `tulip_upgrade` is `off`, so the Tulip sets hide; the
/// `firefly_tulip_rocket` upgrade turns it `on`. Other squads get no Tulip state.
#[test]
fn m66_bug247_firefly_tulips_follow_the_upgrade() {
    let tulip_rack = vec![cond("tulip_upgrade", "on", false), cond("damage_state", "healthy", false)];
    let tulip_rocket = vec![
        cond("main_gun_tulip_left_vis", "on", false),
        cond("tulip_upgrade", "on", false),
        cond("damage_state", "healthy", false),
    ];
    let state = |vs: &poz2_sim::SquadVisualStates| {
        vs.animator_states
            .iter()
            .find(|a| a.machine == TULIP_UPGRADE_MACHINE)
            .map(|a| a.state.clone())
    };
    let ctx = |vs| ToggleCtx { vs, profile: None, has_quad_fifty: false };

    let (w, id) = squad_states("sherman_firefly_squad_mp", &[]);
    let stock = render_visual_states(&w.squads[&id]);
    assert_eq!(state(&stock).as_deref(), Some("off"));
    assert!(!ctx(&stock).set_visible(&tulip_rack));
    assert!(!ctx(&stock).set_visible(&tulip_rocket));
    assert!(!crate::units::tulip_installed(&w.squads[&id]));

    let (w, id) = squad_states("sherman_firefly_squad_mp", &[FIREFLY_TULIP_UPGRADE]);
    let fitted = render_visual_states(&w.squads[&id]);
    assert_eq!(state(&fitted).as_deref(), Some("on"));
    assert!(ctx(&fitted).set_visible(&tulip_rack));
    assert!(ctx(&fitted).set_visible(&tulip_rocket));
    assert!(crate::units::tulip_installed(&w.squads[&id]));

    let (w, id) = squad_states("sherman_squad_mp", &[]);
    assert_eq!(state(&render_visual_states(&w.squads[&id])), None, "not a Firefly");

    // A state the sim already set wins.
    let mut vs = poz2_sim::SquadVisualStates::default();
    vs.animator_states.push(poz2_sim::AnimatorState { machine: TULIP_UPGRADE_MACHINE.into(), state: "on".into() });
    apply_tulip_state(&mut vs, false);
    assert_eq!(state(&vs).as_deref(), Some("on"));
    assert_eq!(vs.animator_states.len(), 1);
}

/// BUG-248a: a British mine (laid or built) draws the retail M6 batch; the Soviet mine
/// keeps its TM-35.
#[test]
fn m66_bug248a_british_mines_draw_the_m6_batch() {
    let brit = poz2_sim::defense_marker_ebp(Faction::British, FieldDefenseKind::LandMine);
    assert_eq!(brit, "brit_mine_mp");
    for ebp in [brit, "brit_mine_commander_mp", "tommy_aef_mine_mp", "aef_mine_riflemen_mp"] {
        assert_eq!(construction_art_for_ebp(FieldDefenseKind::LandMine, ebp), Some(UnitArtKind::M6MineBatch), "{ebp}");
    }
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::LandMine, "soviet_mine_mp"), None);
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::Bunker, "brit_mine_mp"), None);
    assert_eq!(construction_art_for_ebp(FieldDefenseKind::LandMine, "brit_forward_hq_mp"), None);
    assert_eq!(
        poz2_sim::construction_runtime("brit_mine_mp").field_kind(),
        Some(FieldDefenseKind::LandMine)
    );
    assert_eq!(m66_retail_rgm(UnitArtKind::M6MineBatch), Some(M6_MINE_BATCH_RGM));
    assert!(UnitArtKind::M6MineBatch.anchors_to_ground());
    // The ghost of a British mine is the M6 batch too.
    let index = input::retail_construction_index("brit_mine_mp").expect("brit mine is in the menu");
    assert_eq!(
        placement_ghost_art(
            PlacementMode::BuildRetail(index),
            Faction::British,
            &lib_with(&[UnitArtKind::M6MineBatch])
        ),
        Some(UnitArtKind::M6MineBatch)
    );
}

/// BUG-248b: a Sexton barrage round is a howitzer shell on a visible arc, drawn as the crisp
/// steel round with a howitzer trail; it is never a rocket, even when the sim tags it
/// `source_mortar`. Katyushas stay rockets.
#[test]
fn m66_bug248b_sexton_fires_howitzer_shells_not_rockets() {
    use crate::ordnance_flight::{RoundBody, RoundPlan};
    use crate::rounds_in_flight::{ShellTrailKind, shell_trail_kind};
    for mortar in [false, true] {
        for name in ["Sexton SPG", "Artillery Support Group \u{201c}Sexton\u{201d}", "M7B1 Priest"] {
            let mut g = shell(SquadRole::RocketArtillery, name, mortar);
            (g.fuse_total, g.fuse_remaining) = (3.2, 1.6);
            assert!(!is_rocket_artillery_grenade(&g), "{name}");
            assert_eq!(shell_trail_kind(&g), Some(ShellTrailKind::Howitzer), "{name}");
            let plan = RoundPlan::of(&g).unwrap();
            assert_eq!(plan.body, RoundBody::HeavyShell, "{name}");
            let (pose, body, prog) = grenade_flight(&g);
            assert!(matches!(body, GrenadeBody::Shell), "{name}");
            assert!((prog - 0.5).abs() < 0.01, "{prog}");
            assert!(pose.visible && pose.lift >= 12.0, "a howitzer's arc: {}", pose.lift);
            // Out of the muzzle, in sight all the way, onto the target.
            let at = |p: f32| plan.pose(plan.flight.air_secs * (1.0 - p)).0;
            assert!((at(0.0).lift - 1.9).abs() < 1e-3 && at(1.0).lift.abs() < 1e-3);
            assert!((at(1.0).x - 40.0).abs() < 1e-3 && (at(1.0).z - 10.0).abs() < 1e-3);
            for k in 0..=20 {
                assert!(at(k as f32 / 20.0).visible, "{name} at {k}/20");
            }
        }
    }
    let katyusha = shell(SquadRole::RocketArtillery, "BM-13 Katyusha", false);
    assert!(is_rocket_artillery_grenade(&katyusha));
    assert!(matches!(grenade_flight(&katyusha).1, GrenadeBody::Rocket));

    // The impact is the heavy artillery tier (dirt blast, shockwave), not a rocket salvo.
    use poz2_sim::combat::ordnance_classes::{classify_ordnance, OrdnanceClass};
    for name in ["Sexton SPG", "sexton_spg_25_pounder_mp", "Artillery Support Group \u{201c}Sexton\u{201d}"] {
        assert_eq!(
            classify_ordnance(name, Some(GrenadePayload::Shell { radius_dm: 50, damage: 120 }), 120.0, 5.0),
            OrdnanceClass::HeavyArtillery,
            "{name}"
        );
    }
    assert!(
        battle_fx::explosion_tier_scale(OrdnanceClass::HeavyArtillery)
            > battle_fx::explosion_tier_scale(OrdnanceClass::RocketSalvo)
    );
}

// ---------------------------------------------------------------------------------------
// Live archives (skip without the retail install)
// ---------------------------------------------------------------------------------------

pub(crate) fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// `data/art/<animator>.rgm` of the live ebps `stem`.
pub(crate) fn ebps_animator_rgm(vfs: &poz2_vfs::Vfs, stem: &str) -> String {
    let suffix = format!("/{stem}.rgd");
    let path = vfs
        .iter()
        .find(|e| e.vfs_path.starts_with("attrib/ebps/") && e.vfs_path.ends_with(&suffix))
        .map(|e| e.vfs_path.clone())
        .unwrap_or_else(|| panic!("no live ebps {stem}"));
    let rgd = RgdFile::parse(&vfs.read(&path).expect("read ebps")).expect("parse ebps");
    let animator = rgd
        .root
        .get_path(&["entity_blueprint_ext", "animator"])
        .and_then(RgdValue::as_str)
        .unwrap_or_else(|| panic!("{stem} has no animator"));
    format!("data/art/{}.rgm", animator.replace('\\', "/").to_ascii_lowercase())
}

/// Strip names of `rgm` that `keep` keeps.
fn kept_strips(bytes: &[u8], keep: impl Fn(&str) -> bool) -> Vec<String> {
    let names = std::cell::RefCell::new(Vec::<String>::new());
    let _ = poz2_art::RgmModel::parse_with_strip_filter(bytes, |n| {
        if keep(n) {
            names.borrow_mut().push(n.to_ascii_lowercase());
        }
        false
    });
    names.into_inner()
}

/// The live ebps of each piece animates the model this build draws for it.
#[test]
fn m66_live_ebps_animate_the_drawn_models() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    for (stem, want) in [
        ("brit_forward_hq_mp", BRITISH_FORWARD_ASSEMBLY_RGM),
        ("brit_forward_hq_commander_mp", BRITISH_FORWARD_ASSEMBLY_RGM),
        ("brit_emplacement_small", BRITISH_PIT_SMALL_RGM),
        ("brit_17_pounder_pit_mp", BRITISH_PIT_LARGE_RGM),
        ("brit_17_pounder_gun_mp", "data/art/armies/british/weapons/17_pounder/17_pounder.rgm"),
        ("brit_mine_mp", M6_MINE_BATCH_RGM),
        ("brit_mine_commander_mp", M6_MINE_BATCH_RGM),
        ("tommy_aef_mine_mp", M6_MINE_BATCH_RGM),
        ("soviet_mine_mp", "data/art/armies/soviet/structures/mine_tm35_planted/mine_tm35_planted.rgm"),
    ] {
        assert_eq!(ebps_animator_rgm(&vfs, stem), want, "{stem}");
        assert!(vfs.get(want).is_some(), "{want} is in the archives");
    }
    // `pit_small.abp` hangs the Bofors in its pit.
    let abp = String::from_utf8_lossy(
        &vfs.read("data/art/armies/british/structures/pit_small/pit_small.abp").expect("pit_small.abp"),
    )
    .to_ascii_lowercase();
    assert!(abp.contains("\"pit_small\"") && abp.contains("weapons\\\\bofors\\\\bofors"), "{abp}");
}

/// The M66 models load in their healthy look: the pits keep their sandbags and camo nets,
/// the Forward Assembly its tent, netting and stock flagpole (not the upgrade flag).
#[test]
fn m66_live_pits_nets_forward_assembly_and_mine_load() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    for (path, must, must_not) in [
        (BRITISH_PIT_SMALL_RGM, &["dmg00_net_01", "dmg00_net_02", "dmg00_sandbags_top"][..], &[][..]),
        (BRITISH_PIT_LARGE_RGM, &["dmg00_net", "dmg00_sandbags_top"][..], &[][..]),
        (
            BRITISH_FORWARD_ASSEMBLY_RGM,
            &["geo_dmg_00_tent", "geo_netting_dmg00", "geo_sandbags_top", "flagpole"][..],
            &["flag_upgrade", "flagpole_upgrade"][..],
        ),
    ] {
        let bytes = vfs.read(path).expect(path);
        let sets = read_mesh_sets(&vfs, path);
        assert!(!sets.is_empty(), "{path} has .rgo sets");
        let kept = kept_strips(&bytes, |n| healthy_structure_strip_visible(n, &sets));
        for s in must {
            assert!(kept.iter().any(|k| k == s), "{path}: {s} shows ({kept:?})");
        }
        for s in must_not {
            assert!(!kept.iter().any(|k| k == s), "{path}: {s} hidden ({kept:?})");
        }
        let model = parse_healthy_structure_rgm(&bytes, &sets).expect(path);
        assert!(!model.submeshes.is_empty(), "{path}");
        let mats: Vec<String> = model.materials.keys().map(|m| m.to_ascii_lowercase()).collect();
        if path != BRITISH_FORWARD_ASSEMBLY_RGM {
            assert!(mats.iter().any(|m| m.contains("sandbags")), "{path}: {mats:?}");
        }
    }

    let mut art = PreloadedUnitArt::load_targets(
        &vfs,
        M66_RETAIL_KINDS.iter().filter_map(|&k| m66_retail_rgm(k).map(|p| (k, p))),
    );
    for k in M66_RETAIL_KINDS {
        assert!(art.models.contains_key(&k), "{k:?} loads");
    }
    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let mut images = Assets::<Image>::default();
    let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
    let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
    let size = |k: UnitArtKind| {
        let (mn, mx) = lib.bounds[&k];
        mx - mn
    };
    for k in M66_RETAIL_KINDS {
        assert!(lib.parts.get(&k).is_some_and(|p| !p.is_empty()), "{k:?} has parts");
    }
    // The pits circle their guns: about 11-13 m (small) and 14-17 m (large) across.
    let small = size(UnitArtKind::BritishPitSmall);
    let large = size(UnitArtKind::BritishPitLarge);
    assert!((9.0..15.0).contains(&small.x) && (9.0..15.0).contains(&small.z), "pit_small {small}");
    assert!((12.0..19.0).contains(&large.x) && (12.0..19.0).contains(&large.z), "pit_large {large}");
    assert!(large.x > small.x, "the 17-pounder pit is the larger");
    // The Forward Assembly is a tent camp, not a 3 m fighting position.
    let fwd = size(UnitArtKind::BritishForwardAssembly);
    assert!(fwd.x > 7.0 && fwd.z > 5.0 && fwd.y > 3.0, "base_fwd_hq {fwd}");
    // The British mine batch is the M6 batch (about 2.7 x 3.1 m), flat on the ground.
    let mine = size(UnitArtKind::M6MineBatch);
    assert!((2.2..3.6).contains(&mine.x) && (2.5..3.8).contains(&mine.z) && mine.y < 0.5, "m6 {mine}");
}

/// BUG-247 live: the Firefly's `.rgo` Tulip sets read `tulip_upgrade`, split out as
/// rocket-rack toggles that hide on the stock tank and show once the upgrade is fitted.
#[test]
fn m66_live_firefly_tulip_parts_toggle_with_the_upgrade() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let sets = read_mesh_sets(&vfs, FIREFLY_RGM);
    let tulip: Vec<&RgoMeshSet> = sets.iter().filter(|s| s.strips.iter().any(|n| n.contains("tulip"))).collect();
    let names: Vec<&str> = tulip.iter().flat_map(|s| s.strips.iter().map(String::as_str)).collect();
    for want in ["geo_tulip_rack", "geo_tulip_left", "geo_tulip_right"] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    for s in &tulip {
        assert!(s.conditions.iter().any(|c| c.machine == TULIP_UPGRADE_MACHINE), "{}", s.name);
    }
    let (w, stock_id) = squad_states("sherman_firefly_squad_mp", &[]);
    let (w2, fitted_id) = squad_states("sherman_firefly_squad_mp", &[FIREFLY_TULIP_UPGRADE]);
    let stock_vs = render_visual_states(&w.squads[&stock_id]);
    let fitted_vs = render_visual_states(&w2.squads[&fitted_id]);
    let stock = ToggleCtx::for_squad(&w.squads[&stock_id], &stock_vs);
    let fitted = ToggleCtx::for_squad(&w2.squads[&fitted_id], &fitted_vs);
    for s in &tulip {
        assert!(!stock.set_visible(&s.conditions), "stock Firefly hides {}", s.name);
        assert!(fitted.set_visible(&s.conditions), "Tulip Firefly shows {}", s.name);
    }
    // Uploaded, the Tulips are rocket-rack toggle parts of the hull.
    let mut art = PreloadedUnitArt::load_targets(&vfs, [(UnitArtKind::BritishFirefly, FIREFLY_RGM)]);
    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let mut images = Assets::<Image>::default();
    let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
    let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
    let racks: Vec<&VisualToggle> = lib.part_meta[&UnitArtKind::BritishFirefly]
        .iter()
        .filter_map(|m| m.toggle.as_deref())
        .filter(|t| matches!(t, VisualToggle::Sets { tag: VisualToggleTag::RocketRack, .. }))
        .collect();
    assert!(!racks.is_empty(), "Tulip parts are split out as toggles");
    for t in racks {
        assert!(!t.visible(&stock), "stock Firefly: no Tulip part");
        assert!(t.visible(&fitted), "Tulip Firefly: every Tulip part");
    }
}
