use bevy::input::ButtonState;
use bevy::input::mouse::MouseWheel;

use super::*;
use crate::gui::CommanderPreviewText;
use crate::lobby::loadout_drag::tests::{WINDOWS, click_at, mouse, picker, place, point, settle, state};
use crate::lobby::online::{M78Button, OnlineState, handle_online_buttons};
use crate::lobby::session_room::{SessionRoom, publish_session_loadout};
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{cut_texts, describe, flat_boxes, overlap, rect_of, text_size, with};

fn screen(app: &App, w: f32, h: f32) -> Rect {
    Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0)
}

/// Layout rounds each box to whole pixels within its parent, so a nested one can stand a pixel out.
fn within(outer: Rect, inner: Rect) -> bool {
    let outer = outer.inflate(1.5);
    outer.contains(inner.min) && outer.contains(inner.max)
}

/// The window's frame and the scrim under it.
fn frame_of(app: &mut App) -> (Entity, Entity) {
    let layers = with::<LobbyOverlayLayer>(app).into_iter();
    let scrim = layers.filter(|e| *app.world().get::<LobbyOverlayLayer>(*e).unwrap() == LobbyOverlayLayer::LoadoutModal);
    let scrim = scrim.last().unwrap();
    (scrim, app.world().get::<Children>(scrim).unwrap()[0])
}

fn text_box(app: &mut App, role: LobbyTextRole) -> (Rect, Vec2, String) {
    let found = with::<LobbyTextRole>(app).into_iter().find(|e| *app.world().get::<LobbyTextRole>(*e).unwrap() == role);
    let e = found.unwrap();
    let laid = text_size(app.world().get::<bevy::text::TextLayoutInfo>(e).unwrap());
    (rect_of(app.world(), e).unwrap(), laid, app.world().get::<Text>(e).unwrap().0.clone())
}

/// The window stands clear of every edge by the same margin, everything in it clear of its border
/// by another, and the dark behind it covers the whole screen.
#[test]
fn the_window_has_even_margins_and_covers_the_menu() {
    for (w, h) in WINDOWS {
        for tab in 0..2 {
            let mut app = picker(w, h, Faction::Wehrmacht, tab);
            let what = format!("{w}x{h} tab {tab}");
            let screen = screen(&app, w, h);
            let (scrim, frame) = frame_of(&mut app);
            let shade = rect_of(app.world(), scrim).unwrap();
            assert!(within(shade, screen), "{what}: {shade:?} leaves some of {screen:?}");
            assert!(app.world().get::<BackgroundColor>(scrim).unwrap().0.alpha() >= 0.95, "{what}");
            // One flat box: no plate with a second frame in it.
            assert!(app.world().get::<Chrome>(frame).is_none() && app.world().get::<ImageNode>(frame).is_none(), "{what}");
            let window = rect_of(app.world(), frame).unwrap();
            let outer = [window.min.x, window.min.y, screen.max.x - window.max.x, screen.max.y - window.max.y];
            for gap in outer {
                assert!((gap - OUTER).abs() < 1.0, "{what}: margins {outer:?}");
            }
            let inside = window.inflate(-(INNER + 1.0));
            let mut rows = Vec::new();
            for row in app.world().get::<Children>(frame).unwrap() {
                let rect = rect_of(app.world(), *row).unwrap();
                assert!(within(inside, rect), "{what}: {} {rect:?} leaves {inside:?}", describe(app.world(), *row));
                assert!(rows.iter().all(|other| !overlap(rect, *other)), "{what}: {}", describe(app.world(), *row));
                rows.push(rect);
            }
            assert!(rows.len() == 5 && (inside.max.y - rows[4].max.y).abs() <= 1.0, "{what}: {rows:?}");
            // Every button on show is inside, apart from its neighbours, and nothing is cut.
            let buttons: Vec<(LobbyButton, Rect)> = with::<LobbyButton>(&mut app)
                .into_iter()
                .filter(|e| {
                    let mut up = Some(*e);
                    while let Some(at) = up.filter(|at| *at != frame) {
                        up = app.world().get::<ChildOf>(at).map(|p| p.parent());
                    }
                    up.is_some()
                })
                .filter_map(|e| Some((*app.world().get::<LobbyButton>(e).unwrap(), rect_of(app.world(), e)?)))
                .filter(|(button, _)| !matches!(button, LobbyButton::LoadoutCard(_) | LobbyButton::LoadoutScroll))
                .collect();
            assert!(buttons.len() >= 16, "{what}: {buttons:?}");
            for (i, (button, rect)) in buttons.iter().enumerate() {
                assert!(within(inside, *rect), "{what}: {button:?} {rect:?}");
                assert!(buttons[i + 1..].iter().all(|(_, other)| !overlap(*rect, *other)), "{what}: {button:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
        }
    }
}

/// Each slot shows the picture and the whole name of what is in it, whichever that is.
#[test]
fn a_slot_holds_every_name_in_full() {
    for (w, h) in WINDOWS {
        for army in Faction::all() {
            // The smallest window has the narrowest slots.
            if h > 720.0 && army != Faction::Soviet {
                continue;
            }
            let mut app = picker(w, h, army, 0);
            let commanders: Vec<u32> = army.commander_roster().iter().map(|row| row.server_id).collect();
            let mut bulletins: Vec<_> = army.equippable_bulletins();
            bulletins.sort_by_key(|row| std::cmp::Reverse(roster_text(row.name).len()));
            for (round, ids) in commanders.chunks(3).enumerate() {
                {
                    let mut state = app.world_mut().resource_mut::<LobbyState>();
                    let picks: Vec<u32> = ids.iter().chain(commanders.iter().filter(|id| !ids.contains(id))).take(3).copied().collect();
                    state.local_retail_commanders.copy_from_slice(&picks);
                    for (slot, row) in bulletins.iter().skip(round * 3).take(3).enumerate() {
                        state.local_retail_bulletins[slot] = Some(row.server_id);
                    }
                    state.loadout_focus = (round % 3) as u8;
                }
                (0..4).for_each(|_| app.update());
                for which in 0..6u8 {
                    let tile = place(&mut app, LobbyButton::EquippedSlot(which));
                    let (rect, laid, name) = text_box(&mut app, LobbyTextRole::EquippedSlotText(which));
                    let what = format!("{w}x{h} {army:?} slot {which} {name:?}");
                    assert_eq!(name, slot_entry(state(&app), which).map(entry_name).unwrap(), "{what}");
                    assert!(within(tile, rect) && laid.y <= rect.height() + 1.5, "{what}: {rect:?} {laid:?} in {tile:?}");
                    let art = with::<LoadoutArt>(&mut app).into_iter().find(|e| {
                        matches!(app.world().get::<LoadoutArt>(*e), Some(LoadoutArt::Slot(n)) if *n == which)
                    });
                    let bezel = rect_of(app.world(), app.world().get::<ChildOf>(art.unwrap()).unwrap().parent()).unwrap();
                    assert!(within(tile, bezel) && !overlap(bezel, rect), "{what}: picture {bezel:?}");
                }
            }
        }
    }
}

fn rail_is_up(app: &mut App) -> bool {
    let track = with::<RailTrack>(app)[0];
    rect_of(app.world(), track).is_some()
}

fn offset(app: &mut App) -> f32 {
    let list = with::<LoadoutPickerScroll>(app)[0];
    app.world().get::<ScrollPosition>(list).unwrap().y
}

fn list_rect(app: &mut App) -> Rect {
    let list = with::<LoadoutPickerScroll>(app)[0];
    rect_of(app.world(), list).unwrap()
}

fn cards(app: &mut App) -> Vec<Rect> {
    with::<LobbyButton>(app)
        .into_iter()
        .filter(|e| matches!(app.world().get::<LobbyButton>(*e), Some(LobbyButton::LoadoutCard(_))))
        .filter_map(|e| rect_of(app.world(), e))
        .collect()
}

/// Every commander of every army is in view at 1080p and above, and then there is no rail and
/// nothing to scroll. Where cards are left over the rail is there, and it never comes and goes.
#[test]
fn the_rail_is_there_only_when_cards_are_left_over() {
    for (w, h) in WINDOWS {
        for army in Faction::all() {
            for tab in 0..2 {
                if (tab == 1 || h != 1080.0) && army != Faction::Soviet {
                    continue;
                }
                let mut app = picker(w, h, army, tab);
                let what = format!("{w}x{h} {army:?} tab {tab}");
                let list = list_rect(&mut app);
                let all = cards(&mut app);
                let fit = all.iter().all(|card| within(list, *card));
                assert_eq!(rail_is_up(&mut app), !fit, "{what}");
                assert!(fit || tab == 1 || h < 1080.0, "{what}: every commander is in view");
                for _ in 0..8 {
                    app.update();
                    assert!(rail_is_up(&mut app) != fit && cards(&mut app) == all, "{what}: the list moved by itself");
                }
                wheel(&mut app, -40.0);
                (0..30).for_each(|_| app.update());
                assert_eq!(offset(&mut app) > 1.0, !fit, "{what}");
                assert_eq!(list_rect(&mut app), list, "{what}: the rail takes no room from the cards");
            }
        }
    }
}

fn wheel(app: &mut App, lines: f32) {
    app.world_mut().write_message(MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit: MouseScrollUnit::Line, x: 0.0, y: lines, window: Entity::PLACEHOLDER });
}

/// The list glides after the wheel, stops at its last card and at its first, and starts at the top
/// again on another tab.
#[test]
fn the_wheel_glides_to_the_last_card() {
    let mut app = picker(1280.0, 720.0, Faction::Soviet, 1);
    wheel(&mut app, -4.0);
    let mut seen = vec![0.0];
    for _ in 0..60 {
        app.update();
        seen.push(offset(&mut app));
    }
    let moving = seen.windows(2).filter(|pair| pair[1] > pair[0]).count();
    assert!(moving >= 4 && seen.windows(2).all(|pair| pair[1] >= pair[0]), "in steps: {seen:?}");
    assert_eq!(*seen.last().unwrap(), 4.0 * SCROLL_LINE);
    wheel(&mut app, -1000.0);
    (0..120).for_each(|_| app.update());
    let (list, last) = (list_rect(&mut app), cards(&mut app).iter().map(|card| card.max.y).fold(0.0, f32::max));
    assert!((last - list.max.y).abs() < 2.0, "the last card ends at {last} in {list:?}");
    let thumb = with::<RailThumb>(&mut app)[0];
    let track = with::<RailTrack>(&mut app)[0];
    let (thumb, track) = (rect_of(app.world(), thumb).unwrap(), rect_of(app.world(), track).unwrap());
    assert!(within(track, thumb) && (thumb.max.y - track.max.y).abs() < 1.5, "{thumb:?} in {track:?}");
    // Without a wheel: a press on the rail goes there, and a drag takes the list along.
    let end = offset(&mut app);
    let rail = place(&mut app, LobbyButton::LoadoutRail);
    assert!(rail.width() >= 24.0, "wide enough to hit: {rail:?}");
    point(&mut app, Vec2::new(rail.center().x, rail.min.y + 2.0));
    mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
    (0..60).for_each(|_| app.update());
    assert_eq!(offset(&mut app), 0.0, "to the top");
    point(&mut app, rail.center());
    (0..60).for_each(|_| app.update());
    assert!((offset(&mut app) - end / 2.0).abs() < 2.0, "{} of {end}", offset(&mut app));
    mouse(&mut app, MouseButton::Left, ButtonState::Released);
    let commanders = place(&mut app, LobbyButton::LoadoutTab(0)).center();
    click_at(&mut app, commanders, MouseButton::Left);
    settle(&mut app);
    assert_eq!(offset(&mut app), 0.0);
}

/// A slot tells who is in it and what can be done, clear of the dossier, which has the abilities
/// here instead of the big commander card. It is quiet while something is carried.
#[test]
fn the_dossier_explains_the_slot_under_the_pointer() {
    for (w, h) in WINDOWS {
        let mut app = picker(w, h, Faction::British, 0);
        app.add_systems(Update, sync_lobby_commander_card.after(handle_lobby_ui_and_network));
        app.world_mut().resource_mut::<LobbyState>().local_retail_bulletins[2] = None;
        let screen = screen(&app, w, h);
        for which in 0..6u8 {
            let slot = place(&mut app, LobbyButton::EquippedSlot(which));
            point(&mut app, slot.center());
            settle(&mut app);
            let what = format!("{w}x{h} slot {which}");
            let title = crate::lobby::loadout_dossier::tests::said(&mut app, CommanderPreviewText::Title).unwrap();
            assert_eq!(title, slot_entry(state(&app), which).map_or("Empty slot".into(), entry_name), "{what}");
            let card = with::<commander_card::LobbyCommanderCard>(&mut app)[0];
            assert_eq!(rect_of(app.world(), card), None, "{what}: the card and the dossier");
            let dossier = with::<loadout_dossier::LoadoutDossier>(&mut app)[0];
            let dossier = rect_of(app.world(), dossier).unwrap();
            assert!(within(screen, dossier) && !overlap(dossier, slot), "{what}: {dossier:?}");
        }
        let (from, to) = (place(&mut app, LobbyButton::EquippedSlot(0)).center(), place(&mut app, LobbyButton::EquippedSlot(1)).center());
        point(&mut app, from);
        mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
        point(&mut app, to);
        settle(&mut app);
        let card = with::<commander_card::LobbyCommanderCard>(&mut app)[0];
        assert!(rect_of(app.world(), card).is_none(), "{w}x{h}: the card over the drag");
    }
}

/// From a seat's tile in Skirmish and from Edit Loadout in Automatch the same window opens, all
/// five armies can be edited there, and the seat has its own army back afterwards.
#[test]
fn the_window_opens_from_the_lobby_and_from_automatch_for_every_army() {
    for automatch in [false, true] {
        let mut app = picker(1920.0, 1080.0, Faction::Soviet, 0);
        app.init_resource::<OnlineState>()
            .init_resource::<SessionRoom>()
            .init_resource::<crate::SessionPeerBridge>()
            .add_systems(Update, (handle_online_buttons, publish_session_loadout).chain().after(handle_lobby_ui_and_network));
        let close = |app: &mut App| {
            let at = place(app, LobbyButton::CloseLoadout).center();
            click_at(app, at, MouseButton::Left);
            settle(app);
            assert!(!state(app).loadout_open);
        };
        close(&mut app);
        if automatch {
            app.world_mut().resource_mut::<OnlineState>().automatch_open = true;
            let button = with::<M78Button>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&M78Button::AmLoadout));
            app.world_mut().entity_mut(button.unwrap()).insert(Interaction::Pressed);
            app.world_mut().run_schedule(Update);
            assert_eq!(slot_code(state(&app), 0), app.world().resource::<OnlineState>().faction(), "the army searched with");
        } else {
            let at = place(&mut app, LobbyButton::LoadoutChip { slot: 0, which: 4 }).center();
            click_at(&mut app, at, MouseButton::Left);
            assert_eq!((state(&app).loadout_tab, state(&app).loadout_focus), (1, 4), "the tile that was clicked");
        }
        settle(&mut app);
        assert!(state(&app).loadout_open);
        for (index, army) in Faction::all().into_iter().enumerate() {
            let tab = place(&mut app, LobbyButton::LoadoutArmy(index as u8)).center();
            click_at(&mut app, tab, MouseButton::Left);
            assert_eq!(local_faction(state(&app)), army);
            let bulletins = place(&mut app, LobbyButton::LoadoutTab(1)).center();
            click_at(&mut app, bulletins, MouseButton::Left);
            let first = place(&mut app, LobbyButton::EquippedSlot(3)).center();
            click_at(&mut app, first, MouseButton::Right);
            assert_eq!(state(&app).profiles.loadout(army).unwrap().bulletins[0], None, "{army:?}");
        }
        close(&mut app);
        app.world_mut().resource_mut::<OnlineState>().automatch_open = false;
        settle(&mut app);
        assert_eq!(local_faction(state(&app)), Faction::Soviet, "the seat's own army");
        assert!(Faction::all().into_iter().all(|army| state(&app).profiles.loadout(army).unwrap().bulletins[0].is_none()));
    }
}

/// The armies are told by their retail badges with their names under the pointer; without the
/// game's pictures the names stand there.
#[test]
fn every_army_of_the_bar_wears_its_badge() {
    for (w, h) in WINDOWS {
        let mut app = picker(w, h, Faction::Okw, 0);
        app.update();
        let icons = app.world().resource::<UiIconBank>();
        let pictured = Faction::all().into_iter().all(|army| icons.get(faction_crest_symbol(army.code(), false)).is_some());
        for (index, army) in Faction::all().into_iter().enumerate() {
            let button = with::<LobbyButton>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&LobbyButton::LoadoutArmy(index as u8))).unwrap();
            let name = poz2_net::ladder::faction_label(army.code());
            assert_eq!(app.world().get::<Hint>(button), Some(&Hint::line(name)));
            let place = rect_of(app.world(), button).unwrap();
            for part in app.world().get::<Children>(button).unwrap().to_vec() {
                let picture = matches!(app.world().get::<ArmyBadge>(part), Some(ArmyBadge::Picture(_)));
                let at = rect_of(app.world(), part);
                assert_eq!(at.is_some(), picture == pictured, "{w}x{h} {name}");
                assert!(at.is_none_or(|at| within(place, at)), "{w}x{h} {name}: {at:?} leaves {place:?}");
                if picture && pictured {
                    let alpha = app.world().get::<ImageNode>(part).unwrap().color.alpha();
                    assert_eq!(alpha == 1.0, army == Faction::Okw, "{name}: only the army looked at is bright");
                }
            }
        }
    }
}
