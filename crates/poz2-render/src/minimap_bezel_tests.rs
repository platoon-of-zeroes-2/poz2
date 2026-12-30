//! The pads as the retail frames paint them, and the buttons that have to be on them.

use bevy::input::ButtonState;
use poz2_art::RgbaIcon;

use super::*;
use crate::gui::{MINIMAP_VIEWPORT_CIRCLE, MinimapButtonsRoot};
use crate::hud_scale::{HudScale, MinimapSize, minimap_factor_in, ui_scale_for};
use crate::lobby::GameOptions;
use crate::lobby::loadout_drag::tests::{mouse, point};
use crate::minimap::MinimapInteractive;
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{overlap, rect_of, retail, spawn_screen, ui_app, with};

const FRAMES: [&str; 2] =
    ["COH2SeasonalStyles_HUD_Summer_MinimapOnly_Frame", "COH2SeasonalStyles_HUD_Winter_MinimapOnly_Frame"];
const SCREENS: [(f32, f32); 7] = [
    (1280.0, 720.0),
    (1920.0, 1080.0),
    (2560.0, 1440.0),
    (3840.0, 2160.0),
    (3440.0, 1440.0),
    (5120.0, 1440.0),
    (1366.0, 768.0),
];

/// Brightness of the art at a point between its pixels.
fn brightness(art: &RgbaIcon, x: f32, y: f32) -> f32 {
    let at = |x: f32, y: f32| {
        let (x, y) = (x.clamp(0.0, art.width as f32 - 1.0) as usize, y.clamp(0.0, art.height as f32 - 1.0) as usize);
        let px = &art.rgba[(y * art.width as usize + x) * 4..][..4];
        px[..3].iter().map(|c| f32::from(*c)).sum::<f32>() / 3.0 * f32::from(px[3]) / 255.0
    };
    let (x, y) = (x - 0.5, y - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (x, y) = (x.floor(), y.floor());
    let row = |y: f32| at(x, y) * (1.0 - fx) + at(x + 1.0, y) * fx;
    row(y) * (1.0 - fy) + row(y + 1.0) * fy
}

/// The median brightness along the `arc` (degrees, clockwise from the right) of a circle: a
/// rivet or a scratch on it changes nothing.
fn ring(art: &RgbaIcon, centre: Vec2, radius: f32, arc: (i32, i32)) -> f32 {
    let mut round: Vec<f32> = (arc.0..arc.1)
        .step_by(5)
        .map(|deg| centre + Vec2::from_angle((deg as f32).to_radians()) * radius)
        .map(|p| brightness(art, p.x, p.y))
        .collect();
    round.sort_unstable_by(f32::total_cmp);
    round[round.len() / 2]
}

/// The centre and the radius, in pixels of the art, of the dark circle nearest to `about` that
/// stands out most from the steel on both sides of it. The lobe is `open` towards the map and
/// has steel only inside its rounded end.
fn dark_circle(art: &RgbaIcon, about: Pad, open: bool) -> (Vec2, f32) {
    let arc = if open { (-50, 140) } else { (0, 360) };
    let size = Vec2::new(art.width as f32, art.height as f32);
    let (at, r) = (about.centre * size, about.radius * size.x);
    let mut best = (f32::MAX, at, r);
    for (i, j) in (-16..=16).flat_map(|i| (-16..=16).map(move |j| (i, j))) {
        let centre = at + Vec2::new(i as f32, j as f32) * 0.25;
        for step in -8..=8 {
            let radius = r + step as f32 * 0.5;
            let inside = ring(art, centre, radius - 2.5, arc);
            let around = if open { inside } else { (inside + ring(art, centre, radius + 2.5, arc)) * 0.5 };
            let depth = ring(art, centre, radius, arc) - around;
            if depth < best.0 {
                best = (depth, centre, radius);
            }
        }
    }
    assert!(best.0 < -25.0, "no pad near {at}: {}", best.0);
    (best.1, best.2)
}

/// On an installed game: the pads of both frames, found by the dark groove round each, and the
/// edge of the lobe's rounded end.
#[test]
fn live_the_pads_are_where_the_retail_frames_paint_them() {
    let Some(retail) = retail() else { return };
    for frame in FRAMES {
        let art = &retail.icons[frame];
        assert_eq!((art.width as f32, art.height as f32), RETAIL_MINIMAP_FRAME_PX, "{frame}");
        for (name, pad, open) in
            [("top left", TOP_LEFT, false), ("top right", TOP_RIGHT, false), ("right", RIGHT, false), ("lobe", LOBE, true)]
        {
            let (centre, radius) = dark_circle(art, pad, open);
            let kept = pad.centre * Vec2::from(RETAIL_MINIMAP_FRAME_PX);
            let near = 0.8;
            let what = format!("{frame}, {name}: painted at {centre} r {radius}, kept as {kept}");
            assert!(centre.distance(kept) <= near, "{what}");
            assert!((radius - pad.radius * RETAIL_MINIMAP_FRAME_PX.0).abs() <= near, "{what}");
        }
    }
}

/// On an installed game: what is drawn on each button's sprite, idle or lit, has its middle
/// where [`MinimapAction::figure_centre`] says.
#[test]
fn live_every_figure_is_centred_on_its_pad() {
    let Some(retail) = retail() else { return };
    for action in MinimapAction::ALL {
        let (idle, over, _) = action.art();
        // The lit player list wears a glow on one side, which moves its middle but not its men.
        for (sprite, near) in [(idle, 1.0), (over, 1.5)] {
            let art = &retail.icons[sprite];
            let drawn = art.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, px)| px[3] > 96);
            let mut figure: Option<Rect> = None;
            for (i, _) in drawn {
                let at = Vec2::new((i % art.width as usize) as f32, (i / art.width as usize) as f32);
                let px = Rect::from_corners(at, at + 1.0);
                figure = Some(figure.map_or(px, |f| f.union(px)));
            }
            let middle = figure.expect("a figure").center();
            let kept = Vec2::from(action.figure_centre());
            assert!(middle.distance(kept) <= near, "{sprite}: drawn about {middle}, kept as {kept}");
        }
    }
}

/// The windowless app has no renderer to say what is seen, and Bevy's focus pass asks.
fn see_everything(mut nodes: Query<&mut InheritedVisibility, With<Node>>) {
    nodes.iter_mut().for_each(|mut seen| *seen = InheritedVisibility::VISIBLE);
}

/// The minimap alone with its buttons, kept in place by the match's own systems.
fn minimap(w: f32, h: f32, options: GameOptions) -> App {
    let mut app = ui_app(w, h);
    let sim = crate::observer_hud::tests::four_v_four();
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let map = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
    app.insert_resource(PlayerControlState::default())
        .insert_resource(UiScale(ui_scale_for(Vec2::new(w, h), options.hud_scale, true)))
        .insert_resource(options)
        .add_systems(Update, (crate::hud_scale::sync_minimap_size, place_bezel_buttons).chain())
        .add_systems(PreUpdate, see_everything.before(bevy::ui::UiSystems::Focus));
    spawn_screen(&mut app, |commands, icons| {
        crate::minimap::spawn_minimap_and_tacmap(commands, &map, icons.get("none"), icons.get(FRAMES[0]));
        crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, poz2_sim::Faction::Soviet);
    });
    app
}

fn button(app: &mut App, want: BezelButton) -> Entity {
    let all = with::<BezelButton>(app);
    all.into_iter().find(|e| app.world().get::<BezelButton>(*e) == Some(&want)).expect("the button")
}

fn round_apart(a: Rect, b: Rect) -> bool {
    a.center().distance(b.center()) >= (a.width() + b.width()) * 0.5
}

/// Both sizes on every monitor, at every HUD scale: each button is as big as its pad and dead
/// centre on it, as laid out, and touches neither another button nor the live map.
#[test]
fn every_button_is_dead_centre_on_its_pad_at_every_size() {
    for (w, h) in SCREENS {
        let mut app = minimap(w, h, GameOptions::default());
        for (scale, size) in HudScale::ALL.into_iter().flat_map(|s| MinimapSize::ALL.map(|m| (s, m))) {
            let ui = ui_scale_for(Vec2::new(w, h), scale, true);
            let options = GameOptions { hud_scale: scale, minimap_size: size, ..Default::default() };
            app.insert_resource(UiScale(ui)).insert_resource(options);
            (0..3).for_each(|_| app.update());
            let at = format!("{w}x{h} {} {size:?}", scale.label());
            let k = minimap_factor_in(HudLayout::Classic, size, Vec2::new(w, h) / ui);
            // The frame as it is on the screen, not as the sizes say it should be.
            let rim = with::<MinimapButtonsRoot>(&mut app)[0];
            let rim = rect_of(app.world(), rim).expect("the frame");
            let px = 1.0 / ui;
            assert!((rim.width() - MINIMAP_BOX_PX.0 * k).abs() <= px, "{at}: {rim:?}");
            let mut placed: Vec<(BezelButton, Rect)> = Vec::new();
            for this in BezelButton::ALL {
                let e = button(&mut app, this);
                let rect = rect_of(app.world(), e).expect("shown");
                let pad = rim.min + this.pad().centre * rim.size();
                // The frame's edge, the button's and its size are each rounded to a whole pixel.
                let off = (rect.center() - pad).abs().max_element();
                assert!(off <= 1.25 * px, "{at} {this:?}: {} is not on {pad}", rect.center());
                assert!((rect.width() - 2.0 * this.pad().radius * rim.width()).abs() <= px, "{at} {this:?}: {rect:?}");
                assert!((rect.width() - rect.height()).abs() <= 1.01 * px, "{at} {this:?}: round, {rect:?}");
                assert_eq!(app.world().get::<Node>(e).map(|n| n.border_radius), Some(BorderRadius::MAX), "{at} {this:?}");
                assert!(rect.min.cmpge(rim.min).all() && rect.max.cmple(rim.max).all(), "{at} {this:?} on the frame");
                let (x, y, r) = MINIMAP_VIEWPORT_CIRCLE;
                let map = Rect::from_center_half_size(rim.min + Vec2::new(x, y) * k, Vec2::splat(r * k));
                assert!(round_apart(rect, map), "{at} {this:?}: {rect:?} on the map {map:?}");
                for (other, theirs) in &placed {
                    assert!(round_apart(rect, *theirs), "{at}: {this:?} {rect:?} on {other:?} {theirs:?}");
                }
                placed.push((this, rect));
                // The figure or the label in the middle of the button.
                let child = app.world().get::<Children>(e).expect("a face")[0];
                let face = rect_of(app.world(), child).expect("shown");
                let middle = match this {
                    BezelButton::Rim(action) if app.world().get::<ImageNode>(child).is_some() => {
                        face.min + face.size() * Vec2::from(action.figure_centre()) / Vec2::from(action.retail_size())
                    }
                    _ => face.center(),
                };
                assert!(middle.distance(rect.center()) <= 1.5 * px, "{at} {this:?}: {middle} in {rect:?}");
                assert!(face.width() <= rect.width() + px, "{at} {this:?}: {face:?} in {rect:?}");
            }
            // Steel under every button the frame has no pad for.
            let sockets: Vec<Rect> =
                with::<BezelSocket>(&mut app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            let bare = |b: &&(BezelButton, Rect)| retail().is_none() || !b.0.is_painted();
            assert_eq!(sockets.len(), placed.iter().filter(bare).count(), "{at}");
            for (this, rect) in placed.iter().filter(bare) {
                let under = sockets.iter().find(|s| s.center().distance(rect.center()) <= 1.5 * px);
                assert!(under.is_some_and(|s| s.width() + px >= rect.width()), "{at} {this:?}: {rect:?}");
            }
        }
    }
}

/// A button takes the pointer over its whole circle and no further: a miss stays on the steel,
/// where it is no click on the battlefield either.
#[test]
fn a_button_is_hit_over_its_circle_and_no_further() {
    for (w, h) in [(1920.0, 1080.0), (3840.0, 2160.0)] {
        for size in MinimapSize::ALL {
            let mut app = minimap(w, h, GameOptions { minimap_size: size, ..Default::default() });
            app.add_systems(Update, crate::hud_layout::hold_console_clicks);
            for this in BezelButton::ALL {
                let e = button(&mut app, this);
                let rect = rect_of(app.world(), e).unwrap();
                let r = rect.width() * 0.5;
                let inside = [(0.0, 0.0, true), (0.8, 0.93, true), (3.9, 0.93, true)];
                let outside = [(0.8, 1.1, false), (3.9, 1.1, false)];
                for (angle, reach, hit) in inside.into_iter().chain(outside) {
                    app.world_mut().resource_mut::<PlayerControlState>().ui_pointer_busy = false;
                    let at = rect.center() + Vec2::from_angle(angle) * r * reach;
                    point(&mut app, at);
                    mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
                    let pressed = app.world().get::<Interaction>(e) == Some(&Interaction::Pressed);
                    assert_eq!(pressed, hit, "{w}x{h} {size:?} {this:?} at {reach} of its radius, {angle} rad");
                    let map = with::<MinimapInteractive>(&mut app)[0];
                    let disc = rect_of(app.world(), map).unwrap();
                    let on_disc = !hit && at.distance(disc.center()) < disc.width() * 0.5;
                    let on_map = app.world().get::<Interaction>(map) != Some(&Interaction::None);
                    assert_eq!(on_map, on_disc, "{w}x{h} {size:?} {this:?}: the steel is no part of the map");
                    let busy = app.world().resource::<PlayerControlState>().ui_pointer_busy;
                    assert!(hit || on_map || busy, "{w}x{h} {size:?} {this:?}: the miss is a click on the ground");
                    mouse(&mut app, MouseButton::Left, ButtonState::Released);
                }
            }
        }
    }
}

/// On a pad the label is ink on steel that lights up under the pointer and while its map is
/// open; in Compact's row both are plain steel buttons, and the sockets are gone.
#[test]
fn the_map_buttons_wear_the_pads_and_go_back_to_compacts_row() {
    let mut app = minimap(1920.0, 1080.0, GameOptions::default());
    let look = |app: &mut App, this: BezelButton| {
        let e = button(app, this);
        let child = app.world().get::<Children>(e).unwrap()[0];
        let plate = app.world().get::<ImageNode>(e).is_some_and(|i| i.color.alpha() > 0.0);
        (plate, app.world().get::<TextColor>(child).unwrap().0, rect_of(app.world(), e).unwrap())
    };
    for this in [BezelButton::TacticalMap, BezelButton::SecondMonitor] {
        let (plate, ink, _) = look(&mut app, this);
        assert_eq!((plate, ink), (false, INK), "{this:?}: no box over the pad");
    }
    app.world_mut().resource_mut::<PlayerControlState>().show_tactical_map = true;
    app.update();
    assert_eq!(look(&mut app, BezelButton::TacticalMap).1, INK_LIT, "its map is open");
    assert_eq!(look(&mut app, BezelButton::SecondMonitor).1, INK);

    let on_pad = look(&mut app, BezelButton::SecondMonitor).2;
    app.world_mut().resource_mut::<GameOptions>().hud_layout = HudLayout::Compact;
    (0..3).for_each(|_| app.update());
    let map = with::<crate::minimap::MinimapPicture>(&mut app)[0];
    let map = rect_of(app.world(), map).unwrap();
    for this in [BezelButton::TacticalMap, BezelButton::SecondMonitor] {
        let (plate, ink, rect) = look(&mut app, this);
        assert!(plate && ink.luminance() > 0.5 && !overlap(rect, map), "{this:?}: {rect:?}");
    }
    assert!(with::<BezelSocket>(&mut app).iter().all(|e| rect_of(app.world(), *e).is_none()));
    app.world_mut().resource_mut::<GameOptions>().hud_layout = HudLayout::Classic;
    (0..3).for_each(|_| app.update());
    assert_eq!(look(&mut app, BezelButton::SecondMonitor), (false, INK, on_pad), "and back");
}

/// `2ND` under the pointer does what `[F9]` does, at both sizes of the minimap.
#[test]
fn the_2nd_button_and_f9_open_and_close_the_second_map() {
    use crate::second_monitor_window::{SecondMap, run_second_monitor_window};
    for size in MinimapSize::ALL {
        let mut app = minimap(1920.0, 1080.0, GameOptions { minimap_size: size, ..Default::default() });
        let sim = crate::observer_hud::tests::four_v_four();
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let maps = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
        // Closing the window takes its camera away, which the renderer wants to hear of.
        app.add_plugins(bevy::extract::sync_world::SyncWorldPlugin::<bevy::render::RenderApp>::default());
        app.insert_resource(maps).init_resource::<SecondMap>().add_systems(Update, run_second_monitor_window);
        let open = |app: &mut App| with::<SecondMonitorTacMapWindow>(app).len();
        let e = button(&mut app, BezelButton::SecondMonitor);
        let at = rect_of(app.world(), e).unwrap();
        for (spot, want) in [(at.center(), 1), (at.center() + at.width() * 0.4, 1), (at.center(), 0)] {
            point(&mut app, spot);
            // The corner of the button's box is off its circle and changes nothing.
            mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
            app.update();
            mouse(&mut app, MouseButton::Left, ButtonState::Released);
            assert_eq!(open(&mut app), want, "{size:?}: pressed at {spot} of {at:?}");
        }
        for want in [1, 0] {
            crate::second_monitor_window::tests::tap_f9(&mut app);
            assert_eq!(open(&mut app), want, "{size:?}: F9");
        }
    }
}
