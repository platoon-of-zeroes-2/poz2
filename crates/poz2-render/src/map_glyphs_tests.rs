use poz2_sim::protocol::RETAIL_UNIT_IDENTITIES;

use super::*;
use crate::accessibility::{ColorPalette, with_palette};
use crate::input::m44_lane_b_input_tests::{squad_at, world as match_world};

/// Screen pixels a unit of the corner minimap has at 1080 lines, Compact and Extra Large, and
/// a unit of a squad on the tactical overlay and on the second monitor.
const ON_SCREEN: [f32; 4] = [1.08, 1.44, 2.0, 2.55];

const KINDS: [PointKind; 4] = [PointKind::Victory, PointKind::Fuel, PointKind::Munition, PointKind::Strategic];

fn drawn(glyph: Glyph, k: f32) -> Sprite {
    Sprite::draw(glyph, k, &HashMap::new())
}

/// The glyph on grey ground, its plate in `rgb`.
fn stamped(sprite: &Sprite, turn: f32, rgb: [u8; 3]) -> (Vec<u8>, usize) {
    const SIDE: usize = 65;
    let mut buf = vec![110u8; SIDE * SIDE * 4];
    sprite.stamp(&mut buf, SIDE, (32.0, 32.0), turn, rgb);
    (buf, SIDE)
}

/// What share of the two pictures' marks the pictures do not have in common.
fn apart(a: &Sprite, b: &Sprite, layer: usize) -> f32 {
    let (side, mid) = (a.side.max(b.side) as i32, a.side.max(b.side) as i32 / 2);
    let at = |s: &Sprite, x: i32, y: i32| {
        let half = s.side as i32 / 2;
        let (x, y) = (x - mid + half, y - mid + half);
        let inside = (0..s.side as i32).contains(&x) && (0..s.side as i32).contains(&y);
        if inside { f32::from(s.texels[y as usize * s.side + x as usize][layer]) } else { 0.0 }
    };
    let (mut differ, mut all) = (0.0, 0.0);
    for (x, y) in (0..side * side).map(|i| (i % side, i / side)) {
        let (p, q) = (at(a, x, y), at(b, x, y));
        differ += (p - q).abs();
        all += p.max(q);
    }
    differ / all
}

#[test]
fn no_two_symbols_look_alike_at_any_size_they_are_shown_in() {
    for k in ON_SCREEN {
        for (i, a) in UnitMark::ALL.into_iter().enumerate() {
            for b in UnitMark::ALL.into_iter().skip(i + 1) {
                let (one, other) = (drawn(Glyph::Unit(a), k), drawn(Glyph::Unit(b), k));
                let differ = apart(&one, &other, 3);
                assert!(differ > 0.3, "{a:?} and {b:?} at {k}: {differ:.2}");
            }
        }
        for (i, a) in KINDS.into_iter().enumerate() {
            for b in KINDS.into_iter().skip(i + 1) {
                let differ = apart(&drawn(Glyph::Point(a), k), &drawn(Glyph::Point(b), k), 1);
                assert!(differ > 0.3, "{a:?} and {b:?} at {k}: {differ:.2}");
            }
        }
    }
}

/// A stand-in for missing art stays solid at the size of the corner minimap and does not fade
/// into its plate.
#[test]
fn a_symbol_is_solid_on_the_smallest_minimap() {
    for mark in UnitMark::ALL {
        let sprite = drawn(Glyph::Unit(mark), ON_SCREEN[0]);
        let solid = sprite.texels.iter().filter(|t| t[3] >= 190).count();
        assert!(solid >= 6, "{mark:?}: {solid} solid pixels");
        // And all of it is on its plate.
        assert!(sprite.texels.iter().all(|t| t[3] <= t[1]), "{mark:?} hangs over its plate");
    }
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_symbol_reads_on_every_players_colour_in_every_palette() {
    for palette in ColorPalette::ALL {
        with_palette(palette, || {
            // You, an ally and an enemy, on either team.
            for (owner, team, pid, own_team) in [(0, 0, 0, 0), (2, 0, 0, 0), (1, 1, 0, 0), (1, 1, 1, 1), (0, 0, 1, 1)] {
                let plate = crate::player_color_rgb8(owner, team, pid, own_team);
                let seen = contrast(plate, ink_on(plate));
                assert!(seen >= 3.0, "{palette:?} {plate:?}: {seen:.1}");
            }
        });
    }
}

/// The class comes from the types in the squad's own blueprint.
#[test]
fn every_blueprint_has_the_mark_of_its_class() {
    let mark = |stem: &str| UnitMark::of_blueprint(RetailUnitIdentity::by_sbps(stem).expect("a known squad"));
    for (stem, want) in [
        ("grenadier_squad_mp", UnitMark::Infantry),
        ("captain_squad_mp", UnitMark::Infantry),
        ("sapper_squad_mp", UnitMark::Engineer),
        ("sniper_british_squad_mp", UnitMark::Sniper),
        ("brit_medic_squad_mp", UnitMark::Medic),
        ("dshk_38_hmg_squad_mp", UnitMark::MachineGun),
        ("m1_81mm_mortar_squad_mp", UnitMark::Mortar),
        ("pak43_88mm_at_gun_squad_mp", UnitMark::AtGun),
        ("le_ig_18_inf_support_gun_squad_mp", UnitMark::Howitzer),
        ("m1937_152mm_ml_20_artillery_mp", UnitMark::Howitzer),
        ("kubelwagen_squad_mp", UnitMark::LightVehicle),
        ("m5_halftrack_squad_mp", UnitMark::Halftrack),
        ("katyusha_bm-13n_squad_mp", UnitMark::ArtilleryVehicle),
        ("cromwell_mk4_75mm_squad_mp", UnitMark::MediumTank),
        ("tiger_squad_mp", UnitMark::HeavyTank),
    ] {
        assert_eq!(mark(stem), want, "{stem}");
    }
    for unit in RETAIL_UNIT_IDENTITIES {
        let (w, h) = UnitMark::of_blueprint(unit).half();
        assert_eq!(w > h, unit.body == UnitBody::Vehicle, "{}: only a vehicle's plate is long", unit.sbps);
    }
}

#[test]
fn a_squad_without_a_known_blueprint_goes_by_its_role() {
    let mut w = match_world();
    for (role, want) in [
        (SquadRole::Pioneer, UnitMark::Engineer),
        (SquadRole::MachineGun, UnitMark::MachineGun),
        (SquadRole::AtGun, UnitMark::AtGun),
        (SquadRole::RocketArtillery, UnitMark::ArtilleryVehicle),
    ] {
        let id = squad_at(&mut w, 0, role, 0.0, 0.0);
        w.squads.get_mut(&id).unwrap().retail_squad = "not_a_squad_mp".into();
        assert_eq!(UnitMark::of(&w.squads[&id]), want);
    }
}

/// On a minimap that turns with the camera the symbols stand upright: turned one way by the
/// stamp and the other way by the picture they are what they were.
#[test]
fn a_turned_stamp_is_the_symbol_turned_clockwise() {
    let sprite = drawn(Glyph::Unit(UnitMark::Mortar), 3.0);
    let (straight, side) = stamped(&sprite, 0.0, [40, 90, 200]);
    let (turned, _) = stamped(&sprite, std::f32::consts::FRAC_PI_2, [40, 90, 200]);
    let at = |buf: &[u8], x: usize, y: usize| -> [u8; 3] { buf[(y * side + x) * 4..][..3].try_into().unwrap() };
    for (x, y) in (0..side * side).map(|i| (i % side, i / side)) {
        let (a, b) = (at(&straight, x, y), at(&turned, side - 1 - y, x));
        assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2), "({x}, {y}): {a:?} and {b:?}");
    }
}

/// A redraw draws no shape twice: 48 squads of one kind share one picture.
#[test]
fn a_symbol_is_drawn_once_for_each_size() {
    let mut sheet = GlyphSheet::default();
    let first: *const Sprite = sheet.get(Glyph::Unit(UnitMark::Infantry), 2.0);
    for _ in 0..48 {
        assert!(std::ptr::eq(first, sheet.get(Glyph::Unit(UnitMark::Infantry), 2.0)));
    }
    sheet.get(Glyph::Unit(UnitMark::Infantry), 4.0);
    assert_eq!(sheet.sprites.len(), 2);
}

/// Art with a thin line and art with a solid shape, 12 texels wide on a 36 texel sheet.
fn art(thin: bool) -> Image {
    let mut rgba = vec![0u8; 36 * 36 * 4];
    for (i, texel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % 36, i / 36);
        if (12..24).contains(&x) && (12..24).contains(&y) {
            let white = if thin { x == 17 } else { (13..23).contains(&x) && (13..23).contains(&y) };
            *texel = if white { [255; 4] } else if thin && !(15..20).contains(&x) { [0; 4] } else { [0, 0, 0, 255] };
        }
    }
    crate::ui_chrome::ui_texture(36, 36, rgba, true)
}

/// A squad wears the symbol its blueprint names, once the game's art is there, and its class's
/// until then.
#[test]
fn a_squad_wears_its_own_retail_symbol() {
    let mut w = match_world();
    let id = squad_at(&mut w, 0, SquadRole::MachineGun, 0.0, 0.0);
    let sq = &w.squads[&id];
    let symbol = crate::unit_banner::banner_symbol(sq, w.players[0].faction);
    let (mut images, mut icons, mut sheet) = (Assets::<Image>::default(), UiIconBank::default(), GlyphSheet::default());
    sheet.learn(&w, [sq].into_iter(), &icons, &images);
    assert_eq!(sheet.banner(&w, sq), Glyph::Unit(UnitMark::MachineGun), "no art, no hole");
    icons.handles.insert(symbol.to_string(), images.add(art(true)));
    sheet.learn(&w, [sq].into_iter(), &icons, &images);
    let glyph = sheet.banner(&w, sq);
    assert_eq!(glyph, Glyph::Symbol(UnitMark::MachineGun, symbol));
    let sprite = sheet.get(glyph, 3.625);
    assert!(sprite.texels.iter().filter(|t| t[3] >= 250).count() > 12, "its white is there");
    assert!(sprite.texels.iter().any(|t| t[2] >= 200), "and its black outline");
    // The same squad in another army's hands wears that army's.
    w.players[0].faction = if w.players[0].faction == Faction::British { Faction::Soviet } else { Faction::British };
    let taken = crate::unit_banner::banner_symbol(&w.squads[&id], w.players[0].faction);
    let expected = if taken == symbol { glyph } else { Glyph::Unit(UnitMark::MachineGun) };
    assert_eq!(sheet.banner(&w, &w.squads[&id]), expected);
}

#[test]
fn thin_art_is_drawn_bolder_and_solid_art_as_it_is() {
    let of = |thin| SymbolArt::of(36, 36, crate::engine_helpers::pixels(&art(thin))).expect("art");
    let row = |a: &SymbolArt| (0..36).filter(|x| a.ink[17 * 36 + x] > 0.9).count();
    assert_eq!(row(&of(true)), 3, "one texel to either side");
    assert_eq!(row(&of(false)), 10);
    assert_eq!(of(false).content, [12, 12, 24, 24]);
    assert!(SymbolArt::of(36, 36, &[0; 36 * 36 * 4]).is_none(), "nothing on it");
    assert!(SymbolArt::of(36, 36, &[255; 8]).is_none(), "cut short");
}

/// With the game installed: every squad's symbol is there and bright enough to read at the
/// size the tactical map draws it in, and on the corner minimap at every graphics quality.
#[test]
fn every_retail_symbol_reads_on_both_maps() {
    let Some(retail) = crate::ui_chrome_tests::retail() else {
        return;
    };
    // Texels of a unit, and how many white ones the thinnest gun has to keep: the same share of
    // its plate at every size.
    for (k, least) in [(2.0, 12), (3.625, 40), (4.0, 48)] {
        let mut faint = Vec::new();
        for unit in RETAIL_UNIT_IDENTITIES {
            let Some((_, _, symbol)) = crate::gui::squad_retail_icons(unit.faction, unit.sbps, "") else {
                continue;
            };
            let icon = retail.icons.get(symbol).unwrap_or_else(|| panic!("{}: no {symbol}", unit.sbps));
            let art = SymbolArt::of(icon.width as usize, icon.height as usize, &icon.rgba).expect(symbol);
            let mark = UnitMark::of_blueprint(unit);
            let sprite = Sprite::draw(Glyph::Symbol(mark, symbol), k, &HashMap::from([(symbol, art)]));
            let white = sprite.texels.iter().filter(|t| t[3] >= 200).count();
            if white < least {
                faint.push(format!("{} ({symbol}): {white}", unit.sbps));
            }
        }
        assert!(faint.is_empty(), "at {k}: {faint:#?}");
    }
}
