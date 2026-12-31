//! The windows of the lobby's lists stand still: whatever is in them, their frame, the list and
//! what is at their foot stay where they are, in every theme.

use bevy::prelude::*;
use poz2_map::MapCatalogEntry;
use poz2_sim::Faction;

use super::super::army_picker::{ArmyChoice, ArmyWindow, spawn_picker_of};
use super::super::replays_window::{ReplaysWindow, stage_replays_demo};
use super::super::{
    LobbyButton, LobbyMapModalPanel, LobbyOverlayLayer, LobbyState, LobbyTextRole, TextEditTarget, faction_label, filtered_maps, set_display,
};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, spawn_screen, ui_app, with};
use crate::ui_theme::{UiTheme, UiThemeId, UiThemePlugin};

const SIZES: [(f32, f32); 2] = [(1280.0, 720.0), (1920.0, 1080.0)];

fn settle(app: &mut App) {
    for _ in 0..5 {
        app.update();
    }
}

fn themed_lobby(w: f32, h: f32, id: UiThemeId) -> App {
    let mut app = lobby_app(w, h);
    app.add_plugins(UiThemePlugin).insert_resource(UiTheme { id });
    settle(&mut app);
    app
}

fn change(app: &mut App, what: impl FnOnce(&mut LobbyState)) {
    what(&mut app.world_mut().resource_mut::<LobbyState>());
    settle(app);
}

fn frame<T: Component>(app: &mut App) -> Rect {
    let found = with::<T>(app);
    assert_eq!(found.len(), 1);
    rect_of(app.world(), found[0]).expect("the window is up")
}

fn button_at(app: &mut App, kind: LobbyButton) -> Option<Rect> {
    let found = with::<LobbyButton>(app).into_iter().find(|e| app.world().get::<LobbyButton>(*e) == Some(&kind)).unwrap();
    rect_of(app.world(), found)
}

fn text_of(app: &mut App, role: LobbyTextRole) -> String {
    let found = with::<LobbyTextRole>(app).into_iter().find(|e| app.world().get::<LobbyTextRole>(*e) == Some(&role)).unwrap();
    app.world().get::<Text>(found).unwrap().0.clone()
}

/// Within the screen, nothing cut, nothing in a box of the old kind.
fn stands_well(app: &mut App, frame: Rect, what: &str) {
    let size = app.world_mut().query::<&Window>().single(app.world()).unwrap().size();
    let screen = Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0);
    assert!(screen.contains(frame.min) && screen.contains(frame.max), "{what}: {frame:?} in {screen:?}");
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
    assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
}

fn map(i: usize, players: u32, name: String) -> MapCatalogEntry {
    let path = format!("data/scenarios/mp/community/{players}p_{i}/{players}p_{i}.sgb");
    MapCatalogEntry {
        scenario_path: path,
        display_name: name,
        max_players: players,
        is_winter: i.is_multiple_of(2),
        lobby_visible: true,
        vp_count: 3,
        fuel_count: 2,
        mun_count: 2,
        minimap_path: None,
    }
}

#[test]
fn the_map_picker_stands_still_whatever_it_lists() {
    for (w, h) in SIZES {
        for id in UiThemeId::ALL {
            let what = format!("{w}x{h} {id:?}");
            let mut app = themed_lobby(w, h, id);
            change(&mut app, |lobby| {
                (lobby.map_modal_open, lobby.show_community_maps) = (true, true);
                lobby.catalog = Vec::new();
            });
            let window = frame::<LobbyMapModalPanel>(&mut app);
            let done = button_at(&mut app, LobbyButton::MapCancel);
            let filter = button_at(&mut app, LobbyButton::ToggleAutomatchMaps);
            assert!(done.is_some());
            for count in [0, 1, 40, 400] {
                let long = |i: usize| format!("{} {i}", "A map whose name goes on and on for longer than any".repeat(1 + i % 2));
                change(&mut app, |lobby| {
                    lobby.catalog = (0..count).map(|i| map(i, [2, 4, 6, 8][i % 4], long(i))).collect();
                    lobby.draft_map_path = lobby.catalog.first().map(|map| map.scenario_path.clone()).unwrap_or_default();
                });
                let what = format!("{what}, {count} maps");
                assert_eq!(filtered_maps(app.world().resource::<LobbyState>()).len(), count, "{what}");
                assert_eq!(frame::<LobbyMapModalPanel>(&mut app), window, "{what}");
                assert_eq!(button_at(&mut app, LobbyButton::MapCancel), done, "{what}");
                assert_eq!(button_at(&mut app, LobbyButton::ToggleAutomatchMaps), filter, "{what}");
                stands_well(&mut app, window, &what);
            }
        }
    }
}

#[test]
fn the_replays_stand_still_whatever_is_listed_chosen_or_typed() {
    for (w, h) in SIZES {
        for id in UiThemeId::ALL {
            let what = format!("{w}x{h} {id:?}");
            let mut app = themed_lobby(w, h, id);
            app.add_systems(
                Update,
                crate::replay_takeover::show_replay_details
                    .after(super::super::handle_lobby_ui_and_network)
                    .before(super::super::fit_lobby_button_labels),
            );
            change(&mut app, |lobby| {
                lobby.catalog = (0..90).map(|i| map(i, [2, 8][i % 2], format!("Somewhere in the Ardennes {i}"))).collect();
                lobby.show_community_maps = true;
                lobby.replays_modal_open = true;
            });
            assert!(text_of(&mut app, LobbyTextRole::ReplaysSummary).starts_with("No replays yet"));
            let window = frame::<ReplaysWindow>(&mut app);
            let close = button_at(&mut app, LobbyButton::CloseReplays);
            stands_well(&mut app, window, &format!("{what}, none"));

            change(&mut app, stage_replays_demo);
            let row = button_at(&mut app, LobbyButton::ReplayRow(0));
            assert!(row.is_some() && close.is_some());
            let all = app.world().resource::<LobbyState>().replay_entries.clone();
            assert_eq!(all.len(), 12);
            let same = |app: &mut App, state: &str| {
                assert_eq!(frame::<ReplaysWindow>(app), window, "{what}, {state}");
                assert_eq!(button_at(app, LobbyButton::CloseReplays), close, "{what}, {state}");
                assert_eq!(button_at(app, LobbyButton::ReplayRow(0)), row, "{what}, {state}");
                stands_well(app, window, &format!("{what}, {state}"));
            };
            same(&mut app, "twelve");
            change(&mut app, |lobby| lobby.replay_selected = None);
            same(&mut app, "none chosen");
            change(&mut app, |lobby| {
                lobby.replay_selected = Some(1);
                lobby.text_edit = Some(TextEditTarget::ReplayName);
                lobby.text_buffer = "A new name for it".into();
            });
            same(&mut app, "while a name is typed");
            change(&mut app, |lobby| {
                lobby.text_edit = None;
                lobby.replay_entries.truncate(1);
                lobby.replay_selected = Some(0);
            });
            same(&mut app, "one");
            change(&mut app, |lobby| lobby.replay_entries = (0..90).map(|i| all[i % 12].clone()).collect());
            same(&mut app, "ninety");
        }
    }
}

fn armies(allied: usize, axis: usize, name: impl Fn(usize) -> String) -> Vec<ArmyChoice> {
    let choice = |i: usize| ArmyChoice { index: i as u8, name: name(i), allied: i < allied, crest: None };
    (0..allied + axis).map(choice).collect()
}

#[test]
fn the_army_picker_is_as_large_for_two_armies_as_for_ten() {
    let known = |i: usize| faction_label(Faction::all()[i % Faction::all().len()].code()).to_string();
    let long = |i: usize| format!("The {i}th Expeditionary Corps of Somewhere Else");
    for (w, h) in SIZES {
        for id in UiThemeId::ALL {
            let mut first = None;
            let lists = [armies(1, 1, known), armies(2, 1, known), armies(3, 2, known), armies(5, 5, known), armies(2, 1, long), armies(5, 5, long)];
            for (i, list) in lists.iter().enumerate() {
                let what = format!("{w}x{h} {id:?}, list {i}");
                let mut app = ui_app(w, h);
                app.add_plugins(UiThemePlugin).insert_resource(UiTheme { id });
                spawn_screen(&mut app, |commands, _| {
                    commands.spawn(super::whole()).with_children(|root| spawn_picker_of(root, list));
                });
                let layer = with::<LobbyOverlayLayer>(&mut app)[0];
                set_display(&mut app.world_mut().get_mut::<Node>(layer).unwrap(), true);
                settle(&mut app);
                let window = frame::<ArmyWindow>(&mut app);
                assert_eq!(*first.get_or_insert(window), window, "{what}");
                stands_well(&mut app, window, &what);
                let cards: Vec<Rect> = (0..list.len()).map(|i| button_at(&mut app, LobbyButton::FactionPick(i as u8)).expect("a card")).collect();
                for (i, card) in cards.iter().enumerate() {
                    assert!(window.contains(card.min) && window.contains(card.max), "{what}: {card:?} in {window:?}");
                    assert!(cards[i + 1..].iter().all(|other| !overlap(*card, *other)), "{what}: {card:?}");
                    assert_eq!((card.min.y, card.max.y), (cards[0].min.y, cards[0].max.y), "{what}: all in one row");
                }
            }
        }
    }
}
