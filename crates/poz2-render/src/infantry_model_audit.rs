//! The five-army model, upgrade and handheld audit against the live
//! archives. Every foot and crew squad of the 163 playable `sbps` is followed from its
//! `squad_loadout_ext/unit_list` to each soldier's `ebps` `entity_blueprint_ext/animator`
//! (an `.abp` animator resolved to the meshes it names) and its `combat_ext` hardpoint
//! weapon, then checked against what the client draws: [`UnitArtKind::for_retail_squad`]
//! under every role the sim may give the squad, [`retail_slot_body`] for mixed squads and
//! [`UnitArtKind::rifle_for_infantry`] for the weapon in hand.

use crate::gui::squad_asset_audit::{ALL_SQUAD_ROLES, RETAIL_SQUAD_ASSETS, RetailMeshClass};
use crate::units::{
    M62_RETAIL_KINDS, PreloadedUnitArt, UnitArtKind, m62_retail_rgm, retail_foot_body, retail_rgm_of,
    retail_slot_body,
};
use poz2_rgd::{RgdFile, RgdTable, RgdValue};
use poz2_sim::SquadRole;
use std::collections::{BTreeSet, HashMap};

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn norm(p: &str) -> String {
    let mut s = p.replace('\\', "/").to_ascii_lowercase();
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s
}

/// `stem -> attrib path` of every `.rgd` under `attrib/<dir>/`.
fn attrib_index(vfs: &poz2_vfs::Vfs, dir: &str) -> HashMap<String, String> {
    let prefix = format!("attrib/{dir}/");
    vfs.iter()
        .filter(|e| e.vfs_path.starts_with(&prefix) && e.vfs_path.ends_with(".rgd"))
        .map(|e| {
            let stem = e.vfs_path.rsplit('/').next().unwrap().trim_end_matches(".rgd").to_string();
            (stem, e.vfs_path.clone())
        })
        .collect()
}

fn parse(vfs: &poz2_vfs::Vfs, path: &str) -> Option<RgdFile> {
    RgdFile::parse(&vfs.read(path).ok()?).ok()
}

/// The `.rgm` files an animator (`armies\soviet\soldiers\conscript\conscript_newrifle`)
/// draws: `data/art/<animator>.rgm` itself, else the local meshes its `.abp` lists
/// (`-- Main Mesh` entries such as `"conscript"` or `"partisan_male_01\\partisan_male_01"`;
/// shared `..\\` gear and `.abp` includes are skipped).
pub(crate) fn animator_meshes(vfs: &poz2_vfs::Vfs, animator: &str) -> BTreeSet<String> {
    let base = format!("data/art/{}", norm(animator));
    let direct = format!("{base}.rgm");
    if vfs.get(&direct).is_some() {
        return BTreeSet::from([direct]);
    }
    let dir = base.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let Ok(bytes) = vfs.read(&format!("{base}.abp")) else {
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("--"))
        .flat_map(|l| l.split('"').skip(1).step_by(2).map(str::to_string).collect::<Vec<_>>())
        .filter(|q| !q.starts_with("..") && !q.ends_with(".abp") && !q.is_empty())
        .map(|q| format!("{dir}/{}.rgm", norm(&q)))
        .filter(|p| vfs.get(p).is_some())
        .collect()
}

/// One soldier type of a live squad loadout.
struct LiveSoldier {
    ebps: String,
    count: i32,
    meshes: BTreeSet<String>,
    weapons: Vec<String>,
}

fn find_str<'a>(t: &'a RgdTable, key: &str, out: &mut Vec<&'a str>) {
    if let Some(w) = t.get(key).and_then(RgdValue::as_str).filter(|w| !w.is_empty()) {
        out.push(w);
    }
    for e in &t.entries {
        if let RgdValue::Table(c) | RgdValue::List(c) = &e.value {
            find_str(c, key, out);
        }
    }
}

fn live_soldiers(vfs: &poz2_vfs::Vfs, ebps: &HashMap<String, String>, sbps_path: &str) -> Vec<LiveSoldier> {
    let Some(rgd) = parse(vfs, sbps_path) else { return Vec::new() };
    let Some(list) = rgd.root.get_path(&["squad_loadout_ext", "unit_list"]).and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in &list.entries {
        let Some(t) = entry.value.as_table() else { continue };
        let count = t.get("num").and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|i| i as f32))).unwrap_or(0.0);
        let Some(stem) = t.get("type").and_then(RgdValue::as_str).map(|s| norm(s).rsplit('/').next().unwrap().to_string())
        else {
            continue;
        };
        let Some(e) = ebps.get(&stem).and_then(|p| parse(vfs, p)) else { continue };
        let animator = e
            .root
            .get_path(&["entity_blueprint_ext", "animator"])
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        let mut weapons = Vec::new();
        if let Some(c) = e.root.get("combat_ext").and_then(RgdValue::as_table) {
            find_str(c, "weapon", &mut weapons);
        }
        out.push(LiveSoldier {
            ebps: stem,
            count: count.round() as i32,
            meshes: animator_meshes(vfs, animator),
            weapons: weapons.into_iter().map(str::to_string).collect(),
        });
    }
    out
}

/// Whether the handheld `kind` is the retail weapon `stem` fires (family match: a Kar 98k
/// is the Ostheer or the OKW mesh).
fn handheld_matches(kind: UnitArtKind, stem: &str) -> bool {
    use UnitArtKind as K;
    let s = stem.to_ascii_lowercase();
    let has = |k: &str| s.contains(k);
    let want: &[UnitArtKind] = if has("nagant_m1895") {
        &[K::SovietNagant]
    } else if has("luger_p08_9mm") {
        &[K::GermanLuger]
    } else if has("m1911") {
        &[K::UsfM1911]
    } else if has("mosin_nagant_sniper") {
        &[K::SovietMosinSniper]
    } else if has("mosin") {
        &[K::SovietRifle]
    } else if has("svt") {
        &[K::SovietSvt]
    } else if has("ppsh") {
        &[K::SovietPpsh]
    } else if has("g43_sniper") {
        &[K::GermanSniperRifle]
    } else if has("kar_98k") {
        &[K::GermanRifle, K::OkwRifle]
    } else if has("mp44") {
        &[K::GermanStg44, K::OkwStg44]
    } else if has("mp40") {
        &[K::GermanMp40]
    } else if has("grease_gun") {
        &[K::UsfGreaseGun]
    } else if has("thompson") {
        &[K::UsfThompson]
    } else if has("carbine") {
        &[K::UsfCarbine]
    } else if has("garand") {
        &[K::UsfRifle]
    } else if has("boys_at_rifle") {
        &[K::BritishBoysRifle]
    } else if has("lee_enfield") {
        &[K::BritishRifle]
    } else if has("sten") {
        &[K::BritishSten]
    } else {
        return false;
    };
    want.contains(&kind)
}

/// Every role the sim may hand a foot or crew squad (base roster, doctrine path, recrew).
const FOOT_AND_CREW_ROLES: [SquadRole; 7] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
];

fn rgm_of(kind: UnitArtKind) -> &'static str {
    retail_rgm_of(kind).unwrap_or("<none>")
}

/// Offline: every foot and crew squad of the 163 has a body in the table, and the body
/// it draws never depends on the role the sim gave it (the M62 role-fallback bugs).
#[test]
fn m62_every_foot_and_crew_squad_draws_its_table_body_under_every_role() {
    let mut wrong = Vec::new();
    let mut checked = 0usize;
    for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class != RetailMeshClass::Vehicle) {
        let base = retail_foot_body(row.sbps).unwrap_or_else(|| panic!("{} has no M62 body", row.sbps));
        assert!(base.is_infantry(), "{} -> {base:?}", row.sbps);
        assert!(retail_rgm_of(base).is_some(), "{base:?} has no retail mesh");
        for role in FOOT_AND_CREW_ROLES {
            let got = UnitArtKind::for_retail_squad(row.faction.code(), role, row.sbps, row.screen_name);
            checked += 1;
            if rgm_of(got) != rgm_of(base) {
                wrong.push(format!("{} {role:?}: {got:?} {}, want {base:?} {}", row.sbps, rgm_of(got), rgm_of(base)));
            }
        }
    }
    assert!(checked >= 75 * FOOT_AND_CREW_ROLES.len(), "{checked}");
    assert!(wrong.is_empty(), "{} role-dependent bodies:\n{}", wrong.len(), wrong.join("\n"));
}

/// Offline: the regressions this milestone fixed, by name.
#[test]
fn m62_named_body_and_weapon_fixes() {
    use UnitArtKind as K;
    let body = |code: &str, role: SquadRole, sbps: &str, name: &str| K::for_retail_squad(code, role, sbps, name);
    // Role fallbacks that drew another unit.
    assert_eq!(body("soviet", SquadRole::EliteInfantry, "conscript_squad_mp", "Conscript Infantry Squad"), K::SovietInfantry);
    assert_eq!(body("aef", SquadRole::EliteInfantry, "riflemen_squad_mp", "Riflemen"), K::UsfInfantry);
    assert_eq!(body("aef", SquadRole::EliteInfantry, "rear_echelon_squad_mp", "Rear Echelon Troops"), K::UsfRearEchelon);
    assert_eq!(body("west_german", SquadRole::EliteInfantry, "volksgrenadier_squad_mp", "Volksgrenadiers"), K::OkwInfantry);
    assert_eq!(body("british", SquadRole::EliteInfantry, "tommy_squad_mp", "Infantry Section"), K::BritishInfantry);
    assert_eq!(body("german", SquadRole::EliteInfantry, "grenadier_squad_mp", "Grenadiers"), K::GermanInfantry);
    // Bodies the client never loaded.
    assert_eq!(body("soviet", SquadRole::EliteInfantry, "guards_airbourne_mp", "Guards Airbourne"), K::SovietAirborneGuards);
    assert_eq!(body("soviet", SquadRole::EliteInfantry, "guards_troops_assault_mp", ""), K::SovietAssaultGuards);
    assert_eq!(body("soviet", SquadRole::EliteInfantry, "partisans_smg_mp", "Partisan Troops"), K::SovietPartisanSmg);
    assert_eq!(body("soviet", SquadRole::MachineGun, "m1910_maxim_heavy_machine_gun_squad_mp", ""), K::SovietMgCrew);
    assert_eq!(body("soviet", SquadRole::AtGun, "m1942_zis-3_76mm_at_gun_squad_mp", ""), K::SovietAtCrew);
    assert_eq!(body("soviet", SquadRole::Mortar, "pm-82_41_mortar_squad_mp", ""), K::SovietMortarCrew);
    assert_eq!(body("german", SquadRole::EliteInfantry, "assault_grenadier_squad_mp", ""), K::GermanAssaultGrenadier);
    assert_eq!(body("german", SquadRole::EliteInfantry, "ostruppen_squad_mp", ""), K::GermanOstruppen);
    assert_eq!(body("german", SquadRole::Mortar, "howitzer_105mm_le_fh18_artillery_mp", ""), K::GermanAtCrew);
    assert_eq!(body("west_german", SquadRole::EliteInfantry, "panzerfusilier_squad_mp", ""), K::OkwPanzerfusilier);
    assert_eq!(body("west_german", SquadRole::EliteInfantry, "jaeger_light_infantry_recon_squad_mp", ""), K::OkwJaegerLight);
    assert_eq!(body("west_german", SquadRole::MachineGun, "mg34_heavy_machine_gun_squad_mp", ""), K::OkwHmgCrew);
    assert_eq!(body("aef", SquadRole::Pioneer, "assault_engineer_squad_mp", ""), K::UsfAssaultEngineer);
    assert_eq!(body("aef", SquadRole::EliteInfantry, "riflemen_cavalry_squad_mp", ""), K::UsfCavalryRifleman);
    assert_eq!(body("aef", SquadRole::MachineGun, "m1_75mm_pack_howitzer_squad_mp", ""), K::UsfInfantry);
    assert_eq!(body("british", SquadRole::EliteInfantry, "tommy_squad_raid_mp", "Raid Section"), K::BritishRaidSection);
    // Weapon packages keep their same-mesh body.
    assert_eq!(body("soviet", SquadRole::LineInfantry, "conscript_squad_mp", "Conscript Infantry Squad (DP-28)"), K::SovietDp28Squad);
    assert_eq!(body("soviet", SquadRole::LineInfantry, "conscript_squad_mp", "Conscript Infantry Squad (PTRS-41)"), K::SovietInfantry);
    assert_eq!(body("german", SquadRole::LineInfantry, "grenadier_squad_mp", "Grenadiers (LMG42)"), K::GermanGrenadierLmg);
    assert_eq!(body("aef", SquadRole::LineInfantry, "riflemen_squad_mp", "Riflemen (BAR)"), K::UsfRifleBar);
    assert_eq!(body("british", SquadRole::LineInfantry, "tommy_squad_mp", "Infantry Section (Bren)"), K::BritishSectionBren);
    assert_eq!(body("west_german", SquadRole::LineInfantry, "volksgrenadier_squad_mp", "Volksgrenadiers (StG44)"), K::OkwVolksStg);
    // Handhelds.
    assert_eq!(K::SovietCommissar.rifle_for_infantry(), Some(K::SovietNagant));
    assert_eq!(K::UsfParatrooper.rifle_for_infantry(), Some(K::UsfCarbine));
    assert_eq!(K::UsfRanger.rifle_for_infantry(), Some(K::UsfRifle));
    assert_eq!(K::UsfCaptain.rifle_for_infantry(), Some(K::UsfThompson));
    assert_eq!(K::UsfMajor.rifle_for_infantry(), Some(K::UsfM1911));
    assert_eq!(K::GermanStormtrooper.rifle_for_infantry(), Some(K::GermanMp40));
    assert_eq!(K::GermanHmgCrew.rifle_for_infantry(), Some(K::GermanMp40));
    assert_eq!(K::BritishSniper.rifle_for_infantry(), Some(K::BritishBoysRifle));
    assert_eq!(K::UsfAssaultEngineer.rifle_for_infantry(), Some(K::UsfGreaseGun));
    // Mixed squads: the leader in slot 0, his retail escort after him.
    assert_eq!(retail_slot_body("captain_squad_mp", K::UsfCaptain, 0), Some(K::UsfCaptain));
    assert_eq!(retail_slot_body("captain_squad_mp", K::UsfCaptain, 1), Some(K::UsfInfantry));
    assert_eq!(retail_slot_body("captain_squad_mp", K::UsfCaptain, 4), Some(K::UsfRearEchelonGarand));
    assert_eq!(retail_slot_body("lieutenant_squad_mp", K::UsfLieutenant, 3), Some(K::UsfInfantry));
    assert_eq!(retail_slot_body("major_squad_mp", K::UsfMajor, 2), Some(K::UsfRearEchelon));
    assert_eq!(retail_slot_body("assault_officer_squad_mp", K::GermanFieldOfficer, 2), Some(K::GermanAtCrew));
    assert_eq!(
        retail_slot_body("assault_officer_squad_luftwaffe_variant_mp", K::OkwBrigadefuhrer, 1),
        Some(K::GermanLuftwaffeGuard)
    );
    assert_eq!(retail_slot_body("terror_officer_squad_mp", K::OkwSturmOffizier, 2), Some(K::OkwOber));
    assert_eq!(retail_slot_body("air_support_officer_squad_mp", K::BritishOfficer, 0), Some(K::BritishOfficer));
    assert_eq!(retail_slot_body("air_support_officer_squad_mp", K::BritishOfficer, 3), Some(K::BritishOfficerGuard));
    assert_eq!(crate::commissar_slot_kind("commissar_commander_squad_mp", 2), K::SovietCommissarGuard);
    assert_eq!(retail_slot_body("commissar_squad_mp", K::SovietPenal, 1), None, "commissar slots stay in BUG-176's table");
    assert_eq!(retail_slot_body("partisans_smg_mp", K::SovietPartisanSmg, 1), Some(K::SovietPartisanSmgB));
    assert_eq!(retail_slot_body("partisans_smg_mp", K::SovietPartisanSmg, 2), None);
    assert_eq!(retail_slot_body("riflemen_squad_mp", K::UsfInfantry, 1), None);
}

/// Every soldier body the client can draw for squad `sbps` (`native` and its slot bodies).
pub(crate) fn drawn_bodies(sbps: &str, native: UnitArtKind, models: usize) -> Vec<(usize, UnitArtKind)> {
    (0..models.max(1))
        .map(|slot| {
            // Mirrors `member_art_kind`: Commissar squads take BUG-176's slot table.
            let body = if native == UnitArtKind::SovietCommissar {
                crate::commissar_slot_kind(sbps, slot)
            } else {
                retail_slot_body(sbps, native, slot).unwrap_or(native)
            };
            (slot, body)
        })
        .collect()
}

/// Live: every soldier the client draws for a foot or crew squad is a mesh the squad's
/// own loadout animates, every soldier type of the loadout is drawn, and each drawn
/// soldier holds a weapon its retail hardpoints fire.
#[test]
fn m62_live_every_foot_and_crew_body_and_handheld_is_the_retail_one() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let ebps = attrib_index(&vfs, "ebps");
    let sbps = attrib_index(&vfs, "sbps");
    let mut wrong = Vec::new();
    let mut squads = 0usize;
    for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class != RetailMeshClass::Vehicle) {
        let soldiers: Vec<LiveSoldier> = live_soldiers(&vfs, &ebps, &sbps[row.sbps])
            .into_iter()
            .filter(|s| s.meshes.iter().any(|m| m.contains("/soldiers/")))
            .collect();
        if soldiers.is_empty() {
            // The 3-inch mortar emplacement is a crewless structure.
            assert_eq!(row.mesh_class, RetailMeshClass::TeamWeapon, "{} has no live soldier", row.sbps);
            continue;
        }
        squads += 1;
        let native = UnitArtKind::for_retail_squad(row.faction.code(), SquadRole::LineInfantry, row.sbps, row.screen_name);
        let models: usize = soldiers.iter().map(|s| s.count.max(0) as usize).sum();
        let drawn = drawn_bodies(row.sbps, native, models);
        for &(slot, body) in &drawn {
            let mesh = rgm_of(body);
            let Some(soldier) = soldiers.iter().find(|s| s.meshes.contains(mesh)) else {
                let live: Vec<String> = soldiers.iter().map(|s| format!("{}x {} {:?}", s.count, s.ebps, s.meshes)).collect();
                wrong.push(format!("{} slot {slot}: draws {body:?} {mesh}; live {}", row.sbps, live.join(" | ")));
                continue;
            };
            // The base small arm (slot weapons such as the Guards' two PTRS-41 ride on top of
            // it); unarmed medics and crews whose hardpoints carry no small arm keep theirs.
            let held = body.base_rifle_for_infantry();
            if !soldier.weapons.is_empty() && !body.is_medic() {
                let ok = held.is_some_and(|h| soldier.weapons.iter().any(|w| handheld_matches(h, w)))
                    // `jeagar.abp` itself hands the Jaeger officers `rifle_g43_sniper` (the
                    // hardpoint weapon is a Kar98k; three carry `jaeger_g43_rifle_item_mp`).
                    || (body == UnitArtKind::GermanJaegerCommand && held == Some(UnitArtKind::GermanSniperRifle));
                if !ok {
                    wrong.push(format!("{} slot {slot}: {body:?} holds {held:?}, retail {:?}", row.sbps, soldier.weapons));
                }
            }
        }
        for s in &soldiers {
            if !drawn.iter().any(|(_, b)| s.meshes.contains(rgm_of(*b))) {
                wrong.push(format!("{}: {}x {} ({:?}) is never drawn", row.sbps, s.count, s.ebps, s.meshes));
            }
        }
    }
    assert!(squads >= 75, "{squads}");
    assert!(wrong.is_empty(), "{} wrong soldiers:\n{}", wrong.len(), wrong.join("\n"));
}

/// Live: every Milestone 62 body and handheld loads real geometry from `Art*.sga`: a body
/// is a standing 1.4-2.2 m soldier with a `metarig_head`, a handheld carries the grip bone
/// it is bound by, and every diffuse its materials name resolves.
#[test]
fn m62_live_new_bodies_and_handhelds_load_valid_geometry() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let art = PreloadedUnitArt::load_targets(&vfs, M62_RETAIL_KINDS.iter().filter_map(|&k| m62_retail_rgm(k).map(|p| (k, p))));
    for kind in M62_RETAIL_KINDS {
        let path = m62_retail_rgm(kind).unwrap();
        assert_eq!(retail_rgm_of(kind), Some(path), "{kind:?} not in the load table");
        let model = art.models.get(&kind).unwrap_or_else(|| panic!("{kind:?} {path} did not load"));
        let tris: usize = model.submeshes.iter().map(|s| s.indices.len() / 3).sum();
        assert!(tris > 100, "{kind:?} {path}: {tris} triangles");
        let ys = model.submeshes.iter().flat_map(|s| s.positions.iter().map(|p| p[1]));
        let (lo, hi) = ys.fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(y), hi.max(y)));
        if kind.is_infantry() {
            assert!(model.bones.iter().any(|b| b.name.eq_ignore_ascii_case("metarig_head")), "{kind:?} has no head bone");
            assert!(lo.abs() < 0.25 && (1.4..2.2).contains(&(hi - lo)), "{kind:?} {path}: stands {lo:.2}..{hi:.2} m");
        } else {
            assert!(kind.is_rifle(), "{kind:?}");
            let grip = ["rifle_bone", "submachinegun_bone", "pistol_bone", "lmg_gun_bone", "bazooka_bone"];
            assert!(
                model.bones.iter().any(|b| grip.iter().any(|g| b.name.eq_ignore_ascii_case(g))),
                "{kind:?} {path}: no grip bone"
            );
        }
        for mat in model.materials.values() {
            if let Some(dif) = &mat.diffuse_tex {
                assert!(
                    poz2_art::BlueprintArtIndex::resolve_rgt_path(&vfs, dif).is_some(),
                    "{kind:?}: diffuse {dif} missing"
                );
            }
        }
    }
}

/// Offline: the role list the gate above sweeps holds every non-vehicle sim role, so a
/// new role cannot slip past it.
#[test]
fn m62_foot_roles_cover_every_non_vehicle_role() {
    for role in ALL_SQUAD_ROLES.into_iter().filter(|r| !r.is_vehicle()) {
        assert!(FOOT_AND_CREW_ROLES.contains(&role), "{role:?}");
    }
}

/// Live: every model the unit library loads (all five armies' soldiers, handhelds, hulls,
/// guns, structures and props) names only diffuse textures the archive resolves, after the
/// M62 source-path repair ([`crate::units::repair_texture_refs`]).
#[test]
fn m62_live_every_loaded_unit_model_resolves_its_diffuse_textures() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let art = PreloadedUnitArt::load(&vfs);
    let mut missing = BTreeSet::new();
    for (kind, model) in &art.models {
        for (name, mat) in &model.materials {
            if let Some(dif) = &mat.diffuse_tex
                && poz2_art::BlueprintArtIndex::resolve_rgt_path(&vfs, dif).is_none()
            {
                missing.insert(format!("{kind:?} [{name}] {dif}"));
            }
        }
    }
    assert!(art.models.len() > 250, "{} models", art.models.len());
    assert!(missing.is_empty(), "{} unresolved diffuse refs:\n{}", missing.len(), missing.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn m62_source_path_texture_refs_cut_back_to_the_archive() {
    use crate::units::archive_texture_ref;
    assert_eq!(
        archive_texture_ref("d:\\projects\\coh2\\assets\\data\\art\\armies\\soviet\\weapons\\pistol_nagant\\pistol_nagant_dif.tga").as_deref(),
        Some("art\\armies\\soviet\\weapons\\pistol_nagant\\pistol_nagant_dif")
    );
    assert_eq!(archive_texture_ref("art\\armies\\x\\y_dif").as_deref(), Some("art\\armies\\x\\y_dif"));
    assert_eq!(archive_texture_ref("generic:white"), None);
}

