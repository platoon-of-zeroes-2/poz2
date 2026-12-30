//! #111: hulls that can be seen for what colour they are, on snow and off it.

use bevy::prelude::*;
use poz2_map::ScenarioMap;
use poz2_map::catalog::RETAIL_AUTOMATCH_LINEUP;

use crate::building_texture_audit::modded_vfs;
use crate::units::{self, ARMOUR_PAINT_BRIGHT, ARMOUR_TINT, PreloadedUnitArt, UnitArtKind, UnitMaterialImages, WinterPaint};

fn painted(paint: f32) -> UnitMaterialImages {
    UnitMaterialImages { diffuse: Some(crate::handle_from_u128(7)), paint: Some(paint), ..default() }
}

fn hull(paint: f32) -> StandardMaterial {
    units::unit_standard_material(UnitArtKind::BritishTank, "hull", painted(paint))
}

#[test]
fn issue111_dark_paint_is_brought_up_in_its_own_hue() {
    let tint = ARMOUR_TINT.to_linear();
    let bright = hull(ARMOUR_PAINT_BRIGHT * 1.5).base_color.to_linear();
    assert!((bright.red - tint.red).abs() < 1e-6 && (bright.blue - tint.blue).abs() < 1e-6, "pale paint is left as it was");

    let dark = hull(ARMOUR_PAINT_BRIGHT * 0.25).base_color.to_linear();
    let by = dark.green / tint.green;
    assert!(by > 2.0, "{by}");
    assert!((dark.red / tint.red - by).abs() < 1e-4 && (dark.blue / tint.blue - by).abs() < 1e-4, "one factor, one hue");
    // Darker paint is still the darker paint, and black stays black.
    let mut last = 0.0;
    for paint in [0.002, 0.005, 0.01, 0.02, 0.04, 0.08, 0.16] {
        let seen = paint * units::armour_paint_lift(paint);
        assert!(seen > last, "{paint} drawn as {seen}, no brighter than {last}");
        last = seen;
    }
    assert!(0.002 * units::armour_paint_lift(0.002) < ARMOUR_PAINT_BRIGHT * 0.2);

    // Men, and armour with no sheet at all, take no part in it.
    let man = units::unit_standard_material(UnitArtKind::SovietInfantry, "tunic", painted(0.005));
    assert!(man.base_color.to_linear().green <= 1.0);
}

#[test]
fn issue111_the_middle_of_a_sheet_is_its_paint() {
    // Whitewash on a third of it and an empty corner do not change what the coat is.
    let sheet: Vec<u8> = (0..700)
        .flat_map(|i| match i % 10 {
            0..3 => [250, 250, 250, 255],
            3 => [0, 0, 0, 255],
            _ => [60, 70, 50, 255],
        })
        .collect();
    let green = units::paint_luminance(&[60, 70, 50, 255]);
    assert!((units::paint_luminance(&sheet) - green).abs() < 1e-6 && green > 0.04 && green < 0.07);
    assert_eq!(units::paint_luminance(&[]), 0.0);
}

#[test]
fn issue111_only_a_winter_coat_has_the_light_of_the_snow_and_a_wreck_loses_it() {
    let plain = hull(0.02);
    assert_eq!(plain.emissive, LinearRgba::BLACK, "nothing is lit on a green map");
    let coat = units::winter_coat_material(UnitArtKind::BritishTank, "hull", painted(0.02));
    assert_eq!((coat.base_color, &coat.base_color_texture), (plain.base_color, &plain.base_color_texture));
    assert_eq!(coat.emissive_texture, coat.base_color_texture, "it shines in its own colours");
    let (paint, light) = (coat.base_color.to_linear(), coat.emissive);
    let share = light.green / paint.green;
    assert!((0.2..0.6).contains(&share), "{share}");
    assert!((light.red / paint.red - share).abs() < 1e-5 && (light.blue / paint.blue - share).abs() < 1e-5);

    let burnt = crate::tank_wrecks::wreck_material(&coat, default(), None);
    assert_eq!(burnt.base.emissive, LinearRgba::BLACK);
    assert_eq!(burnt.base.base_color, coat.base_color);
}

/// The coat of paint of `kind`, as bright as it is drawn, or `None` without the archives.
fn drawn_paint(vfs: &poz2_vfs::Vfs, kind: UnitArtKind) -> Option<f32> {
    let model_path = units::retail_rgm_of(kind)?;
    let art = PreloadedUnitArt::load_targets(vfs, [(kind, model_path)]);
    let model = art.models.get(&kind)?;
    let hull = &model.materials[&units::painted_hull(vfs, kind, model_path, model)?];
    let path = poz2_art::BlueprintArtIndex::resolve_rgt_path(vfs, hull.diffuse_tex.as_deref()?)?;
    let paint = units::paint_luminance(&poz2_art::RgtTexture::parse(&vfs.read(&path).ok()?).ok()?.decode_rgba8());
    Some(paint * units::armour_paint_lift(paint))
}

/// No army's tanks are black: the darkest sheets of the British and Americans come within reach
/// of the Soviet and German ones.
#[test]
fn issue111_no_armys_hulls_are_black() {
    use UnitArtKind as K;
    let Some(vfs) = modded_vfs() else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return;
    };
    let tanks = [
        K::BritishTank, K::BritishComet, K::BritishHeavyTank, K::BritishAec, K::BritishCentaur, K::UsfTank, K::SovietTank, K::GermanTank,
        K::GermanPanther, K::GermanStug, K::OkwPuma,
    ];
    for kind in tanks {
        let paint = drawn_paint(&vfs, kind).unwrap_or_else(|| panic!("{kind:?} has a painted hull"));
        println!("{kind:?} {:.2} of bright paint", paint / ARMOUR_PAINT_BRIGHT);
        assert!(paint > ARMOUR_PAINT_BRIGHT * 0.45, "{kind:?} is drawn in {paint}");
    }
}

/// Winter paint goes with retail's winter art. Several green ranked maps carry a snow depth and
/// had their tanks whitewashed for it.
#[test]
fn issue111_winter_paint_goes_by_the_art_of_the_scene_and_not_by_its_snow_depth() {
    let Some(vfs) = modded_vfs() else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return;
    };
    let (mut white, mut green_with_depth) = (0, 0);
    for (name, _) in RETAIL_AUTOMATCH_LINEUP {
        let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let winter_art = crate::map_skins::of_map(&vfs, &map).iter().any(|s| s == "winter");
        assert_eq!(WinterPaint::for_map(&vfs, &map).0, winter_art, "{name}");
        white += usize::from(winter_art);
        green_with_depth += usize::from(!winter_art && map.atmosphere().is_some_and(|a| a.snow_depth > 0.0));
    }
    assert!(white >= 8, "{white} ranked maps are winter maps");
    assert!(green_with_depth > 0, "some green map has a snow depth, or this test says nothing");
}

/// By how much the parts of `kind` are brighter than the plain tint, every factor once.
fn factors(vfs: &poz2_vfs::Vfs, kind: UnitArtKind) -> Vec<f32> {
    let path = units::retail_rgm_of(kind).unwrap_or_else(|| panic!("{kind:?} has a retail model"));
    let mut art = PreloadedUnitArt::load_targets(vfs, [(kind, path)]);
    let (mut meshes, mut materials) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default());
    let (mut images, mut ibp) = (Assets::<Image>::default(), Assets::default());
    let lib = units::UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
    let mut greens: Vec<f32> =
        lib.parts[&kind].iter().map(|(_, m)| materials.get(m).unwrap().base_color.to_linear().green).collect();
    // Skin and glass have colours of their own.
    greens.retain(|g| *g != 1.0);
    greens.sort_by(f32::total_cmp);
    greens.dedup();
    greens.iter().map(|g| g / ARMOUR_TINT.to_linear().green).collect()
}

/// A vehicle is brightened as one thing, by its coat of paint: a German tank's black tracks were
/// drawn two and a half times as bright as they are beside a hull left as it was. What has no
/// coat (mines, wire, tank traps, machine guns) is left alone.
#[test]
fn issue111_tracks_and_guns_go_by_the_paint_of_their_hull() {
    use UnitArtKind as K;
    let Some(vfs) = modded_vfs() else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return;
    };
    for (kind, by) in [
        (K::BritishTank, 1.8..=2.6), (K::UsfTank, 1.8..=2.6), (K::UsfAtGun, 1.2..=1.8), (K::GermanPanther, 0.99..=1.01),
        (K::GermanAtGun, 0.99..=1.01), (K::OkwSturmtiger, 0.99..=1.15), (K::OkwKubelwagen, 0.99..=1.3),
        (K::LandMine, 0.99..=1.01), (K::BarbedWire, 0.99..=1.01), (K::TankTrap, 0.99..=1.01), (K::UsfHmgGun, 0.99..=1.01),
        (K::BritishHmgGun, 0.99..=1.01), (K::PickupBren, 0.99..=1.01),
    ] {
        let seen = factors(&vfs, kind);
        assert_eq!(seen.len(), 1, "{kind:?} is drawn by more than one factor: {seen:?}");
        assert!(by.contains(&seen[0]), "{kind:?}: {seen:?}");
    }
}
