//! Whether the HUD can be read in the middle of a fight: its faces, its figures, its sizes and the
//! colours of the players, in every theme.

use bevy::prelude::*;
use bevy::text::{FontSource, TextLayoutInfo};
use poz2_sim::Faction;

use crate::accessibility::{ColorPalette, NAME_GROUND, contrast, legible, with_palette};
use crate::callout_log::CalloutLogPlugin;
use crate::engine_helpers::font_px;
use crate::input::PlayerControlState;
use crate::lobby::{GameOptions, LobbyState};
use crate::observer_hud::ObserverHudPlugin;
use crate::player_loadouts_tab::PlayerLoadoutsPlugin;
use crate::ui_chrome_tests::{spawn_screen, ui_app};
use crate::ui_theme::{Ground, UiFonts, UiTheme, UiThemeId, UiThemePlugin};

/// Everything a match puts on the screen, open or not.
fn hud(theme: UiThemeId) -> App {
    let mut app = ui_app(1920.0, 1080.0);
    let sim = crate::observer_hud::tests::four_v_four();
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let minimap = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
    app.insert_resource(sim)
        .insert_resource(lobby)
        .init_resource::<PlayerControlState>()
        .insert_resource(GameOptions { ui_theme: theme, battle_log_open: true, ..default() })
        .add_message::<crate::audio::GameSfx>()
        .add_plugins((UiThemePlugin, CalloutLogPlugin, PlayerLoadoutsPlugin, ObserverHudPlugin))
        .add_systems(Startup, crate::pause_banner::spawn_pause_banner)
        .add_systems(Update, crate::gui::sync_m41_hud);
    spawn_screen(&mut app, |commands, icons| {
        crate::spawn_hud(commands, icons);
        crate::minimap::spawn_minimap_and_tacmap(commands, &minimap, None, None);
        crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
        crate::gui::spawn_pause_menu(commands);
        crate::gui::spawn_match_vote_banners(commands);
    });
    app
}

/// Whatever a HUD system spawns, its letters are Barlow in every theme, and none is tiny.
#[test]
fn every_text_of_the_hud_wears_a_barlow_face_and_is_large_enough() {
    for theme in UiThemeId::ALL {
        let mut app = hud(theme);
        let fonts = app.world().resource::<UiFonts>().clone();
        let ours: Vec<FontSource> = [fonts.display, fonts.strong, fonts.body, fonts.paper].map(FontSource::from).to_vec();
        let texts: Vec<(String, FontSource, f32)> = app
            .world_mut()
            .query::<(Entity, &Text, &TextFont)>()
            .iter(app.world())
            .map(|(e, text, font)| (format!("{e} {:?}", text.0), font.font.clone(), font_px(font)))
            .collect();
        assert!(texts.len() > 150, "{theme:?}: {} texts", texts.len());
        for (what, face, px) in texts {
            assert!(ours.contains(&face), "{theme:?}: {what} is set in another face");
            assert!(px >= 12.0, "{theme:?}: {what} at {px} px");
        }
    }
}

/// A counter that runs stands still: every digit is as wide as the next, in every face, as laid
/// out by the engine itself.
#[test]
fn figures_do_not_jitter() {
    let mut app = ui_app(800.0, 600.0);
    let fonts = app.world().resource::<UiFonts>().clone();
    for (name, face) in [("display", fonts.display), ("strong", fonts.strong), ("body", fonts.body), ("paper", fonts.paper)] {
        let widths: Vec<f32> = (0..10)
            .map(|digit| {
                let line = format!("{digit}").repeat(8);
                let font = TextFont { font: face.clone().into(), font_size: FontSize::Px(16.0), ..default() };
                app.world_mut().spawn((Text::new(line), font)).id()
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|text| {
                (0..3).for_each(|_| app.update());
                app.world().get::<TextLayoutInfo>(text).unwrap().size.x
            })
            .collect();
        assert!(widths[0] > 20.0, "{name}: laid out");
        assert!(widths.iter().all(|w| (w - widths[0]).abs() < 0.01), "{name}: {widths:?}");
    }
}

fn player_colors() -> Vec<Color> {
    let mut colors = Vec::new();
    for palette in ColorPalette::ALL {
        with_palette(palette, || {
            for owner in 0..8u8 {
                colors.push(crate::player_color_srgb(owner, owner % 2, 0, 0));
            }
        });
    }
    for unique in [false, true] {
        for owner in 0..8u8 {
            let [r, g, b] = crate::retail_player_color_rgb8(unique, owner, owner % 2, 0, 0);
            colors.push(Color::srgb_u8(r, g, b));
        }
    }
    colors
}

/// The name of every seat, in every palette, on the dark of the HUD and on the sheets of the themes.
#[test]
fn every_player_can_be_read_in_his_own_colour() {
    let mut grounds = vec![NAME_GROUND];
    for id in UiThemeId::ALL {
        grounds.extend([Ground::Sheet, Ground::Dark].map(|ground| UiTheme { id }.palette(ground).window));
    }
    for color in player_colors() {
        for ground in &grounds {
            let ink = legible(color, *ground);
            assert!(contrast(ink, *ground) >= 4.5, "{color:?} on {ground:?} is {ink:?}");
            let (was, is) = (Hsla::from(color), Hsla::from(ink));
            let turned = (was.hue - is.hue).abs();
            assert!(was.saturation < 0.1 || turned.min(360.0 - turned) < 6.0, "{color:?} turned into {ink:?}");
        }
    }
}

/// A colour that can be read is left as it is, and so is how far it can be seen through.
#[test]
fn a_readable_colour_is_not_touched() {
    let light = Color::srgb(0.9, 0.8, 0.3);
    assert_eq!(legible(light, Color::BLACK), light);
    let faint = Color::srgba(0.1, 0.1, 0.5, 0.4);
    assert_eq!(legible(faint, Color::BLACK).alpha(), 0.4);
}

/// Nothing is written to a text, a face or a place while nothing happens.
#[test]
fn a_hud_at_rest_writes_nothing() {
    #[derive(Resource, Default)]
    struct Written(Vec<String>);
    let mut app = hud(UiThemeId::SmokedMinimal);
    (0..5).for_each(|_| app.update());
    app.init_resource::<Written>().add_systems(
        PostUpdate,
        |texts: Query<(Entity, &Text), Or<(Changed<Text>, Changed<TextFont>, Changed<TextColor>)>>, mut out: ResMut<Written>| {
            out.0.extend(texts.iter().map(|(e, t)| format!("{e} {:?}", t.0)));
        },
    );
    // The system's own first look sees everything as new.
    app.update();
    app.world_mut().resource_mut::<Written>().0.clear();
    (0..3).for_each(|_| app.update());
    assert_eq!(app.world().resource::<Written>().0, Vec::<String>::new());
}
