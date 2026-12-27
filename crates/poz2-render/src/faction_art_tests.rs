//! Regression tests of each army's art: base layouts, options and lobby chrome, flags and
//! the smaller command-card and squad fixes.

use poz2_sim::{ArmyStatsDb, BaseModule, BaseModuleKind, BaseModuleState, Faction, MatchSetup, SimWorld};

use super::*;
use crate::units::{
    TRENCH_INTERIOR_LIFT_M, TRENCH_INTERIOR_MATERIAL, UnitMaterialImages, add_trench_interior, slit_trench_strip_shown,
    trench_interior_material, unit_standard_material,
};

fn world(faction: Faction) -> SimWorld {
    let setup = MatchSetup { seed: 7575, players: vec![(0, faction), (1, Faction::Wehrmacht)] };
    SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup)
}

fn module_of(world: &SimWorld, kind: BaseModuleKind) -> BaseModule {
    world
        .base_modules
        .iter()
        .find(|m| m.owner == 0 && m.kind == kind)
        .cloned()
        .unwrap_or_else(|| panic!("{kind:?} module"))
}

/// BUG-418: no module draws a placeholder pad. A bought one is only its retail structure; the
/// weapon racks stand from the start (M85: retail has them there empty until their weapons
/// are researched), and where a British post is not bought yet lies the kit it is put up from
/// (M85: `british_building_1_unbuilt_mp`; that ground used to be bare).
#[test]
fn bug418_base_slots_draw_retail_structures_never_placeholder_pads() {
    for (faction, rack, racks) in [
        (Faction::UsForces, BaseModuleKind::UsfWeaponRack, vec![UnitArtKind::UsfWeaponRack]),
        // M82 (BUG-463): the British base stands two rack modules, one retail rack each.
        (Faction::British, BaseModuleKind::BritishWeaponRack, vec![UnitArtKind::BritishWeaponRackBren]),
        (Faction::British, BaseModuleKind::BritishPiatRack, vec![UnitArtKind::BritishWeaponRackPiat]),
    ] {
        let w = world(faction);
        assert!(!w.base_modules.iter().all(|m| m.owner != 0), "{faction:?} has modules");
        for m in w.base_modules.iter().filter(|m| m.owner == 0) {
            let look = module_look(m);
            let pieces = module_pieces(&w, m, look);
            match look {
                ModuleLook::Pad | ModuleLook::Standing | ModuleLook::Rising | ModuleLook::Husk => {
                    assert!(!pieces.is_empty(), "{:?}: draws its retail structure", m.kind);
                }
                ModuleLook::Post { .. } => {}
            }
        }
        let mut m = module_of(&w, rack);
        for state in [BaseModuleState::Pad, BaseModuleState::Constructing, BaseModuleState::Built] {
            m.state = state;
            let drawn: Vec<UnitArtKind> = module_pieces(&w, &m, module_look(&m)).into_iter().map(|p| p.0).collect();
            assert_eq!(drawn, racks, "{faction:?} {state:?}: the retail racks stand");
        }
    }
    // The USF posts stand from the start on bare ground: no slab, no corner stakes.
    let w = world(Faction::UsForces);
    let post = module_of(&w, BaseModuleKind::UsfPlatoonPost);
    assert_eq!(module_look(&post), ModuleLook::Standing);
    assert_eq!(module_pieces(&w, &post, ModuleLook::Standing).len(), 1);
}

/// BUG-421: "Show Player Color" dyes the retail cloth, keeping its weave, folds and
/// insignia, instead of flying a flat untextured sheet.
#[test]
fn bug421_player_colour_flags_keep_the_retail_cloth_texture() {
    use crate::capture_points::{CLOTH_DYE_MEAN, cloth_dye_rgba, dyed_cloth_material};
    // A red cloth with a pale insignia patch and a dark fold.
    let mut rgba = Vec::new();
    for i in 0..256 {
        let px = match i {
            0..=31 => [235, 230, 220, 90],
            32..=63 => [60, 10, 10, 90],
            _ => [150, 30, 28, 90],
        };
        rgba.extend(px);
    }
    let dye = cloth_dye_rgba(&rgba);
    let grey: Vec<f32> = dye.as_chunks::<4>().0.iter().map(|p| p[0] as f32 / 255.0).collect();
    let mean = grey.iter().sum::<f32>() / grey.len() as f32;
    assert!((mean - CLOTH_DYE_MEAN).abs() < 0.03, "dye mean {mean}");
    assert!(dye.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255), "opaque grey");
    assert!(grey[0] > grey[100] && grey[100] > grey[40], "insignia lighter than cloth, fold darker");
    let material = dyed_cloth_material([140, 60, 200], Handle::default());
    assert!(material.base_color_texture.is_some(), "the dyed cloth is textured");
    assert!(material.double_sided && material.cull_mode.is_none());

    // The live cloths: every side's dye keeps real texture detail.
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let (mut meshes, mut materials, mut images) =
        (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
    let art = crate::capture_points::PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("point art");
    for side in crate::capture_points::FlagSide::ALL {
        for victory in [false, true] {
            let image = images.get(&art.dye(side, victory)).expect("dye image");
            let size = image.texture_descriptor.size;
            let n = (size.width * size.height) as usize;
            let grey: Vec<f32> = image.data[..n * 4].as_chunks::<4>().0.iter().map(|p| p[0] as f32 / 255.0).collect();
            let mean = grey.iter().sum::<f32>() / n as f32;
            let spread = (grey.iter().map(|g| (g - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
            assert!(size.width >= 64 && image.texture_descriptor.mip_level_count > 1, "{side:?} {victory}: {size:?}");
            assert!(spread > 0.02, "{side:?} {victory}: flat dye (spread {spread})");
        }
    }
}

/// BUG-422: British base tabs read HQ / T1 (Platoon) / T2 (Company) and F1-F3 select
/// those buildings; the other armies keep their tiers.
#[test]
fn bug422_british_base_tabs_are_hq_platoon_and_company() {
    use crate::gui::{base_tab_building, base_tabs};
    use poz2_sim::BuildingKind as B;
    let british = base_tabs(Faction::British);
    assert_eq!(
        british,
        vec![(B::Hq, "HQ"), (B::Barracks, "T1 (Platoon)"), (B::MotorPool, "T2 (Company)")]
    );
    assert_eq!(base_tab_building(Faction::British, 2), Some(B::MotorPool), "F3 is the Company post");
    assert_eq!(base_tab_building(Faction::British, 3), None, "no fourth British tab");
    let soviet: Vec<_> = base_tabs(Faction::Soviet).into_iter().map(|t| t.1).collect();
    assert_eq!(soviet, ["HQ", "T1", "T2", "T3", "T4"]);
    assert_eq!(base_tabs(Faction::UsForces).len(), 4, "USF: HQ and three posts");
}

/// BUG-423: the British mine placement ghost is the retail British mine batch.
#[test]
fn bug423_british_mine_ghost_draws_the_british_mine() {
    use poz2_sim::FieldDefenseKind;
    let mut lib = UnitRenderLibrary::default();
    lib.parts.insert(UnitArtKind::M6MineBatch, Vec::new());
    assert_eq!(defense_art_kind(FieldDefenseKind::LandMine, Faction::British, &lib), UnitArtKind::M6MineBatch);
    assert_eq!(defense_art_kind(FieldDefenseKind::LandMine, Faction::Soviet, &lib), UnitArtKind::LandMine);
    // Without the mesh the generic mine stands in rather than nothing.
    let bare = UnitRenderLibrary::default();
    assert_eq!(defense_art_kind(FieldDefenseKind::LandMine, Faction::British, &bare), UnitArtKind::LandMine);
}

/// BUG-424: the Universal Carrier's Vickers K and Wasp upgrade tiles draw their own retail
/// `coh2ui.gfx` icons, preloaded, not the kit fallback.
#[test]
fn bug424_universal_carrier_upgrade_tiles_draw_their_retail_icons() {
    use crate::gui::{PreloadedUiIcons, vehicle_upgrade_icon_symbols};
    let icons = vehicle_upgrade_icon_symbols();
    assert_eq!(
        icons,
        ["Icons_upgrades_icon_upgrade_british_vickers", "Icons_upgrades_icon_upgrade_british_wasp"]
    );
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
    let bank = PreloadedUiIcons::load_with_kits(&vfs, &[]);
    for icon in &icons {
        assert!(atlas.has_icon(icon), "{icon} is a real retail symbol");
        let drawn = bank.icons.get(icon).unwrap_or_else(|| panic!("{icon} preloaded"));
        assert!(drawn.width >= 32 && drawn.height >= 32, "{icon}: {}x{}", drawn.width, drawn.height);
    }
    // Two different pictures, not one fallback twice.
    assert_ne!(bank.icons[&icons[0]].rgba, bank.icons[&icons[1]].rgba);
}

/// BUG-425: a Universal Carrier shows four riders; the rest ride unseen. Two squads aboard
/// take consecutive seats, and a seated rider's muzzle flash starts at his seat.
#[test]
fn bug425_carrier_shows_its_seats_and_flashes_from_the_seated_rider() {
    let mut w = world(Faction::British);
    let template = w.squads.values().next().expect("a starting squad").clone();
    let (carrier, a, b) = (9001, 9003, 9002);
    for id in [carrier, a, b] {
        let mut sq = template.clone();
        sq.id = id;
        w.squads.insert(id, sq);
    }
    {
        let uc = w.squads.get_mut(&carrier).unwrap();
        uc.role = poz2_sim::SquadRole::ScoutVehicle;
        uc.retail_squad = "british_universal_carrier_squad_mp".into();
    }
    assert_eq!(open_top_visual_seats(&w.squads[&carrier]), UC_VISUAL_SEATS);
    assert_eq!(UC_VISUAL_SEATS, 4);
    for id in [a, b] {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.boarded_in = Some(carrier);
        sq.models = 3;
    }
    let open_tops: HashMap<poz2_sim::SquadId, (f32, f32, f32)> = [(carrier, (10.0, 20.0, 0.5))].into();
    let bases = open_top_seat_bases(&w, &open_tops);
    let (first, second) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(bases[&first], 0);
    assert_eq!(bases[&second], 3, "the second squad sits after the first's three");
    // Seats 0-3 show, 4 and 5 (the second squad's last two) ride unseen.
    let shown = (0..3).map(|s| bases[&second] + s).filter(|r| *r < UC_VISUAL_SEATS).count();
    assert_eq!(shown, 1);
    // The flash spot is the seat on the carrier, turned with it, below standing height.
    let at = Vec3::new(10.0, 2.0, 20.0);
    let seat = cargo_seat_offset(1);
    let spot = open_top_seat_world(at, 0.5, seat);
    let flat = Vec2::new(spot.x - at.x, spot.z - at.z);
    assert!((flat.length() - Vec2::new(seat.x, seat.z).length()).abs() < 1e-4);
    assert!(spot.y < at.y + seat.y, "seated, lower than the seat top");
    assert!(spot.y > at.y, "but above the ground");
}

/// BUG-427: a captured MG42 is crewed by the capturing army's soldiers and still shows
/// the German gun.
#[test]
fn bug427_captured_team_weapons_wear_the_capturers_uniforms() {
    use crate::units::{captured_crew_sbps, squad_crew_weapon_kind};
    let w = world(Faction::Wehrmacht);
    let mut mg = w.squads.values().next().expect("a squad").clone();
    mg.role = poz2_sim::SquadRole::MachineGun;
    mg.retail_squad = "mg42_heavy_machine_gun_squad_mp".into();
    mg.display_name = "MG 42 Heavy Machine Gun Team".into();
    mg.origin_faction = Faction::Wehrmacht;
    let german_crew = UnitArtKind::for_squad_unit("german", &mg);
    assert_eq!(german_crew, UnitArtKind::GermanHmgCrew, "its own army's crew");
    assert!(captured_crew_sbps("german", &mg).is_none());
    let gun = squad_crew_weapon_kind(&mg);
    for (code, want) in [
        ("soviet", UnitArtKind::SovietMgCrew),
        ("british", UnitArtKind::BritishInfantry),
        ("west_german", UnitArtKind::OkwHmgCrew),
    ] {
        assert_eq!(UnitArtKind::for_squad_unit(code, &mg), want, "{code} recrews the MG42");
        assert_eq!(squad_crew_weapon_kind(&mg), gun, "the gun stays German");
    }
    // M75b: the sim's own record of the capturing crew wins: British Sappers took the
    // MG42, so Sappers man it (in their own army's uniforms), whoever the owner code says.
    let mut taken = mg.clone();
    taken.captured_crew_stem = Some("sapper_squad_mp".into());
    taken.crew_faction = Some(Faction::British);
    assert_eq!(captured_crew_sbps("british", &taken), Some("sapper_squad_mp"));
    assert_eq!(taken.crew_stem(), "sapper_squad_mp");
    let sappers = UnitArtKind::for_retail_squad("british", taken.role, "sapper_squad_mp", "");
    assert_eq!(UnitArtKind::for_squad_unit("british", &taken), sappers);
    assert_eq!(UnitArtKind::for_squad_unit("soviet", &taken), sappers, "the crew's own army");
    assert_ne!(UnitArtKind::for_squad_unit("british", &taken), german_crew, "never the enemy's uniforms");
    assert_eq!(squad_crew_weapon_kind(&taken), gun, "the gun stays German");

    // A vehicle keeps its hull whoever drives it.
    let mut tank = mg.clone();
    tank.role = poz2_sim::SquadRole::LightTank;
    assert!(captured_crew_sbps("soviet", &tank).is_none());
}

/// BUG-428: recrewing an abandoned machine gun is not a new unit: no "unit ready" line.
#[test]
fn bug428_recrewing_an_abandoned_gun_is_not_announced() {
    use crate::audio::fresh_unit_ready_cues;
    use std::collections::HashSet;
    let mut w = world(Faction::British);
    let local = 0;
    let gun = w.spawn_squad(1, poz2_sim::SquadRole::MachineGun).expect("a gun");
    let mut known = HashSet::new();
    let mut seeded = false;
    assert!(fresh_unit_ready_cues(&w, local, Faction::British, &mut known, &mut seeded).is_empty());
    // The player's section takes over the abandoned gun: same squad, new owner.
    w.squads.get_mut(&gun).unwrap().owner = local;
    w.last_recrew_transfers.push(poz2_sim::combat::team_weapon_crews::RecrewTransfer { donor: 7777, crew: gun, models: 2, donor_consumed: false });
    let cues = fresh_unit_ready_cues(&w, local, Faction::British, &mut known, &mut seeded);
    assert!(cues.is_empty(), "recrew announced: {cues:?}");
    // A gun trained fresh from a building is still announced.
    w.last_recrew_transfers.clear();
    let fresh = w.spawn_squad(local, poz2_sim::SquadRole::MachineGun).expect("a new gun");
    let cues = fresh_unit_ready_cues(&w, local, Faction::British, &mut known, &mut seeded);
    assert_eq!(cues.len(), 1, "fresh {fresh}: {cues:?}");
}

/// BUG-419: the Options modal sets the window mode (Windowed, Borderless Fullscreen,
/// Fullscreen), saved with the other options; Extended Camera Zoom's off reads
/// "Off (Classic)"; the modal's rows sit on an opaque slate, not the retail pillar art.
#[test]
fn bug419_options_display_mode_and_classic_zoom_label() {
    use crate::lobby::{DisplayMode, GameOptions, OptionsRow};
    use bevy::window::{MonitorSelection, WindowMode};

    let mut o = GameOptions::default();
    assert_eq!(o.display_mode, DisplayMode::Windowed, "a fresh install opens in a window");
    assert!(OptionsRow::ALL.contains(&OptionsRow::DisplayMode));
    assert_eq!(OptionsRow::DisplayMode.label(), "Display Mode");
    // A click cycles all three and wraps; the arrows step and stop at the ends.
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(o.value_text(OptionsRow::DisplayMode));
        o.toggle(OptionsRow::DisplayMode);
    }
    assert_eq!(seen, ["Windowed", "Borderless Fullscreen", "Fullscreen"]);
    assert_eq!(o.display_mode, DisplayMode::Windowed, "the click wraps back to Windowed");
    o.nudge(OptionsRow::DisplayMode, -1);
    assert_eq!(o.display_mode, DisplayMode::Windowed, "the left arrow stops at Windowed");
    o.nudge(OptionsRow::DisplayMode, 5);
    assert_eq!(o.display_mode, DisplayMode::Fullscreen, "the right arrow stops at Fullscreen");

    assert_eq!(DisplayMode::Windowed.window_mode(), WindowMode::Windowed);
    assert_eq!(
        DisplayMode::BorderlessFullscreen.window_mode(),
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    );
    assert_eq!(DisplayMode::Fullscreen.window_mode(), WindowMode::Fullscreen(MonitorSelection::Current));
    // Startup modes must never use MonitorSelection::Current (panics in bevy_winit 0.15 on window creation).
    assert_eq!(DisplayMode::Windowed.startup_window_mode(), WindowMode::Windowed);
    assert_eq!(
        DisplayMode::BorderlessFullscreen.startup_window_mode(),
        WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
    );
    assert_eq!(
        DisplayMode::Fullscreen.startup_window_mode(),
        WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
    );

    // Saved and loaded; an options.json from before the row loads as Windowed.
    let dir = std::env::temp_dir().join(format!("poz2-bug419-{}", std::process::id()));
    let path = dir.join("options.json");
    o.save_to(&path).expect("save options");
    assert_eq!(GameOptions::load_from(&path).display_mode, DisplayMode::Fullscreen);
    std::fs::write(&path, r#"{"extended_camera_zoom": false}"#).unwrap();
    assert_eq!(GameOptions::load_from(&path).display_mode, DisplayMode::Windowed);
    let _ = std::fs::remove_dir_all(&dir);

    let mut zoom = GameOptions::default();
    zoom.extended_camera_zoom = false;
    assert_eq!(zoom.value_text(OptionsRow::ExtendedCameraZoom), "Off (Classic)");

    // The longest value fits its box; the slate is opaque and inset from the frame.
    assert!(crate::gui::options_value_width(OptionsRow::DisplayMode) >= 21.0 * 7.0);
    assert!(crate::gui::OPTIONS_SLATE.alpha() > 0.95);
    assert!(crate::gui::OPTIONS_FRAME_PX >= 12.0);
}

/// BUG-429: a finished slit trench draws its dug trench, timber lip and sandbags once,
/// with a dark interior where the ground is cut away; not the build scaffold and both
/// damage states on top of it.
#[test]
fn bug429_slit_trench_is_a_dark_recess_inside_its_lip() {
    assert!(slit_trench_strip_shown("Trench_02_Base"));
    assert!(slit_trench_strip_shown("trench_02_fullhealth"));
    assert!(slit_trench_strip_shown("sandbags_fullhealth"));
    for hidden in ["Trench_02_buildstate", "MP_Trench_02_Damage_01", "Trench_02_Damage_02", "sanbags_dmg_01_on"] {
        assert!(!slit_trench_strip_shown(hidden), "{hidden} stays hidden");
    }
    let dark = trench_interior_material();
    let lin = dark.base_color.to_linear();
    assert!(lin.red < 0.01 && lin.green < 0.01 && lin.blue < 0.01, "near-black earth: {lin:?}");
    let drawn =
        unit_standard_material(UnitArtKind::BritishSlitTrench, TRENCH_INTERIOR_MATERIAL, UnitMaterialImages::default());
    assert_eq!(drawn.base_color, dark.base_color, "the upload path draws the interior dark");

    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    let path = "data/art/environment/objects/defenses/trenches/mp_trench_02/mp_trench_02.rgm";
    let bytes = vfs.read(path).expect("mp_trench_02.rgm");
    let all: usize = poz2_art::RgmModel::parse(&bytes).unwrap().submeshes.iter().map(|s| s.indices.len() / 3).sum();
    let mut m = poz2_art::RgmModel::parse_with_strip_filter(&bytes, slit_trench_strip_shown).unwrap();
    let kept: usize = m.submeshes.iter().map(|s| s.indices.len() / 3).sum();
    assert_eq!(kept, 2340 + 138 + 304, "base, lip and sandbags only (of {all})");
    add_trench_interior(&mut m);
    let floor = m.submeshes.iter().find(|s| s.material_name == TRENCH_INTERIOR_MATERIAL).expect("interior");
    assert!(m.materials.contains_key(TRENCH_INTERIOR_MATERIAL));
    assert!(floor.indices.len() / 3 >= 100, "{} interior triangles", floor.indices.len() / 3);
    assert!(floor.positions.iter().all(|p| (p[1] - TRENCH_INTERIOR_LIFT_M).abs() < 1e-6));
    // Every flattened triangle faces up, so it is lit and never culled from above.
    for t in floor.indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(floor.positions[i as usize]));
        assert!((b - a).cross(c - a).y > 0.0);
    }
    // The recess lies inside the trench's footprint and covers a real share of it.
    let (lo, hi) = floor.positions.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), p| {
        (lo.min(Vec2::new(p[0], p[2])), hi.max(Vec2::new(p[0], p[2])))
    });
    let extent = hi - lo;
    assert!(extent.max_element() > 4.0 && extent.max_element() < 12.0, "recess {extent:?}");
}
