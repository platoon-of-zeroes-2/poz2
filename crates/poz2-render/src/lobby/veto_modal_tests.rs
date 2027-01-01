//! The maps to veto over the War Room: every window, every size, every theme, and what a click does.

use bevy::ui::CalculatedClip;
use poz2_net::ranked_map_pool;

use super::*;
use crate::lobby::online::search_tests::{button_of, full_search, line_of, war_room, wear};
use crate::hud_scale::{HudScale, ui_scale_for};
use crate::lobby::online::apply_online_button;
use crate::party_and_ladder::tests::{SIZES, settle};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, shown, with};
use crate::ui_button::Button;
use crate::ui_theme::{OUTLINE, UiThemeId};

fn open(w: f32, h: f32, tab: TeamSize) -> App {
    let mut online = full_search();
    online.veto_tab = tab;
    online.veto_modal_open = true;
    war_room(w, h, online)
}

/// The War Room as it first opens.
fn plain() -> OnlineState {
    let mut online = OnlineState::default();
    online.automatch_open = true;
    online
}

fn press(app: &mut App, b: M78Button) {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    apply_online_button(&mut app.world_mut().resource_mut::<OnlineState>(), &mut state, b);
    settle(app);
}

/// Everything under the modal's root, itself included.
fn parts(app: &mut App) -> Vec<Entity> {
    let is_modal = |app: &App, e: Entity| app.world().get::<M78Layer>(e) == Some(&M78Layer::MapVetoes);
    let root = with::<M78Layer>(app).into_iter().find(|e| is_modal(app, *e)).expect("the modal");
    let (mut all, mut next) = (Vec::new(), vec![root]);
    while let Some(e) = next.pop() {
        all.push(e);
        next.extend(app.world().get::<Children>(e).into_iter().flatten());
    }
    all
}

/// The modal's own window: the War Room keeps others, hidden.
fn window_of(app: &mut App) -> Entity {
    let is_window = |app: &App, e: Entity| app.world().get(e) == Some(&Skin::Window);
    parts(app).into_iter().find(|e| is_window(app, *e)).expect("its window")
}

fn tiles(app: &mut App) -> Vec<(u8, Entity, Rect)> {
    let all = with::<M78Button>(app);
    let tile = |e: Entity| match app.world().get::<M78Button>(e) {
        Some(M78Button::AmVeto(i)) => Some((*i, e, rect_of(app.world(), e)?)),
        _ => None,
    };
    let mut tiles: Vec<_> = all.into_iter().filter_map(tile).collect();
    tiles.sort_by_key(|(i, ..)| *i);
    tiles
}

/// The part of `e` that its scrolling parent leaves to be seen.
fn seen(app: &App, e: Entity, rect: Rect) -> Rect {
    let k = app.world().get::<ComputedNode>(e).unwrap().inverse_scale_factor();
    app.world().get::<CalculatedClip>(e).map_or(rect, |c| rect.intersect({
        let cut = crate::engine_helpers::clip_box(c);
        Rect { min: cut.min * k, max: cut.max * k }
    }))
}

/// Nothing cut, nothing over anything, nothing off the screen; and every map can be scrolled to.
fn the_maps_fit((w, h): (f32, f32), scale: HudScale) {
    for (tab, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
        let mut app = open(w, h, mode);
        app.world_mut().resource_mut::<UiScale>().0 = ui_scale_for(Vec2::new(w, h), scale, false);
        settle(&mut app);
        for id in UiThemeId::ALL {
            wear(&mut app, id);
            let what = format!("{w}x{h}, {}, {id:?}", mode.label());
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            let window = window_of(&mut app);
            let window = rect_of(app.world(), window).unwrap();
            assert!(window.width() <= MODAL_W + 0.5 && window.height() <= screen.height() * 0.841, "{what}: {window:?}");
            assert!((window.center() - screen.center()).length() < 2.0, "{what}: in the middle");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
            let mut buttons: Vec<Rect> = Vec::new();
            for e in parts(&mut app) {
                let Some(rect) = rect_of(app.world(), e).filter(|_| shown(app.world(), e)) else { continue };
                let visible = seen(&app, e, rect);
                if visible.is_empty() {
                    continue;
                }
                assert!(screen.contains(visible.min) && screen.contains(visible.max), "{what}: {visible:?}");
                if app.world().get::<Button>(e).is_some() {
                    assert!(window.contains(visible.min) && window.contains(visible.max), "{what}: {visible:?} out of {window:?}");
                    assert!(buttons.iter().all(|other| !overlap(visible, *other)), "{what}: {visible:?} over another");
                    buttons.push(visible);
                }
            }
            let maps = tiles(&mut app);
            assert_eq!(maps.len(), ranked_map_pool(mode).len(), "{what}: exactly its maps");
            let columns = maps.iter().filter(|(_, _, rect)| (rect.min.y - maps[0].2.min.y).abs() < 1.0).count();
            assert!(COLUMNS.contains(&columns), "{what}: {columns} beside each other");
        }
        // Down to the last map.
        app.insert_resource(ButtonInput::<KeyCode>::default());
        for _ in 0..4 {
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::PageDown);
            app.world_mut().run_schedule(Update);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        }
        settle(&mut app);
        let (_, last, rect) = *tiles(&mut app).last().unwrap();
        assert!((seen(&app, last, rect).height() - rect.height()).abs() < 1.5, "{w}x{h}, {}: the last map in full", mode.label());
        // Another size starts at its top.
        press(&mut app, M78Button::AmVetoTab(((tab + 1) % 4) as u8));
        let (_, first, rect) = tiles(&mut app)[0];
        assert!((seen(&app, first, rect).height() - rect.height()).abs() < 1.5, "{w}x{h}: from the top again");
    }
}

#[test]
fn the_maps_fit_1280x720() {
    the_maps_fit(SIZES[0], HudScale::Auto);
}

#[test]
fn the_maps_fit_1920x1080() {
    the_maps_fit(SIZES[1], HudScale::Auto);
}

#[test]
fn the_maps_fit_2560x1440() {
    the_maps_fit(SIZES[2], HudScale::Auto);
}

#[test]
fn the_maps_fit_3840x2160() {
    the_maps_fit(SIZES[3], HudScale::Auto);
}

#[test]
fn the_maps_fit_1280x720_at_the_largest_scale() {
    the_maps_fit(SIZES[0], HudScale::P175);
}

/// The window is one size, to the pixel, for however many maps a queue has, and no queue leaves
/// a row of it empty.
#[test]
fn the_window_of_the_maps_is_the_same_for_every_size() {
    for (w, h) in SIZES {
        for id in UiThemeId::ALL {
            let mut app = open(w, h, TeamSize::OneVOne);
            wear(&mut app, id);
            let mut frames = Vec::new();
            for tab in 0..4 {
                press(&mut app, M78Button::AmVetoTab(tab));
                let what = format!("{w}x{h}, {id:?}, tab {tab}");
                let window = window_of(&mut app);
                frames.push((rect_of(app.world(), window).unwrap(), button_of(&mut app, M78Button::AmCloseVetoes)));
                let grid = with::<VetoGrid>(&mut app)[0];
                let grid = rect_of(app.world(), grid).unwrap();
                let foot = tiles(&mut app).last().unwrap().2.max.y;
                assert!(foot > grid.max.y - TILE_H * 0.5, "{what}: the maps end at {foot} in {grid:?}");
            }
            assert!(frames.windows(2).all(|pair| pair[0] == pair[1]), "{w}x{h}, {id:?}: {frames:?}");
        }
    }
}

/// Without a map in it the grid takes the same room.
#[test]
fn the_window_does_not_shrink_with_an_empty_grid() {
    for (w, h) in SIZES {
        let mut app = open(w, h, TeamSize::ThreeVThree);
        let window = window_of(&mut app);
        let before = rect_of(app.world(), window);
        let grid = with::<VetoGrid>(&mut app)[0];
        app.world_mut().entity_mut(grid).despawn_children();
        settle(&mut app);
        assert_eq!(rect_of(app.world(), window), before, "{w}x{h}");
    }
}

/// Few maps stand in three columns, and all rows that fit share the height; a tile never gets
/// flatter than it is anywhere else.
#[test]
fn few_maps_get_larger_tiles() {
    assert_eq!(tiling(9, 780.0), (3, 253.0));
    assert_eq!(tiling(15, 780.0), (4, 187.0));
    assert_eq!(tiling(9, 500.0), (4, TILE_H), "scrolls");
    assert_eq!(tiling(2, 780.0), (3, 1.5 * TILE_H));
    assert_eq!(tiling(0, 0.0).1, TILE_H);
}

/// Each size has its own ranked maps and its own three vetoes, one tab beside the other.
#[test]
fn every_size_has_a_tab_with_its_own_maps() {
    let mut app = war_room(1920.0, 1080.0, plain());
    press(&mut app, M78Button::AmOpenVetoes);
    for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
        press(&mut app, M78Button::AmVetoTab(i as u8));
        assert_eq!(tiles(&mut app).len(), ranked_map_pool(mode).len(), "{mode:?}: exactly its pool");
        for map in 0..=i as u8 {
            press(&mut app, M78Button::AmVeto(map));
        }
        assert_eq!(line_of(&mut app, M78Text::AmVetoTitle), format!("{} / 3 VETOED", (i + 1).min(3)));
    }
    let vetoes = |app: &App| TeamSize::AUTOMATCH.map(|mode| app.world().resource::<OnlineState>().vetoes_of(mode).len());
    assert_eq!(vetoes(&app), [1, 2, 3, 3], "each size keeps its own");
    assert!(line_of(&mut app, M78Text::AmVetoNote).contains("spent"), "why a fourth is not struck");
    // Clear takes back this size's alone.
    press(&mut app, M78Button::AmClearVetoes);
    assert_eq!(vetoes(&app), [1, 2, 3, 0]);
    assert_eq!(line_of(&mut app, M78Text::AmVetoTitle), "0 / 3 VETOED");
    assert_eq!(line_of(&mut app, M78Text::AmVetoNote), VETO_NOTE);
}

/// A struck map wears the cross and the stamp, in crimson, and loses them with the veto.
#[test]
fn a_struck_map_is_crossed_out() {
    let mut app = open(1920.0, 1080.0, TeamSize::FourVFour);
    let crossed = |app: &mut App| -> Vec<u8> {
        let marks = with::<VetoMark>(app);
        let mut on: Vec<u8> =
            marks.into_iter().filter(|e| rect_of(app.world(), *e).is_some()).map(|e| app.world().get::<VetoMark>(e).unwrap().0).collect();
        on.sort_unstable();
        on
    };
    let edge = |app: &mut App, i| {
        let tile = button_of(app, M78Button::AmVeto(i));
        app.world().get::<BorderColor>(tile).unwrap().top
    };
    assert_eq!(crossed(&mut app), [0, 1, 2]);
    for id in UiThemeId::ALL {
        wear(&mut app, id);
        assert_eq!((edge(&mut app, 0), edge(&mut app, 3)), (OUTLINE, OUTLINE), "{id:?}: the cross says it");
    }
    press(&mut app, M78Button::AmVeto(1));
    assert_eq!(crossed(&mut app), [0, 2]);
    // While a search runs they stand as they are.
    app.world_mut().resource_mut::<OnlineState>().am_since = Some(std::time::Instant::now());
    for b in [M78Button::AmVeto(0), M78Button::AmClearVetoes] {
        press(&mut app, b);
        assert_eq!(crossed(&mut app), [0, 2], "{b:?}");
    }
    assert!(line_of(&mut app, M78Text::AmVetoNote).contains("while you search"));
}

/// The War Room has one row for them, which says how many are struck and leads here.
#[test]
fn the_war_room_counts_the_vetoes_and_opens_the_maps() {
    let mut app = war_room(1280.0, 720.0, plain());
    assert!(tiles(&mut app).is_empty(), "no map in the War Room itself");
    assert_eq!(line_of(&mut app, M78Text::AmVetoSummary), "1v1 \u{b7} 0/3 vetoed");
    button_of(&mut app, M78Button::AmOpenVetoes);
    // Another tab was looked at last: it opens on a size that is searched for.
    app.world_mut().resource_mut::<OnlineState>().veto_tab = TeamSize::FourVFour;
    press(&mut app, M78Button::AmOpenVetoes);
    assert_eq!(app.world().resource::<OnlineState>().veto_tab, TeamSize::OneVOne);
    assert!(!tiles(&mut app).is_empty());
    press(&mut app, M78Button::AmVeto(4));
    press(&mut app, M78Button::AmCloseVetoes);
    assert!(tiles(&mut app).is_empty() && app.world().resource::<OnlineState>().automatch_open);
    assert_eq!(line_of(&mut app, M78Text::AmVetoSummary), "1v1 \u{b7} 1/3 vetoed");
    press(&mut app, M78Button::AmMode(1));
    assert_eq!(line_of(&mut app, M78Text::AmVetoSummary), "1v1 1/3 \u{b7} 2v2 0/3");
}

/// Without an install every map is asked for once, and its slate and name stay.
#[test]
fn a_map_without_a_picture_keeps_its_name() {
    let mut app = open(1280.0, 720.0, TeamSize::OneVOne);
    let pool = ranked_map_pool(TeamSize::OneVOne);
    (0..pool.len()).for_each(|_| app.update());
    let cache = app.world().resource::<VetoThumbCache>();
    assert!(pool.iter().all(|stem| cache.pictures.get(stem) == Some(&None)));
    assert!(with::<VetoThumb>(&mut app).into_iter().all(|e| rect_of(app.world(), e).is_none()));
    assert!(!line_of(&mut app, M78Text::AmVeto(0)).is_empty());
    press(&mut app, M78Button::CloseAutomatch);
    assert!(app.world().resource::<VetoThumbCache>().pictures.is_empty(), "they go with the War Room");
}

/// With the game installed every ranked map has its aerial picture, small enough to keep.
#[test]
fn the_ranked_maps_are_seen_from_the_air() {
    let Some(retail) = crate::ui_chrome_tests::retail() else { return };
    let lobby = LobbyState::new(poz2_map::catalog::scan_official_mp_maps(&retail.vfs, None), "maps/test.sgb", true);
    let stems = ranked_map_pool(TeamSize::OneVOne);
    let seen = stems.iter().filter_map(|stem| read_thumb(&retail.vfs, &lobby, stem)).inspect(|picture| {
        assert!(picture.width > 32 && picture.width <= THUMB_PX, "{}x{}", picture.width, picture.height);
        assert_eq!(picture.rgba.len(), (picture.width * picture.height * 4) as usize);
        assert!(picture.rgba.iter().skip(3).step_by(4).all(|alpha| *alpha == 255));
    });
    assert!(seen.count() * 4 > stems.len() * 3, "nearly every map");
}

/// A picture that was read hangs on its map's tile, darkens with a veto and is let go of with
/// the War Room.
#[test]
fn a_picture_hangs_on_its_tile_while_the_war_room_is_open() {
    let mut app = open(1920.0, 1080.0, TeamSize::OneVOne);
    let stem = ranked_map_pool(TeamSize::OneVOne)[2].to_string();
    let handle = app.world_mut().resource_mut::<Assets<Image>>().add(cross_picture());
    let picture = Some((handle.clone(), Vec2::new(512.0, 512.0)));
    app.world_mut().resource_mut::<VetoThumbCache>().pictures.insert(stem, picture);
    settle(&mut app);
    let hung = |app: &mut App| {
        let all = with::<VetoThumb>(app);
        let e = all.into_iter().find(|e| app.world().get::<VetoThumb>(*e).unwrap().0 == 2).unwrap();
        (rect_of(app.world(), e), app.world().get::<ImageNode>(e).unwrap().clone())
    };
    let (place, image) = hung(&mut app);
    assert!(place.is_some() && image.image == handle && image.color == Color::WHITE);
    let part = image.rect.expect("a part of the picture in the shape of the tile");
    let place = place.unwrap();
    assert!((part.width() / part.height() - place.width() / place.height()).abs() < 0.02, "{part:?} in {place:?}");
    press(&mut app, M78Button::AmVeto(2));
    assert!(hung(&mut app).1.color.to_srgba().red < 0.5, "struck");
    press(&mut app, M78Button::AmVetoTab(3));
    press(&mut app, M78Button::AmVetoTab(0));
    assert_eq!(hung(&mut app).1.image, handle);
    press(&mut app, M78Button::CloseAutomatch);
    assert_eq!(hung(&mut app).1.image, Handle::default());
}

/// A match that begins while the maps are open: its wheel is not theirs.
#[test]
fn the_wheel_is_the_matchs_once_the_menu_is_gone() {
    let mut app = open(1280.0, 720.0, TeamSize::FourVFour);
    let left = |app: &mut App, open: bool| {
        app.world_mut().resource_mut::<LobbyState>().open = open;
        let window = app.world_mut().query::<(Entity, &Window)>().single(app.world()).unwrap().0;
        let turn = MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit: MouseScrollUnit::Line, x: 0.0, y: -1.0, window };
        app.init_resource::<Messages<MouseWheel>>();
        app.world_mut().write_message(turn);
        app.world_mut().run_schedule(Update);
        let mut events = app.world_mut().resource_mut::<Messages<MouseWheel>>();
        events.drain().count()
    };
    assert_eq!(left(&mut app, true), 0, "taken by the maps");
    assert_eq!(left(&mut app, false), 1);
}

/// What a broken map mod may bring is no picture, and never one the graphics card refuses.
#[test]
fn a_picture_of_no_maps_shape_is_none() {
    let of = |width: u32, height: u32| {
        small(poz2_map::RgbaImage { width, height, rgba: vec![9; (width * height * 4) as usize] }).map(|p| (p.width, p.height))
    };
    assert_eq!(of(1024, 768), Some((512, 384)));
    assert_eq!(of(300, 200), Some((300, 200)));
    assert_eq!((of(2048, 2), of(16, 20_000)), (None, None));
    assert!(of(1024, 2).is_some_and(|(_, height)| height > 0));
}

#[test]
fn halving_keeps_the_mean() {
    let picture = poz2_map::RgbaImage { width: 4, height: 2, rgba: (0..32).map(|i| i as u8 * 4).collect() };
    let half = halve(picture);
    assert_eq!((half.width, half.height, half.rgba.len()), (2, 1, 8));
    assert_eq!(half.rgba[0], 40, "of 0, 16, 64 and 80");
}
