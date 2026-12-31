//! The three themes: what they save, how they read, and that a switch repaints what stands there.

use super::*;
use crate::lobby::widgets::{button, text};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome_tests::{ui_app, with};

#[test]
fn a_theme_is_saved_by_name_and_older_files_get_the_default() {
    for id in UiThemeId::ALL {
        let options = GameOptions { ui_theme: id, ..default() };
        let json = serde_json::to_string(&options).unwrap();
        assert!(json.contains(&format!("\"ui_theme\":\"{id:?}\"")), "{json}");
        assert_eq!(serde_json::from_str::<GameOptions>(&json).unwrap().ui_theme, id);
    }
    let mut old = serde_json::to_value(GameOptions { ui_theme: UiThemeId::ClassicGunmetal, ..default() }).unwrap();
    old.as_object_mut().unwrap().remove("ui_theme");
    assert_eq!(serde_json::from_value::<GameOptions>(old).unwrap().ui_theme, UiThemeId::SmokedMinimal);
    // One odd value does not cost the player the rest of the file.
    for (odd, want) in [
        (serde_json::json!("gone"), UiThemeId::SmokedMinimal),
        (serde_json::Value::Null, UiThemeId::SmokedMinimal),
        (serde_json::json!(3), UiThemeId::SmokedMinimal),
        (serde_json::json!("classic gunmetal"), UiThemeId::ClassicGunmetal),
    ] {
        let mut file = serde_json::to_value(GameOptions { master_volume: 0.25, ..default() }).unwrap();
        file["ui_theme"] = odd.clone();
        let read = serde_json::from_value::<GameOptions>(file).unwrap_or_else(|e| panic!("{odd}: {e}"));
        assert_eq!((read.ui_theme, read.master_volume), (want, 0.25), "{odd}");
    }
}

#[test]
fn the_options_step_through_the_themes_both_ways() {
    use crate::lobby::OptionsRow::UiTheme as Row;
    let mut options = GameOptions::default();
    let mut seen = Vec::new();
    for _ in UiThemeId::ALL {
        seen.push(options.value_text(Row));
        options.nudge(Row, 1);
    }
    assert_eq!(seen, ["Smoked Minimal", "Field Manual Parchment", "Classic Gunmetal"]);
    assert_eq!(options.ui_theme, UiThemeId::SmokedMinimal, "and round");
    options.nudge(Row, -1);
    assert_eq!(options.ui_theme, UiThemeId::ClassicGunmetal);
}

fn luminance(c: Color) -> f32 {
    let c = c.to_linear();
    0.2126 * c.red + 0.7152 * c.green + 0.0722 * c.blue
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top` as it looks over `under`.
fn over(top: Color, under: Color) -> Color {
    let (t, u) = (top.to_srgba(), under.to_srgba());
    let mix = |t: f32, u: f32| u + (t - u) * top.alpha();
    Color::srgb(mix(t.red, u.red), mix(t.green, u.green), mix(t.blue, u.blue))
}

/// Letters are readable on their sheet, with the brightest snow of a wallpaper behind it.
#[test]
fn every_ink_is_readable_on_its_sheet() {
    for id in UiThemeId::ALL {
        let p = UiTheme { id }.palette(Ground::Sheet);
        let behind = over(p.scrim, Color::srgb(0.85, 0.87, 0.90));
        let sheet = over(p.panel, behind);
        for (what, ink, least) in [
            ("ink", p.ink, 7.0),
            ("soft", p.ink_soft, 4.5),
            ("muted", p.ink_muted, 3.6),
            ("accent", p.accent, 3.6),
            ("good", p.good, 3.6),
            ("bad", p.bad, 3.0),
        ] {
            let ratio = contrast(ink, sheet);
            assert!(ratio >= least, "{id:?} {what}: {ratio:.1}");
        }
        for (what, ink, fill) in [("go", p.go_ink, p.go), ("stop", p.stop_ink, p.stop)] {
            assert!(contrast(ink, fill) >= 4.0, "{id:?} {what}: {:.1}", contrast(ink, fill));
        }
    }
}

/// So they are in the shade at the edges of an open wallpaper, where no theme lays paper.
#[test]
fn every_ink_is_readable_in_the_shade_over_a_winter() {
    for id in UiThemeId::ALL {
        let p = UiTheme { id }.palette(Ground::Dark);
        assert!(!p.paper, "{id:?}");
        let behind = over(p.scrim, Color::srgb(0.85, 0.87, 0.90));
        let shade = over(if p.riveted_plates { p.panel } else { p.veil }, behind);
        for (what, ink, least) in [
            ("ink", p.ink, 7.0),
            ("soft", p.ink_soft, 7.0),
            ("muted", p.ink_muted, 4.5),
            ("accent", p.accent, 4.5),
            ("good", p.good, 4.5),
            ("bad", p.bad, 4.5),
        ] {
            assert!(contrast(ink, shade) >= least, "{id:?} {what}: {:.1}", contrast(ink, shade));
        }
    }
}

/// The painter tells its own colours from the lobby's, or it would take one for the other.
#[test]
fn no_theme_paints_in_a_colour_the_lobby_gives_a_meaning() {
    let meanings = [PAPER, BUTTON_TEXT, MUTED, BRASS, GO_EDGE, GOOD, BAD];
    for id in [UiThemeId::SmokedMinimal, UiThemeId::FieldManualParchment] {
        for ground in [Ground::Sheet, Ground::Dark] {
            let p = UiTheme { id }.palette(ground);
            for source in meanings {
                let ink = p.ink_for(source);
                assert!(!meanings.contains(&ink), "{id:?} {ground:?}: {source:?} becomes {ink:?}");
            }
        }
    }
    // Under the pointer a fill still says what it said.
    for (fill, tone) in Tone::FILLS {
        for pointer in [Interaction::None, Interaction::Hovered, Interaction::Pressed] {
            assert_eq!(Tone::of(crate::lobby::button_hover_style(fill, STEEL_EDGE, pointer).0), tone, "{fill:?} {pointer:?}");
        }
    }
}

#[derive(Component)]
struct Said;

/// A small themed screen: a sheet, a chip the lobby's systems repaint each frame, a line of text.
fn screen(gold: bool) -> App {
    let mut app = ui_app(1920.0, 1080.0);
    app.insert_resource(GameOptions::default()).add_plugins(UiThemePlugin);
    app.world_mut().commands().spawn((ThemeRoot, Node { width: Val::Px(600.0), height: Val::Px(400.0), ..default() })).with_children(|root| {
        let node = Node { width: Val::Px(500.0), height: Val::Px(300.0), padding: UiRect::all(Val::Px(20.0)), ..default() };
        sheet(root, Skin::Dossier, node, (), |panel| {
            button(panel, (), "Press", (), Val::Px(120.0), 40.0, 14.0, if gold { GO } else { ROW_BG }, STEEL_EDGE);
            text(panel, "A line", 14.0, PAPER, None, Said);
        });
    });
    settle(&mut app);
    app
}

fn settle(app: &mut App) {
    (0..4).for_each(|_| app.update());
}

fn wear(app: &mut App, id: UiThemeId) {
    app.world_mut().resource_mut::<GameOptions>().ui_theme = id;
    settle(app);
}

/// Round through every theme and back: what was written once is told in each of them, plates come
/// and go, and the first theme looks as it did.
#[test]
fn a_switch_repaints_what_is_already_there() {
    let mut app = screen(false);
    let said = with::<Said>(&mut app)[0];
    let chip = with::<ThemedButton>(&mut app)[0];
    let panel = with::<Skin>(&mut app)[0];
    let look = |app: &App| {
        let ink = app.world().get::<TextColor>(said).unwrap().0;
        let edge = app.world().get::<BorderColor>(chip).unwrap().top;
        let plates = [chip, panel].map(|e| app.world().get::<Chrome>(e).copied());
        (ink, edge, plates)
    };
    let first = look(&app);
    let smoked = UiPalette::smoked();
    assert_eq!(first, (smoked.ink, Color::NONE, [None, None]));

    wear(&mut app, UiThemeId::FieldManualParchment);
    let paper = UiPalette::parchment();
    assert_eq!(look(&app), (paper.ink, Color::NONE, [None, None]));
    let sheet = with::<Paper>(&mut app)[0];
    assert_ne!(app.world().get::<Node>(sheet).unwrap().display, Display::None, "the paper lies there");

    wear(&mut app, UiThemeId::ClassicGunmetal);
    let (ink, _, plates) = look(&app);
    assert_eq!(ink, PAPER, "the lobby's own colours");
    assert_eq!(plates, [Some(Chrome::Auto), Some(Chrome::Plate(Plate::RivetedFrame))]);
    assert_eq!(app.world().get::<Node>(sheet).unwrap().display, Display::None);

    wear(&mut app, UiThemeId::SmokedMinimal);
    assert_eq!(look(&app), first, "as it was");
    let light = app.world().get::<ImageNode>(chip).expect("the light it stands in");
    assert!(app.world().resource::<UiKit>().glow == light.image && app.world().get::<ImageNode>(panel).is_none(), "no plate is left over");

    // News from the lobby gets through, in the colour the theme has for it.
    app.world_mut().get_mut::<TextColor>(said).unwrap().0 = BAD;
    app.world_mut().get_mut::<BackgroundColor>(chip).unwrap().0 = BRASS_DIM;
    settle(&mut app);
    assert_eq!(look(&app), (smoked.bad, smoked.accent, [None, None]));
}

/// Only what a screen marks is themed: the rest of the lobby stays steel.
#[test]
fn a_screen_without_the_mark_is_left_alone() {
    let mut app = ui_app(1280.0, 720.0);
    app.insert_resource(GameOptions { ui_theme: UiThemeId::FieldManualParchment, ..default() }).add_plugins(UiThemePlugin);
    app.world_mut().commands().spawn(Node { width: Val::Px(600.0), height: Val::Px(400.0), ..default() }).with_children(|root| {
        button(root, (), "Press", (), Val::Px(120.0), 40.0, 14.0, ROW_BG, STEEL_EDGE);
        text(root, "A line", 14.0, PAPER, None, Said);
    });
    settle(&mut app);
    let said = with::<Said>(&mut app)[0];
    assert_eq!(app.world().get::<TextColor>(said).unwrap().0, PAPER);
    let press = with::<Button>(&mut app)[0];
    assert_eq!(app.world().get::<Chrome>(press), Some(&Chrome::Auto));
}

#[test]
fn the_paper_is_in_the_program() {
    let paper = paper_image().expect("it decodes");
    assert!(paper.width() <= 512 && paper.height() <= 512 && PARCHMENT.len() < 150_000);
}

/// The metal is small enough to ship, and as light or dark as the ink on it takes it to be.
#[test]
fn the_metal_is_in_the_program() {
    for (jpeg, mean) in [(BRASS_PLATE, BRASS_MEAN), (CRIMSON_PLATE, CRIMSON_MEAN)] {
        assert!(jpeg.len() < 60_000);
        let (width, height, rgba) = crate::menu_themes::jpeg::decode(jpeg).expect("it decodes");
        assert!(width <= 512 && height <= 512);
        let pixels = rgba.as_chunks::<4>().0;
        let sum = |i: usize| pixels.iter().map(|p| f32::from(p[i])).sum::<f32>() / pixels.len() as f32 / 255.0;
        let mean = mean.to_srgba();
        for (is, told) in [(sum(0), mean.red), (sum(1), mean.green), (sum(2), mean.blue)] {
            assert!((is - told).abs() < 0.03, "{is} is told as {told}");
        }
    }
}

/// All four faces carry every letter the menus write in them, and figures line up in columns.
#[test]
fn the_faces_know_every_letter_and_their_digits_share_a_width() {
    let marks = "\u{b7}\u{d7}\u{2212}/%#+";
    for face in [DISPLAY_FACE, STRONG_FACE, BODY_FACE, PAPER_FACE] {
        let set = crate::ui_font::menu_face(face);
        assert!(crate::ui_font::font_covers(&set, crate::ui_font::REQUIRED_UI_GLYPHS));
        assert!(crate::ui_font::font_covers(&set, marks));
        assert!(crate::ui_font::tests::bevy_takes(&set));
        let (plain, even) = (crate::ui_font::tests::digit_widths(face), crate::ui_font::tests::digit_widths(&set));
        assert!(plain.iter().any(|w| *w != plain[0]) && even.iter().all(|w| *w == even[0]), "{plain:?} {even:?}");
        // Of normal width, or no star and no arrow would be looked for in another face.
        assert_eq!(crate::ui_font::tests::width_class(&set), 5);
    }
}

#[derive(Component)]
struct Heading;

/// Each theme sets its headings and its running text, new or already there.
#[test]
fn a_switch_changes_the_faces_too() {
    for retail in [false, true] {
        let mut app = screen(false);
        // With an installed game the test's own app has its face already.
        app.world_mut().remove_resource::<crate::ui_font::RetailBody>();
        if retail {
            app.insert_resource(crate::ui_font::RetailBody);
        }
        let root = with::<ThemeRoot>(&mut app)[0];
        app.world_mut().commands().entity(root).with_children(|root| {
            text(root, "A heading", 24.0, PAPER, None, Heading);
        });
        settle(&mut app);
        let (said, heading) = (with::<Said>(&mut app)[0], with::<Heading>(&mut app)[0]);
        let fonts = app.world().resource::<UiFonts>().clone();
        let steel = if retail { Handle::default() } else { fonts.body.clone() };
        for (id, body) in [
            (UiThemeId::SmokedMinimal, &fonts.body),
            (UiThemeId::FieldManualParchment, &fonts.paper),
            (UiThemeId::ClassicGunmetal, &steel),
            (UiThemeId::SmokedMinimal, &fonts.body),
        ] {
            wear(&mut app, id);
            let face = |app: &App, e| app.world().get::<TextFont>(e).unwrap().font.clone();
            assert_eq!((face(&app, said), face(&app, heading)), (body.clone().into(), fonts.display.clone().into()), "{id:?}");
        }
    }
}

/// Running text on a row that is pressed whole is in the same face before a switch as after one.
#[test]
fn a_row_keeps_the_running_face_in_steel() {
    #[derive(Component)]
    struct Under;
    let mut app = screen(false);
    assert!(app.is_plugin_added::<crate::typography::TypographyPlugin>(), "what gives headings the serif");
    app.insert_resource(crate::ui_font::RetailBody);
    let title = app.world_mut().resource_mut::<Assets<Font>>().add(Font::from_bytes(DISPLAY_FACE.to_vec()));
    app.insert_resource(crate::hud_panels::BoldUiFont(title));
    wear(&mut app, UiThemeId::ClassicGunmetal);
    let root = with::<ThemeRoot>(&mut app)[0];
    app.world_mut().commands().entity(root).with_children(|root| {
        root.spawn((Button, Node::default())).with_children(|row| {
            text(row, "What it does", 14.0, PAPER, None, (Under, Face::Body));
        });
    });
    settle(&mut app);
    let under = with::<Under>(&mut app)[0];
    let face = |app: &App| app.world().get::<TextFont>(under).unwrap().font.clone();
    assert_eq!(face(&app), FontSource::default());
    wear(&mut app, UiThemeId::SmokedMinimal);
    wear(&mut app, UiThemeId::ClassicGunmetal);
    assert_eq!(face(&app), FontSource::default());
}

/// A list with a line on every row has no plates, and its chosen row still says so.
#[test]
fn a_chosen_row_is_lit_in_every_theme_and_has_no_plate() {
    assert_eq!(ThemedButton::Row.plate(), None);
    for id in UiThemeId::ALL {
        let palette = UiTheme { id }.palette(Ground::Sheet);
        let [quiet, on] = [Tone::Quiet, Tone::On].map(|tone| palette.button(ThemedButton::Row, tone, Interaction::None));
        assert_eq!((quiet.light, quiet.edge), (None, Color::NONE), "{id:?}");
        assert!(on.light.is_some_and(|(light, _)| light == Light::Beam) && on.edge == palette.accent, "{id:?}");
        let under = palette.button(ThemedButton::Row, Tone::Quiet, Interaction::Hovered);
        assert!(under.light.is_some() && under.light != on.light, "{id:?}");
    }
}

/// A button over the battlefield is read on snow as well as in a wood at night.
#[test]
fn a_pill_is_readable_over_any_ground() {
    for id in UiThemeId::ALL {
        let palette = UiTheme { id }.palette(Ground::Dark);
        for (tone, pointer) in [(Tone::Quiet, Interaction::None), (Tone::Quiet, Interaction::Hovered), (Tone::On, Interaction::None)] {
            let paint = palette.button(ThemedButton::Pill, tone, pointer);
            for ground in [Color::srgb(0.92, 0.94, 0.97), Color::srgb(0.45, 0.40, 0.28), Color::BLACK] {
                let ratio = contrast(paint.ink, over(paint.fill, ground));
                assert!(ratio >= 4.5, "{id:?} {tone:?} {pointer:?} over {ground:?}: {ratio:.1}");
            }
        }
    }
}

/// The main button keeps its dark metal while there is nothing to start, on paper too.
#[test]
fn an_unlit_main_button_still_says_what_it_is_for() {
    for id in UiThemeId::ALL {
        for ground in [Ground::Sheet, Ground::Dark, Ground::Paper] {
            let paint = UiTheme { id }.palette(ground).button(ThemedButton::Cta, Tone::Off, Interaction::None);
            let ratio = contrast(paint.ink, Color::linear_rgb(0.09, 0.07, 0.04));
            assert!(ratio >= 3.0, "{id:?} {ground:?}: {ratio:.1}");
        }
    }
}

/// The paper of a window that scrolls goes to its edge, not only to where the padding begins.
#[test]
fn a_window_that_scrolls_is_paper_to_the_edge() {
    let mut world = World::new();
    world.commands().spawn(Node::default()).with_children(|root| {
        sheet(root, Skin::Window, Node { overflow: Overflow::scroll_y(), ..default() }, (), |_| {});
        sheet(root, Skin::Window, Node::default(), (), |_| {});
    });
    world.flush();
    let mut sheets = world.query::<(&Node, &Skin, Has<crate::ui_layout_fixes::FillsThePadding>)>();
    let found: Vec<_> = sheets.iter(&world).map(|(node, _, whole)| (node.overflow == Overflow::scroll_y(), whole)).collect();
    assert!(found.len() == 2 && found.contains(&(true, true)) && found.contains(&(false, false)), "{found:?}");
}

/// The dark is whole where the words stand, and ends without an edge.
#[test]
fn a_veil_has_no_edge() {
    for veil in Veil::ALL {
        let at: Vec<f32> = (0..=200).map(|i| veil.shade(i as f32 / 200.0)).collect();
        assert!(at[..(veil.holds() * 200.0) as usize].iter().all(|shade| *shade == 1.0) && at[200] == 0.0);
        assert!(at.windows(2).all(|two| two[1] <= two[0] && two[0] - two[1] < 0.03), "{veil:?}: no step to see");
    }
    let pixel = |veil: Veil, first: bool| {
        let data = veil.picture().data.expect("drawn here");
        if first { data[3] } else { data[data.len() - 1] }
    };
    for (veil, dark_first) in [(Veil::Left, true), (Veil::Top, true), (Veil::Right, false), (Veil::Bottom, false)] {
        assert_eq!((pixel(veil, dark_first), pixel(veil, !dark_first)), (255, 0), "{veil:?}");
    }
}

#[test]
fn a_thin_line_is_a_whole_pixel_in_a_small_window_too() {
    let mut app = ui_app(1280.0, 720.0);
    app.add_plugins(UiThemePlugin);
    let border = UiRect::bottom(Val::Px(1.0));
    let pick = app.world_mut().spawn((Button, ThemedButton::Pick, Node { border, ..default() })).id();
    let line = app.world_mut().spawn((Skin::Hairline, Node { height: Val::Px(1.0), width: Val::Percent(100.0), ..default() })).id();
    let thick = app.world_mut().spawn((Button, ThemedButton::Tool, Node { border: UiRect::all(Val::Px(1.5)), ..default() })).id();
    for scale in [0.85, 1.0, 0.75, 1.333] {
        app.world_mut().resource_mut::<UiScale>().0 = scale;
        app.update();
        let node = |e| app.world().get::<Node>(e).unwrap();
        for side in [node(pick).border.bottom, node(line).height] {
            let Val::Px(px) = side else { panic!("{side:?}") };
            let drawn = px * scale;
            assert!((1.0..1.01).contains(&drawn) || scale > 1.0 && px == 1.0, "{px} at {scale}");
        }
        assert_eq!((node(pick).border.top, node(line).width), (Val::Px(0.0), Val::Percent(100.0)));
        assert_eq!(node(thick).border, UiRect::all(Val::Px(1.5)));
    }
}
