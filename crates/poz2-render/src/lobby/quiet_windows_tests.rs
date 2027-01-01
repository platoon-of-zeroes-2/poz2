//! The windows that open over the lobby to set something up: the rules of the match, the general
//! of a computer's army and the hotkeys. Each fits every window in every theme, keeps its size
//! whatever is in it, and has one button in brass at most.

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;

use crate::input::PlayerControlState;
use crate::keybinds::{
    HotkeyPreset, KEYBIND_ROW_HEIGHT, KeyAction, KeyChord, KeybindConfig, KeybindKeyCap, KeybindListScroll, KeybindModalRoot,
    KeybindRowButton, KeybindRowLabel, handle_keybind_modal, spawn_keybind_modal, stage_hotkeys_demo,
};
use crate::lobby::online::search_tests::wear;
use crate::lobby::{
    GameOptions, LobbyButton, LobbyOverlayLayer, LobbyState, LobbyTextRole, MatchRuleField, M41LobbyButton, general_picker,
    handle_lobby_ui_and_network, handle_m41_lobby_panels, match_rules_sheet, stage_lobby_demo, sync_general_pictures, sync_rule_values,
};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::ChromePaint;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, shown, spawn_screen, ui_app, with};
use crate::ui_theme::{Skin, ThemedButton, UiThemeId, UiThemePlugin};

const SIZES: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)];

fn settle(app: &mut App) {
    for _ in 0..6 {
        app.update();
    }
}

/// `root` and everything in it.
fn parts(app: &App, root: Entity) -> Vec<Entity> {
    let (mut all, mut next) = (Vec::new(), vec![root]);
    while let Some(e) = next.pop() {
        all.push(e);
        next.extend(app.world().get::<Children>(e).into_iter().flatten());
    }
    all
}

/// What the boxes around `e` leave to be seen of it, and whether one of them scrolls.
fn seen(app: &App, e: Entity) -> Option<(Rect, bool)> {
    let mut rect = rect_of(app.world(), e)?;
    let (mut at, mut scrolls) = (e, false);
    while let Some(parent) = app.world().get::<ChildOf>(at).map(ChildOf::parent) {
        at = parent;
        if app.world().get::<Node>(at).is_some_and(|node| node.overflow != Overflow::visible()) {
            rect = rect.intersect(rect_of(app.world(), at)?);
            scrolls |= app.world().get::<ScrollPosition>(at).is_some();
        }
    }
    (!rect.is_empty()).then_some((rect, scrolls))
}

/// The window under `root` lies in the middle of the screen with nothing cut, nothing over
/// anything and one button in brass at most. Its size.
fn window_fits(app: &mut App, root: Entity, what: &str) -> Vec2 {
    let size = app.world_mut().query::<&Window>().single(app.world()).unwrap().size();
    let screen = Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0);
    let all = parts(app, root);
    let window = *all.iter().find(|e| app.world().get(**e) == Some(&Skin::Window)).expect("the window");
    let window = rect_of(app.world(), window).unwrap_or_else(|| panic!("{what}: it is not open"));
    assert!(screen.contains(window.min) && screen.contains(window.max), "{what}: {window:?} in {screen:?}");
    assert!((window.center() - screen.center()).length() < 2.0, "{what}: in the middle");
    let mut brass = 0;
    let (mut buttons, mut texts) = (Vec::<Rect>::new(), Vec::<(Rect, String)>::new());
    for e in all {
        let Some((rect, scrolls)) = seen(app, e).filter(|_| shown(app.world(), e)) else { continue };
        let kind = app.world().get::<ThemedButton>(e);
        if app.world().get::<Button>(e).is_some() && kind != Some(&ThemedButton::Bare) {
            brass += usize::from(kind == Some(&ThemedButton::Cta));
            assert!(window.contains(rect.min) && window.contains(rect.max), "{what}: {rect:?} out of {window:?}");
            // Lines that touch may share the pixel they were rounded to.
            assert!(buttons.iter().all(|other| !overlap(rect.inflate(-0.7), *other)), "{what}: {rect:?} over another button");
            buttons.push(rect);
        }
        let Some(words) = app.world().get::<Text>(e).map(|text| text.0.clone()).filter(|text| !text.trim().is_empty()) else { continue };
        assert!(window.contains(rect.min) && window.contains(rect.max), "{what}: '{words}' out of the window");
        let whole = rect_of(app.world(), e).unwrap();
        assert!(scrolls || whole.height() - rect.height() < 1.5, "{what}: '{words}' is cut below");
        if let Some((_, other)) = texts.iter().find(|(other, _)| overlap(rect, *other)) {
            panic!("{what}: '{words}' over '{other}'");
        }
        texts.push((rect, words));
    }
    assert!(!buttons.is_empty() && brass <= 1, "{what}: {brass} buttons in brass");
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
    assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
    window.size()
}

/// The window fits in every theme, at one size.
pub(super) fn fits_in_every_theme(app: &mut App, root: Entity, what: &str) -> Vec2 {
    let sizes = UiThemeId::ALL.map(|id| {
        wear(app, id);
        window_fits(app, root, &format!("{what}, {id:?}"))
    });
    assert!(sizes.iter().all(|size| (*size - sizes[0]).length() < 1.0), "{what}: {sizes:?}");
    sizes[0]
}

fn themed_lobby(w: f32, h: f32) -> App {
    let mut app = lobby_app(w, h);
    app.insert_resource(GameOptions::default()).add_plugins(UiThemePlugin).add_systems(
        Update,
        (handle_m41_lobby_panels, sync_rule_values, sync_general_pictures).chain().after(handle_lobby_ui_and_network),
    );
    let mut state = app.world_mut().resource_mut::<LobbyState>();
    state.open = true;
    stage_lobby_demo(&mut state);
    settle(&mut app);
    app
}

fn state(app: &mut App) -> Mut<'_, LobbyState> {
    app.world_mut().resource_mut::<LobbyState>()
}

fn layer(app: &mut App, which: LobbyOverlayLayer) -> Entity {
    let all = with::<LobbyOverlayLayer>(app);
    all.into_iter().find(|e| app.world().get(*e) == Some(&which)).expect("the layer")
}

/// The button that is `kind`, and the first text right inside it.
fn button_and_text<T: Component + PartialEq>(app: &mut App, kind: T) -> (Entity, Entity) {
    let button = with::<T>(app).into_iter().find(|e| app.world().get(*e) == Some(&kind)).expect("the button");
    let inside = app.world().get::<Children>(button).unwrap();
    (button, inside.iter().find(|e| app.world().get::<Text>(*e).is_some()).expect("its text"))
}

fn ink(app: &App, text: Entity) -> Color {
    app.world().get::<TextColor>(text).unwrap().0
}

#[test]
fn the_match_rules_fit_every_window_at_one_size() {
    for (w, h) in SIZES {
        let mut app = themed_lobby(w, h);
        let root = layer(&mut app, LobbyOverlayLayer::RulesSheet);
        state(&mut app).rules_open = true;
        settle(&mut app);
        let plain = fits_in_every_theme(&mut app, root, &format!("{w}x{h}, standard rules"));
        match_rules_sheet::stage_rules_demo(&mut state(&mut app));
        settle(&mut app);
        let changed = fits_in_every_theme(&mut app, root, &format!("{w}x{h}, other rules"));
        assert!((plain - changed).length() < 1.0, "{w}x{h}: {plain} and {changed}");
    }
}

/// The captains' draft before its first roll, after one, and while the captains pick: one size,
/// and one thing to press in brass.
#[test]
fn the_draft_fits_every_window_at_one_size() {
    for (w, h) in SIZES {
        let mut app = themed_lobby(w, h);
        app.add_systems(Update, crate::lobby::fit_lobby_button_labels.after(handle_m41_lobby_panels));
        let root = with::<crate::lobby::M41DraftModal>(&mut app)[0];
        let press = |app: &mut App, buttons: &[M41LobbyButton]| {
            for button in buttons {
                state(app).apply_m41_button(*button);
            }
            settle(app);
        };
        press(&mut app, &[M41LobbyButton::OpenDraft]);
        let mut sizes = vec![fits_in_every_theme(&mut app, root, &format!("{w}x{h}, no draft"))];
        press(&mut app, &[M41LobbyButton::DraftSize, M41LobbyButton::DraftSize, M41LobbyButton::DraftRoll, M41LobbyButton::DraftMap(1)]);
        assert!(state(&mut app).ranked.draft.is_some(), "{}", state(&mut app).ranked.status);
        sizes.push(fits_in_every_theme(&mut app, root, &format!("{w}x{h}, rolled")));
        press(&mut app, &[M41LobbyButton::DraftMode, M41LobbyButton::DraftRoll]);
        sizes.push(fits_in_every_theme(&mut app, root, &format!("{w}x{h}, captains")));
        assert!(sizes.iter().all(|size| (*size - sizes[0]).length() < 1.0), "{w}x{h}: {sizes:?}");
    }
}

/// Browse Matches, full and empty: in a window of the theme, and only HOST MATCH in brass.
#[test]
fn browse_matches_fits_every_window_at_one_size() {
    use crate::lobby::online::{M78Layer, OnlineState, stage_browser_demo, sync_online_ui};
    for (w, h) in SIZES {
        let mut app = themed_lobby(w, h);
        app.insert_resource(OnlineState::default())
            .add_systems(Update, (sync_online_ui, crate::lobby::fit_lobby_button_labels).chain().after(handle_m41_lobby_panels));
        let layers = with::<M78Layer>(&mut app);
        let root = *layers.iter().find(|e| app.world().get(**e) == Some(&M78Layer::Browser)).expect("the window");
        app.world_mut().resource_mut::<OnlineState>().browser_open = true;
        settle(&mut app);
        let empty = fits_in_every_theme(&mut app, root, &format!("{w}x{h}, no matches"));
        stage_browser_demo(&mut app.world_mut().resource_mut::<OnlineState>());
        settle(&mut app);
        let full = fits_in_every_theme(&mut app, root, &format!("{w}x{h}, matches"));
        assert!((empty - full).length() < 1.0, "{w}x{h}: {empty} and {full}");
    }
}

/// The loading screen has retail's plates and paper in steel. In the other themes the letters
/// stand on the dark that falls in from the edges, and everything can be read there.
#[test]
fn the_loading_screen_wears_the_theme() {
    use crate::lobby::{MapLoadingOverlay, sync_loading_screen};
    for (w, h) in SIZES {
        let mut app = themed_lobby(w, h);
        app.add_systems(Update, sync_loading_screen);
        let mut lobby = state(&mut app);
        (lobby.loading_visible, lobby.loading_progress) = (true, Some(("Port of Hamburg".into(), 0.43)));
        let root = with::<MapLoadingOverlay>(&mut app)[0];
        app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Flex;
        for id in UiThemeId::ALL {
            wear(&mut app, id);
            let what = format!("{w}x{h}, {id:?}");
            let all = parts(&app, root);
            let mut words = Vec::new();
            for e in &all {
                let Some(text) = app.world().get::<Text>(*e).filter(|text| !text.0.trim().is_empty()) else { continue };
                if rect_of(app.world(), *e).is_none() || !shown(app.world(), *e) {
                    continue;
                }
                words.push(text.0.clone());
                let light = ink(&app, *e).to_linear();
                let light = 0.2126 * light.red + 0.7152 * light.green + 0.0722 * light.blue;
                let on_paper = id == UiThemeId::ClassicGunmetal && light < 0.05;
                assert!(light > 0.15 || on_paper, "{what}: '{}' in {:?}", text.0, ink(&app, *e));
                assert!(!(text.0.ends_with('%') && on_paper), "{what}: the percentage stands on the dark");
            }
            assert!(words.iter().any(|w| w == "Port of Hamburg") && words.iter().any(|w| w.ends_with('%')), "{what}: {words:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
        }
    }
}

/// What is not standard is in the theme's accent, everything else in its ink.
#[test]
fn a_rule_that_is_not_standard_stands_out() {
    let mut app = themed_lobby(1920.0, 1080.0);
    state(&mut app).rules_open = true;
    let trenches = M41LobbyButton::Rule(MatchRuleField::WalkInTrenches);
    let transfers = M41LobbyButton::Rule(MatchRuleField::UnitTransfers);
    for id in UiThemeId::ALL {
        match_rules_sheet::reset(&mut state(&mut app));
        wear(&mut app, id);
        let (_, value) = button_and_text(&mut app, trenches);
        let (_, other) = button_and_text(&mut app, transfers);
        assert_eq!(ink(&app, value), ink(&app, other), "{id:?}: both are standard");
        match_rules_sheet::stage_rules_demo(&mut state(&mut app));
        settle(&mut app);
        assert_ne!(ink(&app, value), ink(&app, other), "{id:?}: one is not");
    }
}

#[test]
fn the_generals_fit_every_window_at_one_size() {
    for (w, h) in SIZES {
        let mut app = themed_lobby(w, h);
        let root = layer(&mut app, LobbyOverlayLayer::ArchetypeMenu);
        general_picker::stage_picker_demo(&mut state(&mut app));
        let slot = state(&mut app).archetype_menu_slot.expect("a computer");
        let mut sizes = Vec::new();
        for army in ["soviet", "german", "aef", "west_german", "british"] {
            state(&mut app).lobby.slots[usize::from(slot)].faction_code = army.into();
            settle(&mut app);
            sizes.push(fits_in_every_theme(&mut app, root, &format!("{w}x{h}, {army}")));
        }
        assert!(sizes.iter().all(|size| (*size - sizes[0]).length() < 1.0), "{w}x{h}: {sizes:?}");
    }
}

/// Each general has a name, a way of playing and a line about them; only the chosen one is lit.
#[test]
fn the_chosen_general_is_lit_and_each_says_who_they_are() {
    let mut app = themed_lobby(1920.0, 1080.0);
    general_picker::stage_picker_demo(&mut state(&mut app));
    for id in UiThemeId::ALL {
        wear(&mut app, id);
        // Steel is lit by its plate, everything else by a bar and a beam.
        let look = |app: &mut App, row| {
            let button = option(app, row);
            let plate = app.world().get::<ChromePaint>(button).map(|paint| format!("{paint:?}"));
            (app.world().get::<BorderColor>(button).unwrap().left, plate)
        };
        let chosen = look(&mut app, 3);
        for row in [0, 1, 2, 4] {
            assert_ne!(look(&mut app, row), chosen, "{id:?}: row {row}");
        }
    }
    for row in 2..7 {
        for role in [LobbyTextRole::ArchetypeOption(row), LobbyTextRole::ArchetypeStyle(row), LobbyTextRole::ArchetypeLine(row)] {
            let text = with::<LobbyTextRole>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&role)).unwrap();
            assert!(!app.world().get::<Text>(text).unwrap().0.is_empty(), "{role:?}");
        }
    }
}

fn option(app: &mut App, row: u8) -> Entity {
    let kind = LobbyButton::ArchetypeOption(row);
    with::<LobbyButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&kind)).expect("the row")
}

fn hotkeys(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(GameOptions::default())
        .add_plugins(UiThemePlugin)
        .init_resource::<PlayerControlState>()
        .insert_resource(KeybindConfig::default())
        .add_systems(Update, handle_keybind_modal);
    spawn_screen(&mut app, |commands, _| spawn_keybind_modal(commands, &KeybindConfig::default()));
    app.world_mut().resource_mut::<KeybindConfig>().modal_open = true;
    settle(&mut app);
    app
}

fn keys(app: &mut App) -> Mut<'_, KeybindConfig> {
    app.world_mut().resource_mut::<KeybindConfig>()
}

fn cap(app: &mut App, action: KeyAction) -> (Entity, Entity) {
    let caps = with::<KeybindKeyCap>(app);
    let cap = caps.into_iter().find(|e| app.world().get::<KeybindKeyCap>(*e).unwrap().0 == action).unwrap();
    (cap, app.world().get::<Children>(cap).unwrap()[0])
}

#[test]
fn the_hotkeys_fit_every_window_at_one_size() {
    for (w, h) in SIZES {
        let mut app = hotkeys(w, h);
        let root = with::<KeybindModalRoot>(&mut app)[0];
        let mut sizes = Vec::new();
        for preset in HotkeyPreset::ALL {
            keys(&mut app).set_preset(preset);
            settle(&mut app);
            sizes.push(fits_in_every_theme(&mut app, root, &format!("{w}x{h}, {preset:?}")));
        }
        stage_hotkeys_demo(&mut keys(&mut app));
        settle(&mut app);
        sizes.push(fits_in_every_theme(&mut app, root, &format!("{w}x{h}, changed")));
        assert!(sizes.iter().all(|size| (*size - sizes[0]).length() < 1.0), "{w}x{h}: {sizes:?}");
    }
}

/// A server can draw a map with a long file name that the player lacks: its title is not cut off.
#[test]
fn the_longest_map_file_fits_over_the_map() {
    for (w, h) in SIZES {
        let mut app = lobby_app(w, h);
        app.init_resource::<GameOptions>().add_plugins(UiThemePlugin);
        for id in UiThemeId::ALL {
            wear(&mut app, id);
            for map in ["2p_kholodnaya_ferma_spring_frontline", "4p_moscow_outskirts_fall_frontline", "8p_coh2_city_17_spring_frontline"] {
                app.world_mut().resource_mut::<LobbyState>().selected_map_path = map.into();
                settle(&mut app);
                let titles: Vec<Entity> = with::<LobbyTextRole>(&mut app)
                    .into_iter()
                    .filter(|e| app.world().get(*e) == Some(&LobbyTextRole::MapTitle) && rect_of(app.world(), *e).is_some())
                    .collect();
                assert_eq!(titles.len(), 1, "{w}x{h} {id:?}");
                let words = &app.world().get::<Text>(titles[0]).unwrap().0;
                assert!(words.starts_with(&map[..20]) && words.ends_with("..."), "{words}");
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h} {id:?}");
            }
        }
    }
}

/// No name is so long that it pushes the cap beside it out of its column.
#[test]
fn the_caps_stand_in_line() {
    for (w, h) in SIZES {
        let mut app = hotkeys(w, h);
        for row in with::<KeybindRowButton>(&mut app) {
            let action = app.world().get::<KeybindRowButton>(row).unwrap().0;
            let caps = with::<KeybindKeyCap>(&mut app);
            let cap = caps.into_iter().find(|e| app.world().get::<KeybindKeyCap>(*e).unwrap().0 == action).unwrap();
            let (row, cap) = (rect_of(app.world(), row).unwrap(), rect_of(app.world(), cap).unwrap());
            assert!((row.max.x - cap.max.x).abs() < 2.0, "{w}x{h} {action}: {cap:?} in {row:?}");
        }
    }
}

/// At 1080p every line is on the screen; in a small window the wheel brings the last ones up.
#[test]
fn every_hotkey_can_be_reached() {
    for (w, h) in SIZES {
        let mut app = hotkeys(w, h);
        let lines_seen = |app: &mut App| -> usize {
            let rows = with::<KeybindRowButton>(app);
            rows.into_iter().filter(|e| seen(app, *e).is_some_and(|(rect, _)| rect.height() > KEYBIND_ROW_HEIGHT - 1.0)).count()
        };
        let all = KeyAction::ALL.len();
        let first = lines_seen(&mut app);
        assert_eq!(first == all, h > 1000.0, "{w}x{h}: {first} of {all}");
        let list = with::<KeybindListScroll>(&mut app)[0];
        let rows = with::<KeybindRowButton>(&mut app);
        let lowest = |app: &App| {
            let foot = |e: &Entity| rect_of(app.world(), *e).unwrap().max.y;
            rows.iter().copied().max_by(|a, b| foot(a).total_cmp(&foot(b))).unwrap()
        };
        let last = lowest(&app);
        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: -100.0,
            window: Entity::PLACEHOLDER,
            phase: bevy::input::touch::TouchPhase::Moved,
        });
        settle(&mut app);
        assert_eq!(app.world().get::<ScrollPosition>(list).unwrap().y > 0.0, first < all, "{w}x{h}");
        let (rect, _) = seen(&app, last).expect("the last line");
        assert!(rect.height() > KEYBIND_ROW_HEIGHT - 1.0, "{w}x{h}: {rect:?}");
    }
}

/// A key of the player's own is in the accent, an action left without one in red, the one that
/// waits says so in a lit cap, and one whose key was just taken has a lit edge.
#[test]
fn the_keys_say_what_became_of_them() {
    let mut app = hotkeys(1920.0, 1080.0);
    stage_hotkeys_demo(&mut keys(&mut app));
    let displaced = keys(&mut app).displaced.clone();
    assert_eq!(displaced, [KeyAction::SelectTier2]);
    for id in UiThemeId::ALL {
        wear(&mut app, id);
        let look = |app: &mut App, action| {
            let (cap, text) = cap(app, action);
            let world = app.world();
            let (fill, edge) = (world.get::<BackgroundColor>(cap).unwrap().0, world.get::<BorderColor>(cap).unwrap().top);
            // Steel hides both and draws a plate for them.
            match world.get::<crate::ui_chrome::ChromePaint>(cap).filter(|_| edge == crate::ui_chrome::HIDDEN) {
                Some(paint) => (ink(app, text), paint.fill, paint.edge),
                None => (ink(app, text), fill, edge),
            }
        };
        let standard = look(&mut app, KeyAction::AttackMove);
        let own = look(&mut app, KeyAction::PauseGame);
        let without = look(&mut app, KeyAction::TeamChat);
        let taken = look(&mut app, KeyAction::SelectTier2);
        let waiting = look(&mut app, KeyAction::NextIdleVehicle);
        assert_ne!(own.0, standard.0, "{id:?}: another key");
        assert_eq!((own.1, own.2), (standard.1, standard.2), "{id:?}: the cap stays quiet");
        assert!(without.0 != own.0 && without.0 != standard.0, "{id:?}: none at all");
        assert_ne!(taken.2, standard.2, "{id:?}: its key was taken");
        assert_ne!(waiting.1, standard.1, "{id:?}: it waits");
        let (_, text) = cap(&mut app, KeyAction::NextIdleVehicle);
        assert_eq!(app.world().get::<Text>(text).unwrap().0, "Press a key...");
    }
}

/// A click anywhere on the line arms it, the next key is taken, and what it displaced says so.
#[test]
fn a_click_on_the_line_takes_the_next_key() {
    let mut app = hotkeys(1920.0, 1080.0);
    let rows = with::<KeybindRowButton>(&mut app);
    let row = rows.into_iter().find(|e| app.world().get::<KeybindRowButton>(*e).unwrap().0 == KeyAction::Stop).unwrap();
    app.world_mut().entity_mut(row).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(row).insert(Interaction::None);
    assert_eq!(keys(&mut app).listening_for, Some(KeyAction::Stop));
    let code = KeyCode::KeyM;
    let owner = {
        let cfg = keys(&mut app);
        let taken = KeyChord { key: "KeyM".into(), ctrl: false, shift: false, alt: false };
        KeyAction::ALL.into_iter().find(|action| *action != KeyAction::Stop && cfg.bindings.get(action) == Some(&taken))
    };
    crate::observer_hud::tests::press(&mut app, &[code]);
    settle(&mut app);
    assert_eq!(keys(&mut app).listening_for, None);
    let labels = with::<KeybindRowLabel>(&mut app);
    let label = labels.into_iter().find(|e| app.world().get::<KeybindRowLabel>(*e).unwrap().0 == KeyAction::Stop).unwrap();
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "M");
    assert_eq!(keys(&mut app).displaced, owner.into_iter().collect::<Vec<_>>());
    // Another preset wipes the marks.
    keys(&mut app).apply_preset(HotkeyPreset::Classic);
    assert!(keys(&mut app).displaced.is_empty());
}
