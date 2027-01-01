//! Every model the client draws against the one the game's own files name (#176).
//!
//! The live audit walks the 163 playable squads (soldiers, hulls and team weapons, the weapon on
//! each soldier's hardpoints and every weapon an upgrade puts into his hands), the five armies'
//! base buildings and racks, and everything an engineer can build. With `POZ2_PARITY_DIR` set it
//! writes what it found there as `model-audit.json` and `model-audit.md`. Nothing of the report
//! belongs in the repository.

use crate::art_table::{Animators, ArtTable, structure_stems};
use crate::gui::squad_asset_audit::{RETAIL_SQUAD_ASSETS, RetailMeshClass};
use crate::infantry_model_audit::{animator_meshes, drawn_bodies};
use crate::units::{UnitArtKind, emplacement_pit_art, handheld_kind_for_stem, retail_rgm_of};
use poz2_sim::{BuildingKind, Faction, FieldDefenseKind, SquadRole};
use std::collections::{BTreeMap, BTreeSet};

/// `(part of the audit, squad or blueprint, why it is drawn otherwise)`.
const ON_PURPOSE: &[(&str, &str, &str)] = &[
    (
        "weapon",
        "jaeger_officer_squad_mp",
        "Three of the five carry the G43 as an item from the start; the client gives the whole squad the rifle that sets it apart",
    ),
    (
        "building",
        "british_building_2_mp",
        "Only the Support Depot, which no British base raises: the Platoon Command Post unlocks its squads and stands for it",
    ),
    ("defense", "slit_trench_german_mp", TRENCH),
    ("defense", "slit_trench_sapper_mp", TRENCH),
    ("defense", "buildable_campfire_mp", "The simulation has no field fires, so none can be built"),
];

const TRENCH: &str = "The blueprint animates the Soviet mortar pit; the client draws the trench retail's maps have";

const ARMIES: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];

/// One thing the client draws.
#[derive(Debug, Clone, serde::Serialize)]
struct Row {
    part: &'static str,
    army: &'static str,
    /// The squad or the blueprint.
    owner: String,
    /// Which of its entities or weapons.
    what: String,
    /// The models retail may show for it.
    retail: BTreeSet<String>,
    drawn: Option<String>,
    /// Why it differs, where that is meant.
    on_purpose: Option<&'static str>,
}

impl Row {
    fn new(part: &'static str, army: Faction, owner: &str, what: &str, retail: BTreeSet<String>, drawn: Option<&str>) -> Self {
        let on_purpose = ON_PURPOSE.iter().find(|(p, o, _)| (*p, *o) == (part, owner)).map(|(.., why)| *why);
        let drawn = drawn.map(str::to_string);
        Self { part, army: army.code(), owner: owner.into(), what: what.into(), retail, drawn, on_purpose }
    }

    fn is_right(&self) -> bool {
        self.drawn.as_ref().is_some_and(|drawn| self.retail.contains(drawn))
    }
}

fn drawn(kind: UnitArtKind) -> Option<&'static str> {
    retail_rgm_of(kind)
}

fn squads(animators: &Animators, out: &mut Vec<Row>) {
    let vfs = animators.files.vfs;
    for row in RETAIL_SQUAD_ASSETS {
        let army = row.faction;
        let entities: BTreeMap<String, BTreeSet<String>> = animators
            .entities(row.sbps)
            .into_iter()
            .filter_map(|e| {
                let path = animators.animator(&e)?;
                Some((e, animator_meshes(vfs, path.strip_prefix("data/art/")?)))
            })
            .filter(|(_, meshes)| !meshes.is_empty())
            .collect();
        let is = |folder: &str| {
            entities.iter().filter(move |(_, m)| m.iter().any(|m| m.contains(folder))).collect::<Vec<_>>()
        };
        let role = match row.mesh_class {
            RetailMeshClass::Vehicle => SquadRole::LightTank,
            _ => SquadRole::LineInfantry,
        };
        let native = UnitArtKind::for_retail_squad(army.code(), role, row.sbps, row.screen_name);
        if row.mesh_class == RetailMeshClass::Vehicle {
            let hulls = is("/vehicles/");
            if !hulls.is_empty() {
                let all = hulls.iter().flat_map(|(_, m)| m.iter().cloned()).collect();
                let names: Vec<_> = hulls.iter().map(|(e, _)| e.as_str()).collect();
                out.push(Row::new("vehicle", army, row.sbps, &names.join(", "), all, drawn(native)));
            }
            continue;
        }
        if row.mesh_class == RetailMeshClass::TeamWeapon {
            for (gun, meshes) in entities.iter().filter(|(_, m)| !m.iter().any(|m| m.contains("/soldiers/"))) {
                let kind = UnitArtKind::crew_weapon_for_retail_squad(army.code(), role, row.sbps, false);
                out.push(Row::new("team weapon", army, row.sbps, gun, meshes.clone(), kind.and_then(drawn)));
            }
        }
        let men = is("/soldiers/");
        let bodies: Vec<UnitArtKind> = drawn_bodies(row.sbps, native, 7).into_iter().map(|(_, body)| body).collect();
        for (man, meshes) in &men {
            let own = bodies.iter().copied().find(|b| drawn(*b).is_some_and(|m| meshes.contains(m)));
            out.push(Row::new("soldier", army, row.sbps, man, (*meshes).clone(), drawn(own.unwrap_or(native))));
            // The weapon on his hardpoints, that he holds until an upgrade gives him another.
            let models = animators.soldier(man);
            let guns: BTreeSet<String> = animators
                .hardpoints(man)
                .iter()
                .filter_map(|w| animators.shown(&models, &animators.state_of(w)?))
                .collect();
            let body = own.unwrap_or(native);
            if !guns.is_empty() && !body.is_medic() {
                let holds = body.base_rifle_for_infantry().and_then(drawn);
                out.push(Row::new("weapon", army, row.sbps, man, guns, holds));
            }
        }
        for weapon in animators.slot_weapons(row.sbps) {
            let Some(state) = animators.state_of(&weapon) else { continue };
            let guns: BTreeSet<String> =
                men.iter().filter_map(|(man, _)| animators.shown(&animators.soldier(man), &state)).collect();
            if !guns.is_empty() {
                let holds = handheld_kind_for_stem(army.code(), &weapon).and_then(drawn);
                out.push(Row::new("upgrade weapon", army, row.sbps, &weapon, guns, holds));
            }
        }
    }
}

fn structures(animators: &Animators, out: &mut Vec<Row>) {
    let kinds = [
        BuildingKind::Hq,
        BuildingKind::BaseBunker,
        BuildingKind::Barracks,
        BuildingKind::SupportDepot,
        BuildingKind::MotorPool,
        BuildingKind::TankDepot,
    ];
    let model = |ebp: &str| animators.structure(ebp).into_iter().collect::<BTreeSet<_>>();
    for army in ARMIES {
        for kind in kinds {
            let Some(ebp) = poz2_sim::construction::construction_markers::building_marker_ebp(army, kind) else { continue };
            let art = UnitArtKind::for_faction_building(army.code(), kind);
            out.push(Row::new("building", army, ebp, &format!("{kind:?}"), model(ebp), drawn(art)));
        }
    }
    for (army, ebp, art) in [
        (Faction::Okw, "flak_emplacement_base", UnitArtKind::OkwBaseFlak),
        (Faction::UsForces, "aef_weapon_rack_browning_automatic_rifle_mp", UnitArtKind::UsfWeaponRack),
        (Faction::UsForces, "aef_weapon_rack_m9_bazooka_mp", UnitArtKind::UsfWeaponRack),
        (Faction::British, "brit_weapon_rack_bren_lmg_mp", UnitArtKind::BritishWeaponRackBren),
        (Faction::British, "brit_weapon_rack_piat_launcher_mp", UnitArtKind::BritishWeaponRackPiat),
    ] {
        out.push(Row::new("building", army, ebp, "in the base", model(ebp), drawn(art)));
    }
    let mut built: BTreeMap<(String, &'static str), (Faction, FieldDefenseKind)> = BTreeMap::new();
    let mut idle = BTreeSet::new();
    for row in poz2_sim::construction::retail_constructions::offline_retail_constructions().iter() {
        match poz2_sim::construction_runtime(&row.spec.ebp).field_kind() {
            Some(kind) => drop(built.insert((row.spec.ebp.clone(), row.faction.code()), (row.faction, kind))),
            None => drop(idle.insert((row.spec.ebp.clone(), row.faction.code()))),
        }
    }
    for ((ebp, _), (army, kind)) in &built {
        let art = crate::construction_art_for_ebp(*kind, ebp)
            .unwrap_or_else(|| UnitArtKind::for_field_defense(army.code(), *kind));
        let mut drawn_as = drawn(art);
        // The blueprint of the British guns is the pit they stand in.
        if let Some(pit) = emplacement_pit_art(*kind) {
            drawn_as = drawn(pit);
        }
        out.push(Row::new("defense", *army, ebp, &format!("{kind:?}"), model(ebp), drawn_as));
    }
    for (ebp, code) in idle {
        out.push(Row::new("defense", Faction::from_code(code).unwrap(), &ebp, "not built here", model(&ebp), None));
    }
}

fn report(rows: &[Row]) -> String {
    let mut parts: BTreeMap<&str, [usize; 4]> = BTreeMap::new();
    for row in rows {
        let n = parts.entry(row.part).or_default();
        n[0] += 1;
        n[if row.is_right() { 1 } else if row.on_purpose.is_some() { 2 } else { 3 }] += 1;
    }
    let mut out = String::from("# Models drawn against the game's own\n\n| Part | Checked | Same | Different on purpose | Wrong |\n|---|---|---|---|---|\n");
    for (part, [all, same, meant, wrong]) in &parts {
        out += &format!("| {part} | {all} | {same} | {meant} | {wrong} |\n");
    }
    let line = |row: &Row| {
        let retail: Vec<_> = row.retail.iter().map(|m| m.trim_start_matches("data/art/")).collect();
        let drawn = row.drawn.as_deref().unwrap_or("nothing").trim_start_matches("data/art/");
        format!("- {} {} `{}` ({}): draws `{drawn}`, retail `{}`", row.army, row.part, row.owner, row.what, retail.join("`, `"))
    };
    for (title, meant) in [("Wrong", false), ("Different on purpose", true)] {
        out += &format!("\n## {title}\n\n");
        for row in rows.iter().filter(|r| !r.is_right() && r.on_purpose.is_some() == meant) {
            out += &line(row);
            out += &row.on_purpose.map(|why| format!(". {why}")).unwrap_or_default();
            out += "\n";
        }
    }
    out
}

fn installed() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// Every squad, soldier, hull, gun, building, defense and upgrade weapon is drawn with the
/// model the game's files name for it, or says above why not.
#[test]
fn live_every_model_is_the_one_the_game_uses() {
    let Some(vfs) = installed() else { return };
    let animators = Animators::of(&vfs);
    let mut rows = Vec::new();
    squads(&animators, &mut rows);
    structures(&animators, &mut rows);
    if let Some(dir) = std::env::var_os("POZ2_PARITY_DIR").map(std::path::PathBuf::from) {
        std::fs::write(dir.join("model-audit.json"), serde_json::to_string_pretty(&rows).unwrap()).unwrap();
        std::fs::write(dir.join("model-audit.md"), report(&rows)).unwrap();
    }
    assert!(rows.len() > 400, "{}", rows.len());
    let wrong: Vec<_> = rows.iter().filter(|r| !r.is_right() && r.on_purpose.is_none()).collect();
    assert!(wrong.is_empty(), "{} wrong models\n{}", wrong.len(), report(&rows));
    let stale: Vec<_> = ON_PURPOSE
        .iter()
        .filter(|(part, owner, _)| !rows.iter().any(|r| !r.is_right() && (r.part, r.owner.as_str()) == (*part, *owner)))
        .collect();
    assert!(stale.is_empty(), "no longer different: {stale:?}");
}

// ---- The generated table -------------------------------------------------------------

fn table_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/retail_art_paths.rs")
}

fn module(vfs: &poz2_vfs::Vfs) -> String {
    let table = ArtTable::read(vfs);
    let mut out = String::from(
        "//! Which model the game's files give a structure and a weapon in a soldier's hands.\n\
         //!\n\
         //! Generated from an installed game by\n\
         //! `cargo test -p poz2-render write_the_retail_art_paths -- --ignored`;\n\
         //! `live_the_art_table_is_the_games` compares it with an installed game.\n",
    );
    let lists = [
        ("STRUCTURE_MODELS", "`(blueprint, model)` of `entity_blueprint_ext/animator`.", &table.structures),
        ("HELD_WEAPON_MODELS", "`(weapon, model)` that `weapon_bag/anim_table/visibility_name` shows on the soldier.", &table.held),
    ];
    for (name, doc, rows) in lists {
        out += &format!("\n/// {doc}\npub const {name}: &[(&str, &str)] = &[\n");
        for (key, rgm) in rows {
            out += &format!("    ({key:?}, {rgm:?}),\n");
        }
        out += "];\n";
    }
    out
}

/// Writes `retail_art_paths.rs` from the installed game.
#[test]
#[ignore = "rewrites a source file"]
fn write_the_retail_art_paths() {
    std::fs::write(table_path(), module(&installed().expect("needs the game"))).expect("write the table");
}

#[test]
fn live_the_art_table_is_the_games() {
    let Some(vfs) = installed() else { return };
    let started = std::time::Instant::now();
    let now = module(&vfs);
    eprintln!("read the art table in {:?}", started.elapsed());
    assert_eq!(std::fs::read_to_string(table_path()).unwrap(), now);
}

/// Without the game: every structure has a row, and every row a model the client loads.
#[test]
fn every_row_of_the_art_table_is_a_model_the_client_loads() {
    let table = ArtTable::offline();
    for ebp in structure_stems() {
        assert!(table.structures.contains_key(&ebp), "{ebp} has no model");
    }
    // The field fire is not built here.
    let idle = |ebp: &str| poz2_sim::construction_runtime(ebp) == poz2_sim::ConstructionRuntime::Unsimulated;
    for (ebp, rgm) in &table.structures {
        let known = table.structure(ebp).is_some();
        assert!(known || (idle(ebp) && ebp.contains("campfire")), "{ebp}: {rgm} is not loaded");
    }
    for (weapon, rgm) in &table.held {
        assert!(table.held(weapon, None).is_some(), "{weapon}: {rgm} is not loaded");
    }
}

/// Without the game: a weapon the sim can put into a soldier's hands is never drawn as the rifle
/// it replaces.
#[test]
fn every_slot_weapon_has_a_model_of_its_own() {
    use UnitArtKind as K;
    let held = |army, stem| handheld_kind_for_stem(army, stem);
    assert_eq!(held("west_german", "fallschirmjager_gewehr_42_mp"), Some(K::OkwFg42));
    assert_eq!(held("british", "boys_at_rifle_mp"), Some(K::BritishBoysRifle));
    assert_eq!(held("german", "panzerbusche_39_mp"), Some(K::GermanPzb39));
    assert_eq!(held("west_german", "waffen_mp44_infrared"), Some(K::OkwStg44Infrared));
    // One model, two armies' kinds of it.
    assert_eq!(held("german", "panzerschreck_atw_mp"), Some(K::GermanPanzerschreck));
    assert_eq!(held("west_german", "panzerschreck_atw_mp"), Some(K::OkwPanzerschreck));
    for weapon in ArtTable::offline().held.keys() {
        for army in ARMIES {
            assert!(held(army.code(), weapon).is_some_and(UnitArtKind::is_rifle), "{army:?} {weapon}");
        }
    }
}

/// A mod that gives a blueprint another of the game's models is drawn with it.
#[test]
fn live_a_mod_that_swaps_a_mine_swaps_its_model() {
    let Some(mut vfs) = installed() else { return };
    let animators = Animators::of(&vfs);
    let of = |stem| animators.files.path("ebps", stem).unwrap().to_string();
    let (schu, teller) = (of("schu_mine_42_mp"), of("teller_mine_mp"));
    drop(animators);
    let dir = std::env::temp_dir().join(format!("poz2-art-table-{}", std::process::id()));
    let to = dir.join(&schu);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::write(&to, vfs.read(&teller).unwrap()).unwrap();
    assert_eq!(ArtTable::read(&vfs).structure("schu_mine_42_mp"), Some(UnitArtKind::SchuMine));
    assert_eq!(vfs.mount_loose_dir(&dir), 1);
    let modded = ArtTable::read(&vfs);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(modded.structure("schu_mine_42_mp"), Some(UnitArtKind::TellerMine));
}

/// What stood for a thing before #176, and what stands for it now, beside each other: a sheet to
/// look at, `models-before-after.png` in `POZ2_PARITY_DIR`. The pairs in rows of four, from the
/// upper left; each model fills its cell.
#[test]
#[ignore = "draws a sheet of models for a person to look at"]
fn draw_the_models_that_were_wrong() {
    use UnitArtKind as K;
    use bevy::prelude::*;
    const PAIRS: [(K, K); 24] = [
        (K::Pak43Emplacement, K::GermanPak43),
        (K::TankTrap, K::SovietTankTrap),
        (K::TankTrap, K::UsfHedgehogTankTrap),
        (K::LandMine, K::SovietPmdMine),
        (K::LandMine, K::SchuMine),
        (K::LandMine, K::LoneTellerMine),
        (K::LandMine, K::RiegelMine),
        (K::LandMine, K::M6MineBatch),
        (K::GermanBunker, K::GermanConcreteBunker),
        (K::GermanBunker, K::SovietMgNest),
        (K::GermanBunker, K::SupplyTent),
        (K::GermanBunker, K::RepairStation),
        (K::GermanBunker, K::RallyRadioPost),
        (K::OkwHqSandbagFence, K::SovietSandbagWall),
        (K::GermanRifle, K::OkwFg42),
        (K::BritishRifle, K::BritishBoysRifle),
        (K::GermanRifle, K::GermanPzb39),
        (K::OkwStg44, K::OkwStg44Infrared),
        (K::UsfRifle, K::UsfScopedGarand),
        (K::OkwStg44, K::GermanStg44),
        (K::GermanPanzerschreck, K::OkwPanzerschreck),
        (K::GermanFlamethrower, K::OkwFlamethrower),
        (K::OkwRifle, K::GermanRifle),
        (K::TankTrap, K::UsfHedgehogTankTrap),
    ];
    const CELL: f32 = 4.0;
    let Some(dir) = std::env::var_os("POZ2_PARITY_DIR") else { return };
    let Ok(install) = poz2_vfs::discover_coh2_install(None) else { return };
    let vfs = poz2_vfs::Vfs::mount(&install, "english").expect("mount");
    let Some(mut stage) = crate::test_pictures::Stage::new(1920, 1440, |_| {}) else { return };
    let kinds: Vec<K> = PAIRS.iter().flat_map(|(was, is)| [*was, *is]).collect();
    let (lib, _) = crate::seated::tests::upload(stage.app.world_mut(), &vfs, &kinds);
    let world = stage.app.world_mut();
    let view = Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-0.45);
    let (right, up) = (view * Vec3::X, view * Vec3::Y);
    for (i, kind) in kinds.iter().enumerate() {
        let (col, line) = ((i % 8) as f32, (i / 8) as f32);
        let mut parts = lib.parts.get(kind).cloned().unwrap_or_default();
        if parts.is_empty() {
            parts = lib.rifle_parts.get(kind).into_iter().flatten().map(|p| (p.mesh.clone(), p.material.clone())).collect();
        }
        let boxes = parts.iter().filter_map(|(mesh, _)| {
            let positions = world.resource::<Assets<Mesh>>().get(mesh)?.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
            let at = |f: fn(Vec3, Vec3) -> Vec3| positions.iter().map(|p| Vec3::from(*p)).reduce(f);
            Some((at(Vec3::min)?, at(Vec3::max)?))
        });
        let Some((lo, hi)) = boxes.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else {
            println!("{i}: {kind:?} has nothing to draw");
            continue;
        };
        println!("{i}: {kind:?}, {:.2} m", (hi - lo).max_element());
        let scale = CELL * 0.72 / (hi - lo).length();
        let middle = right * (col - 3.5) * CELL + up * (2.5 - line) * CELL;
        let place = Transform::from_translation(middle - (lo + hi) * 0.5 * scale).with_scale(Vec3::splat(scale));
        for (mesh, material) in parts {
            // Nobody holds the weapons here, so there are no bones to bend them by.
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            let mut still = meshes.get(&mesh).expect("it is loaded").clone();
            still.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
            still.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
            let mesh = meshes.add(still);
            world.spawn((Mesh3d(mesh), MeshMaterial3d(material), place));
        }
    }
    let eye = Transform::from_rotation(view).with_translation(view * Vec3::Z * 60.0);
    world.spawn((DirectionalLight { illuminance: 9_000.0, ..default() }, Transform::from_rotation(view * Quat::from_euler(EulerRot::YXZ, 0.7, -0.6, 0.0))));
    world.insert_resource(GlobalAmbientLight { brightness: 900.0, ..default() });
    let camera = stage.look(eye, 8.0 * CELL, 6.0 * CELL);
    stage.app.world_mut().get_mut::<Camera>(camera).unwrap().clear_color = ClearColorConfig::Custom(Color::srgb(0.42, 0.44, 0.46));
    let picture = stage.shoot().image();
    let path = std::path::Path::new(&dir).join("models-before-after.png");
    crate::write_screenshot_png(&picture, &path).expect("the sheet is written");
}
