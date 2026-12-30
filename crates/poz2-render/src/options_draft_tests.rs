use bevy::audio::GlobalVolume;
use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};
use std::path::PathBuf;

use super::*;
use crate::audio::GameSfx;
use crate::gui::{
    AfkField, OptionsModalBtn, OptionsModalRoot, PauseMenuBtn, PauseMenuState, handle_options_modal,
    handle_pause_menu, spawn_options_modal, spawn_pause_menu,
};
use crate::hud_scale::{HudScale, MinimapSize, sync_responsive_ui_scale};
use crate::keybinds::{
    HotkeyPreset, KeyAction, KeybindFooterAction, KeybindFooterBtn, KeybindModalRoot, KeybindOpenButton,
    KeybindPresetBtn, KeybindRowButton, handle_keybind_modal, spawn_keybind_modal,
};
use crate::lobby::{OptionsRow, OptionsTab, TEST_OPTIONS_PATH, UserProfileStore, handle_lobby_ui_and_network};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, spawn_screen, with};
use crate::ui_button::{Button, Interaction};
use crate::unsaved_prompt::{UnsavedChoice, UnsavedIn, UnsavedPromptCard, UnsavedPromptRoot};

const SIZES: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)];

/// The menu with its settings windows and with files of its own, which go away with it.
pub(crate) struct Player {
    pub app: App,
    dir: PathBuf,
}

impl Drop for Player {
    fn drop(&mut self) {
        TEST_OPTIONS_PATH.set(None);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the five files hold.
#[derive(Debug, Clone, PartialEq)]
struct Files {
    options: GameOptions,
    palette: ColorPalette,
    chat: ChatModeration,
    faces_battlefield: bool,
    hotkeys: Option<String>,
}

impl Player {
    pub fn new(tag: &str, w: f32, h: f32) -> Self {
        let dir = std::env::temp_dir().join(format!("poz2-settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TEST_OPTIONS_PATH.set(Some(dir.join("options.json")));
        GameOptions::default().save();

        let mut app = lobby_app(w, h);
        // The files of a test are its thread's.
        for label in [Update.intern(), Last.intern()] {
            app.edit_schedule(label, |schedule| {
                schedule.set_executor(SingleThreadedExecutor::new());
            });
        }
        app.insert_resource(GameOptions::load_or_default())
            .insert_resource(AccessibilitySettings::load(Some(dir.join("accessibility.json"))))
            .init_resource::<ChatModeration>()
            .init_resource::<OptionsModalState>()
            .init_resource::<PauseMenuState>()
            .init_resource::<GlobalVolume>()
            .insert_resource(MenuThemes::new(7))
            .insert_resource(KeybindConfig::load_from(&dir.join("keybinds.json")))
            .insert_resource(crate::qol_tests::sim_resource(crate::qol_tests::world()))
            .add_message::<GameSfx>()
            .add_plugins(crate::lobby::escape_stack::EscapeStackPlugin)
            .add_systems(
                Update,
                (
                    handle_pause_menu,
                    handle_options_modal,
                    crate::gui::sync_wallpaper_row,
                    crate::apply_game_options,
                    sync_responsive_ui_scale,
                    handle_keybind_modal,
                )
                    .chain()
                    .after(handle_lobby_ui_and_network),
            )
            .add_systems(
                Last,
                (save_edits_on_exit, crate::chat_ping::persist_chat_settings).chain(),
            );
        app.world_mut().resource_mut::<LobbyState>().use_profile_file(Some(dir.join("profiles.json")));
        spawn_screen(&mut app, |commands, _| {
            spawn_pause_menu(commands);
            spawn_options_modal(commands, &GameOptions::default());
            spawn_keybind_modal(commands, &KeybindConfig::default());
            commands.spawn((Button, crate::lobby::OptionsOpenButton));
            commands.spawn((Button, KeybindOpenButton));
        });
        Self { app, dir }
    }

    fn files(&self) -> Files {
        let at = |name: &str| self.dir.join(name);
        Files {
            options: GameOptions::load_from(&at("options.json")),
            palette: AccessibilitySettings::load(Some(at("accessibility.json"))).palette(),
            chat: ChatModeration::load_from(&at("chat_settings.json")),
            faces_battlefield: UserProfileStore::load_from(&at("profiles.json")).camera_face_battlefield,
            hotkeys: std::fs::read_to_string(at("keybinds.json")).ok(),
        }
    }

    pub fn saved_name(&self) -> Option<String> {
        UserProfileStore::load_from(&self.dir.join("profiles.json")).player_name
    }

    fn get<R: Resource>(&self) -> &R {
        self.app.world().resource::<R>()
    }

    fn set<R: Resource<Mutability = bevy::ecs::component::Mutable>>(&mut self) -> Mut<'_, R> {
        self.app.world_mut().resource_mut::<R>()
    }

    pub fn frame(&mut self) {
        self.app.update();
    }

    /// Click the first button `is` says yes to.
    fn click<T: Component>(&mut self, is: impl Fn(&T) -> bool) {
        let found = with::<T>(&mut self.app).into_iter().find(|e| is(self.app.world().get::<T>(*e).unwrap()));
        let found = found.expect("the button");
        self.app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        self.app.world_mut().run_schedule(Update);
        // Held for one more frame: nothing happens twice.
        self.app.world_mut().run_schedule(Update);
        self.app.world_mut().entity_mut(found).insert(Interaction::None);
        self.frame();
    }

    pub fn press(&mut self, btn: OptionsModalBtn) {
        self.click::<OptionsModalBtn>(|b| *b == btn);
    }

    pub fn answer(&mut self, window: UnsavedIn, choice: UnsavedChoice) {
        let world = self.app.world_mut();
        let mut buttons = world.query::<(Entity, &UnsavedIn, &UnsavedChoice)>();
        let found = buttons.iter(world).find(|(_, w, c)| **w == window && **c == choice).unwrap().0;
        world.entity_mut(found).insert(Interaction::Pressed);
        world.run_schedule(Update);
        world.entity_mut(found).insert(Interaction::None);
        self.frame();
    }

    pub fn key(&mut self, key: KeyCode) {
        crate::observer_hud::tests::press(&mut self.app, &[key]);
    }

    pub fn open_options(&mut self) {
        self.click::<crate::lobby::OptionsOpenButton>(|_| true);
        assert!(self.get::<OptionsModalState>().open);
    }

    fn open_hotkeys(&mut self) {
        self.click::<KeybindOpenButton>(|_| true);
        assert!(self.get::<KeybindConfig>().modal_open);
    }

    fn preset(&mut self, preset: HotkeyPreset) {
        self.click::<KeybindPresetBtn>(|b| b.0 == preset);
    }

    /// `(open, asking)`, and the picture says the same.
    pub fn options_window(&mut self) -> (bool, bool) {
        let state = self.get::<OptionsModalState>();
        let now = (state.open, state.asking);
        assert_eq!(self.look::<OptionsModalRoot>(UnsavedIn::Options), now);
        now
    }

    fn hotkey_window(&mut self) -> (bool, bool) {
        let state = self.get::<KeybindConfig>();
        let now = (state.modal_open, state.asking);
        assert_eq!(self.look::<KeybindModalRoot>(UnsavedIn::Hotkeys), now);
        now
    }

    fn look<Root: Component>(&mut self, window: UnsavedIn) -> (bool, bool) {
        let root = with::<Root>(&mut self.app)[0];
        let world = self.app.world_mut();
        let mut sheets = world.query_filtered::<(&UnsavedIn, &Node), With<UnsavedPromptRoot>>();
        let sheet = sheets.iter(world).find(|(w, _)| **w == window).unwrap().1.display;
        (world.get::<Node>(root).unwrap().display == Display::Flex, sheet == Display::Flex)
    }
}

/// One thing of each kind the window can change.
fn change_everything(p: &mut Player) {
    p.press(OptionsModalBtn::Dec(OptionsRow::MasterVolume));
    p.press(OptionsModalBtn::Inc(OptionsRow::HudScale));
    p.press(OptionsModalBtn::Dec(OptionsRow::MinimapSize));
    p.press(OptionsModalBtn::Inc(OptionsRow::MinimapIconSize));
    p.press(OptionsModalBtn::Toggle(OptionsRow::CameraFacing));
    p.press(OptionsModalBtn::Toggle(OptionsRow::UniquePlayerColors));
    p.press(OptionsModalBtn::Toggle(OptionsRow::BattleLog));
    p.press(OptionsModalBtn::Inc(OptionsRow::ClassAttackStance(poz2_sim::StanceUnitClass::Infantry)));
    p.press(OptionsModalBtn::NextPalette);
    p.press(OptionsModalBtn::ProfanityFilter);
    p.press(OptionsModalBtn::ExportMatchStats);
}

#[test]
fn changes_show_at_once_and_are_written_by_save_and_close() {
    let mut p = Player::new("save", 1920.0, 1080.0);
    let before = p.files();
    let scale = p.get::<UiScale>().0;
    p.open_options();
    change_everything(&mut p);
    assert_eq!(p.options_window(), (true, false));
    let live = p.get::<GameOptions>().clone();
    assert_ne!(live, before.options);
    assert_eq!(p.get::<GlobalVolume>().volume.to_linear(), live.master_volume, "the volume is heard at once");
    assert_ne!(p.get::<UiScale>().0, scale, "the scale is seen at once");
    assert!(!p.get::<LobbyState>().camera_face_battlefield());
    assert_eq!(p.files(), before, "nothing is written while the window is open");

    p.press(OptionsModalBtn::SaveAndClose);
    assert_eq!(p.options_window(), (false, false));
    let after = p.files();
    assert_eq!(after.options, live);
    assert_eq!(after.palette, p.get::<AccessibilitySettings>().palette());
    assert_ne!(after.palette, before.palette);
    assert_eq!((after.chat.profanity_filter, after.chat.export_match_stats), (true, true));
    assert!(!after.faces_battlefield);

    // Opened again it holds nothing against the player.
    p.open_options();
    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (false, false));
}

#[test]
fn discard_puts_back_what_the_window_changed_and_only_that() {
    let mut p = Player::new("discard", 1920.0, 1080.0);
    let before = p.files();
    let (scale, volume) = (p.get::<UiScale>().0, p.get::<GlobalVolume>().volume.to_linear());
    p.open_options();
    change_everything(&mut p);
    p.press(OptionsModalBtn::ResetDefaults);
    change_everything(&mut p);
    // Meanwhile the rest of the program goes on, and writes the file.
    let theme = crate::menu_themes::THEMES[0].slug.clone();
    p.set::<GameOptions>().menu_theme = theme.clone();
    p.get::<GameOptions>().save();
    p.set::<ChatModeration>().mute("Ivan");
    p.frame();
    let mut want = before.clone();
    want.options.menu_theme = theme;
    want.chat.mute("Ivan");
    assert_eq!(p.files(), want, "others may save, and the player's edits stay out of it");

    // Escape asks, and Escape again goes on with the editing.
    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (true, true));
    let asked = p.get::<GameOptions>().clone();
    p.press(OptionsModalBtn::Dec(OptionsRow::MasterVolume));
    assert_eq!(*p.get::<GameOptions>(), asked, "the question is answered first");
    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (true, false));
    p.press(OptionsModalBtn::Cancel);
    p.answer(UnsavedIn::Options, UnsavedChoice::KeepEditing);
    assert_eq!(p.options_window(), (true, false));
    assert_eq!(*p.get::<GameOptions>(), asked, "nothing is lost by asking");

    p.press(OptionsModalBtn::Cancel);
    assert_eq!(p.options_window(), (true, true));
    p.answer(UnsavedIn::Options, UnsavedChoice::Discard);
    assert_eq!(p.options_window(), (false, false));
    p.frame();
    assert_eq!(*p.get::<GameOptions>(), want.options);
    assert_eq!(p.get::<AccessibilitySettings>().palette(), want.palette);
    assert_eq!(*p.get::<ChatModeration>(), want.chat);
    assert_eq!(p.get::<LobbyState>().camera_face_battlefield(), want.faces_battlefield);
    assert_eq!((p.get::<UiScale>().0, p.get::<GlobalVolume>().volume.to_linear()), (scale, volume), "live effects too");
    assert_eq!(p.files(), want);
}

/// The words on the button of the wallpaper lines.
fn wallpaper_says(p: &mut Player, what: crate::gui::WallpaperText) -> String {
    let world = p.app.world_mut();
    let mut texts = world.query::<(&crate::gui::WallpaperText, &Text)>();
    texts.iter(world).find(|(is, _)| **is == what).unwrap().1.0.clone()
}

#[test]
fn the_wallpaper_is_chosen_like_any_other_option() {
    use crate::gui::WallpaperText::{Name, Shuffle};
    let mut p = Player::new("wallpaper", 1920.0, 1080.0);
    let before = p.files();
    p.open_options();
    let drawn = p.get::<MenuThemes>().shown(p.get::<GameOptions>()).slug.clone();
    assert_eq!(wallpaper_says(&mut p, Shuffle), "On");

    p.press(OptionsModalBtn::NextWallpaper);
    let next = p.get::<GameOptions>().menu_theme.clone();
    assert_ne!(next, drawn);
    let name = p.get::<MenuThemes>().shown(p.get::<GameOptions>()).name();
    assert_eq!(wallpaper_says(&mut p, Name), name);
    assert_eq!(wallpaper_says(&mut p, Shuffle), "Off", "one that was picked stays");
    assert_eq!(p.files(), before, "nothing is written yet");

    p.press(OptionsModalBtn::Cancel);
    assert_eq!(p.options_window(), (true, true), "it counts as a change");
    p.answer(UnsavedIn::Options, UnsavedChoice::Discard);
    assert_eq!(p.get::<GameOptions>().menu_theme, before.options.menu_theme);

    p.open_options();
    p.press(OptionsModalBtn::PrevWallpaper);
    p.press(OptionsModalBtn::ShuffleWallpaper);
    assert_eq!(p.get::<GameOptions>().menu_theme, crate::menu_themes::AUTO);
    p.press(OptionsModalBtn::ShuffleWallpaper);
    let kept = p.get::<GameOptions>().menu_theme.clone();
    p.press(OptionsModalBtn::SaveAndClose);
    assert_eq!(p.files().options.menu_theme, kept);
}

/// The Hotkeys tab opens the window of the hotkeys over Options, which waits as it was.
#[test]
fn hotkeys_come_back_to_the_options_they_were_opened_from() {
    let mut p = Player::new("hotkeys-tab", 1920.0, 1080.0);
    let volume = p.get::<GameOptions>().master_volume;
    p.open_options();
    p.press(OptionsModalBtn::Tab(OptionsTab::Audio));
    p.press(OptionsModalBtn::Dec(OptionsRow::MasterVolume));
    let lower = p.get::<GameOptions>().master_volume;
    assert_ne!(lower, volume);

    p.press(OptionsModalBtn::Hotkeys);
    assert_eq!(p.hotkey_window(), (true, false));
    assert_eq!(p.look::<OptionsModalRoot>(UnsavedIn::Options), (false, false), "one window at a time");
    p.key(KeyCode::Escape);
    assert_eq!(p.hotkey_window(), (false, false));
    assert_eq!(p.options_window(), (true, false), "Escape closed the upper one alone");
    let state = p.get::<OptionsModalState>();
    assert_eq!((state.tab, state.dirty), (OptionsTab::Audio, true));
    assert_eq!(p.get::<GameOptions>().master_volume, lower);

    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (true, true), "and it still asks about its own changes");
}

#[test]
fn the_question_can_save_too() {
    let mut p = Player::new("ask-save", 1920.0, 1080.0);
    p.open_options();
    p.press(OptionsModalBtn::Dec(OptionsRow::MinimapSize));
    p.key(KeyCode::Escape);
    p.answer(UnsavedIn::Options, UnsavedChoice::Save);
    assert_eq!(p.options_window(), (false, false));
    assert_eq!(p.files().options, *p.get::<GameOptions>());
    assert_ne!(p.files().options.minimap_size, MinimapSize::default());
}

/// Without a change, or with one that was taken back, nothing is asked.
#[test]
fn an_edit_put_back_is_no_edit() {
    let mut p = Player::new("undone", 1920.0, 1080.0);
    let before = p.files();
    p.open_options();
    p.press(OptionsModalBtn::Cancel);
    assert_eq!(p.options_window(), (false, false));

    p.open_options();
    for row in [OptionsRow::MouseScrollSpeed, OptionsRow::SfxVolume, OptionsRow::Brightness, OptionsRow::HudScale] {
        let (there, back) = (OptionsModalBtn::Inc(row), OptionsModalBtn::Dec(row));
        // A full slider has no way up.
        let (there, back) = if row == OptionsRow::SfxVolume { (back, there) } else { (there, back) };
        p.press(there);
        assert!(p.get::<OptionsModalState>().dirty, "{row:?}");
        p.press(back);
        assert!(!p.get::<OptionsModalState>().dirty, "{row:?}");
    }
    p.press(OptionsModalBtn::NextPalette);
    p.press(OptionsModalBtn::PrevPalette);
    p.press(OptionsModalBtn::ProfanityFilter);
    p.press(OptionsModalBtn::ProfanityFilter);
    p.press(OptionsModalBtn::Tab(OptionsTab::Audio));
    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (false, false));
    assert_eq!(p.files(), before);
}

/// The search bar, a call to a match or the pause menu may close the window under the player's
/// hands, and a match may begin: the edits stay, are saved, and the next visit starts anew.
#[test]
fn a_window_closed_by_something_else_keeps_and_saves_the_edits() {
    let mut p = Player::new("closed", 1920.0, 1080.0);
    p.open_options();
    p.press(OptionsModalBtn::Inc(OptionsRow::HudScale));
    p.press(OptionsModalBtn::TypeAfk);
    p.key(KeyCode::Digit9);
    p.key(KeyCode::Digit0);
    p.set::<OptionsModalState>().open = false;
    p.frame();
    assert_eq!(p.options_window(), (false, false));
    let saved = p.files().options;
    assert_eq!((saved.hud_scale, saved.afk_ai_takeover_secs), (HudScale::P75, 90));
    assert_eq!(saved, *p.get::<GameOptions>());

    p.open_options();
    p.press(OptionsModalBtn::Dec(OptionsRow::MinimapSize));
    p.key(KeyCode::Escape);
    assert_eq!(p.options_window(), (true, true));
    p.set::<LobbyState>().open = false;
    p.frame();
    assert_eq!(p.options_window(), (false, false), "a match began");
    assert_eq!(p.files().options, *p.get::<GameOptions>());
    assert_ne!(p.files().options, saved);

    // The next snapshot is of now: a discard goes back to it and no further.
    let now = p.files();
    p.set::<LobbyState>().open = true;
    p.open_options();
    p.press(OptionsModalBtn::Toggle(OptionsRow::XpKickers));
    p.key(KeyCode::Escape);
    p.answer(UnsavedIn::Options, UnsavedChoice::Discard);
    assert_eq!((p.files(), p.get::<GameOptions>().clone()), (now.clone(), now.options));
}

/// In a match the window lies over the pause menu, which is there again when it closes.
#[test]
fn the_pause_menu_waits_under_the_window() {
    let mut p = Player::new("pause", 1920.0, 1080.0);
    p.set::<LobbyState>().open = false;
    p.frame();
    p.key(KeyCode::Escape);
    let paused = |p: &Player| p.get::<PauseMenuState>().open;
    assert!(paused(&p));
    let before = p.files();
    for choice in [UnsavedChoice::Discard, UnsavedChoice::Save] {
        p.click::<PauseMenuBtn>(|b| *b == PauseMenuBtn::GameOptions);
        assert_eq!(p.options_window(), (true, false));
        p.press(OptionsModalBtn::Toggle(OptionsRow::XpKickers));
        p.key(KeyCode::Escape);
        assert_eq!((p.options_window(), paused(&p)), ((true, true), true));
        p.answer(UnsavedIn::Options, choice);
        assert_eq!((p.options_window(), paused(&p)), ((false, false), true));
        assert_eq!(p.files() == before, choice == UnsavedChoice::Discard);

        p.click::<PauseMenuBtn>(|b| *b == PauseMenuBtn::Options);
        assert_eq!(p.hotkey_window(), (true, false));
        p.key(KeyCode::Escape);
        assert_eq!((p.hotkey_window(), paused(&p)), ((false, false), true));
    }
}

#[test]
fn quitting_with_a_window_open_keeps_the_edits() {
    let mut p = Player::new("quit", 1920.0, 1080.0);
    p.open_options();
    p.press(OptionsModalBtn::Toggle(OptionsRow::XpKickers));
    p.press(OptionsModalBtn::ProfanityFilter);
    p.app.world_mut().write_message(AppExit::Success);
    p.frame();
    let files = p.files();
    assert!(files.chat.profanity_filter);
    assert_eq!(files.options, *p.get::<GameOptions>());
    assert_ne!(files.options.xp_kickers, GameOptions::default().xp_kickers);

    let mut p = Player::new("quit-keys", 1920.0, 1080.0);
    p.open_hotkeys();
    p.preset(HotkeyPreset::WasdCamera);
    p.app.world_mut().write_message(AppExit::Success);
    p.frame();
    assert_eq!(KeybindConfig::load_from(&p.dir.join("keybinds.json")).preset, HotkeyPreset::WasdCamera);
}

#[test]
fn hotkeys_are_tried_out_and_then_saved_or_discarded() {
    let mut p = Player::new("hotkeys", 1920.0, 1080.0);
    let old = p.get::<KeybindConfig>().clone();
    p.open_hotkeys();
    p.key(KeyCode::Escape);
    assert_eq!(p.hotkey_window(), (false, false), "nothing to ask about");

    // Escape leaves the capture, then asks, then goes on with the editing.
    p.open_hotkeys();
    p.click::<KeybindRowButton>(|b| b.0 == KeyAction::AttackMove);
    p.key(KeyCode::KeyK);
    assert_eq!(p.get::<KeybindConfig>().label(KeyAction::AttackMove), "K", "in use at once");
    p.click::<KeybindRowButton>(|b| b.0 == KeyAction::Stop);
    p.key(KeyCode::Escape);
    assert_eq!((p.hotkey_window(), p.get::<KeybindConfig>().listening_for), ((true, false), None));
    p.key(KeyCode::Escape);
    assert_eq!(p.hotkey_window(), (true, true));
    p.preset(HotkeyPreset::Classic);
    assert_eq!(p.get::<KeybindConfig>().preset, old.preset, "the question is answered first");
    p.key(KeyCode::Escape);
    assert_eq!(p.hotkey_window(), (true, false));
    p.preset(HotkeyPreset::WasdCamera);
    p.click::<KeybindFooterBtn>(|b| b.0 == KeybindFooterAction::Cancel);
    assert_eq!((p.hotkey_window(), p.files().hotkeys), ((true, true), None));
    p.answer(UnsavedIn::Hotkeys, UnsavedChoice::Discard);
    assert_eq!(p.hotkey_window(), (false, false));
    let now = p.get::<KeybindConfig>();
    assert_eq!((now.preset, &now.bindings), (old.preset, &old.bindings));
    assert_eq!(p.files().hotkeys, None);

    // A key put back is no change.
    p.open_hotkeys();
    p.preset(HotkeyPreset::Classic);
    p.click::<KeybindFooterBtn>(|b| b.0 == KeybindFooterAction::ResetDefaults);
    p.key(KeyCode::Escape);
    assert_eq!((p.hotkey_window(), p.files().hotkeys), ((false, false), None));

    p.open_hotkeys();
    p.preset(HotkeyPreset::Classic);
    p.click::<KeybindFooterBtn>(|b| b.0 == KeybindFooterAction::SaveAndClose);
    assert_eq!(p.hotkey_window(), (false, false));
    let saved = |p: &Player| KeybindConfig::load_from(&p.dir.join("keybinds.json")).preset;
    assert_eq!(saved(&p), HotkeyPreset::Classic);

    // Closed by the Options window, which opens in its place, and by a match.
    p.open_hotkeys();
    p.preset(HotkeyPreset::WasdCamera);
    p.open_options();
    p.frame();
    assert_eq!((p.hotkey_window(), saved(&p)), ((false, false), HotkeyPreset::WasdCamera));
    p.key(KeyCode::Escape);
    p.open_hotkeys();
    p.preset(HotkeyPreset::GridDefault);
    p.set::<LobbyState>().open = false;
    p.frame();
    assert_eq!((p.hotkey_window(), saved(&p)), ((false, false), HotkeyPreset::GridDefault));
}

/// A file that cannot be written keeps the window open with the reason.
#[test]
fn hotkeys_that_cannot_be_saved_say_so() {
    let mut p = Player::new("hotkeys-fail", 1920.0, 1080.0);
    let in_the_way = p.dir.join("file");
    std::fs::write(&in_the_way, b"no folder").unwrap();
    p.set::<KeybindConfig>().save_path = Some(in_the_way.join("keybinds.json"));
    p.open_hotkeys();
    p.preset(HotkeyPreset::Classic);
    p.key(KeyCode::Escape);
    p.answer(UnsavedIn::Hotkeys, UnsavedChoice::Save);
    assert_eq!(p.hotkey_window(), (true, false));
    assert!(p.get::<KeybindConfig>().status_msg.contains("Save failed"));
    p.key(KeyCode::Escape);
    assert_eq!(p.hotkey_window(), (true, true), "still not saved");
}

/// The question of either window: a card in the middle of the screen, all of it to be read, its
/// buttons beside each other and over everything in the window.
#[test]
fn the_question_fits_the_screen_over_both_windows() {
    for (w, h) in SIZES {
        let mut p = Player::new("prompt", w, h);
        for window in [UnsavedIn::Options, UnsavedIn::Hotkeys] {
            let at = format!("{w}x{h} {window:?}");
            if window == UnsavedIn::Options {
                p.open_options();
                p.press(OptionsModalBtn::Toggle(OptionsRow::XpKickers));
                p.press(OptionsModalBtn::Cancel);
                assert_eq!(p.options_window(), (true, true));
            } else {
                p.open_hotkeys();
                p.preset(HotkeyPreset::Classic);
                p.key(KeyCode::Escape);
                assert_eq!(p.hotkey_window(), (true, true));
            }
            (0..4).for_each(|_| p.frame());
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / p.get::<UiScale>().0);
            let app = &mut p.app;
            let cards: Vec<Rect> =
                with::<UnsavedPromptCard>(app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            assert_eq!(cards.len(), 1, "{at}: one question at a time");
            let card = cards[0];
            assert!(screen.contains(card.min) && screen.contains(card.max), "{at}: {card:?} in {screen:?}");
            assert!((card.center() - screen.center()).abs().max_element() < 1.0, "{at}: {card:?}");
            let buttons: Vec<Rect> =
                with::<UnsavedChoice>(app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            assert_eq!(buttons.len(), 3, "{at}");
            for (i, b) in buttons.iter().enumerate() {
                assert!(card.contains(b.min) && card.contains(b.max), "{at}: {b:?} in {card:?}");
                assert!(buttons[..i].iter().all(|a| !overlap(*a, *b)), "{at}: {b:?} covered");
            }
            // Its sheet takes every click, and is drawn over the window.
            let sheet = with::<UnsavedPromptRoot>(app).into_iter().find(|e| rect_of(app.world(), *e).is_some());
            let sheet = sheet.unwrap();
            assert_eq!(rect_of(app.world(), sheet).unwrap().size(), screen.size(), "{at}");
            let mut under = with::<AfkField>(app);
            under.extend(with::<KeybindRowButton>(app));
            let stack = &app.world().resource::<bevy::ui::UiStack>().uinodes;
            let at_sheet = stack.iter().position(|s| *s == sheet).unwrap();
            for e in under.into_iter().filter(|e| rect_of(app.world(), *e).is_some()) {
                let row = stack.iter().position(|s| *s == e).unwrap();
                assert!(row < at_sheet, "{at}: a row is over the question");
            }
            assert_eq!(cut_texts(app), Vec::<String>::new(), "{at}");
            assert_eq!(flat_boxes(app), Vec::<String>::new(), "{at}");
            p.answer(window, UnsavedChoice::Discard);
        }
        // The footers.
        p.open_options();
        (0..3).for_each(|_| p.frame());
        let foot = [OptionsModalBtn::ResetDefaults, OptionsModalBtn::Cancel, OptionsModalBtn::SaveAndClose];
        let app = &mut p.app;
        let foot: Vec<Rect> = with::<OptionsModalBtn>(app)
            .into_iter()
            .filter(|e| foot.contains(app.world().get::<OptionsModalBtn>(*e).unwrap()))
            .filter_map(|e| rect_of(app.world(), e))
            .collect();
        assert_eq!(foot.len(), 3);
        assert!(foot.windows(2).all(|two| two[0].max.x <= two[1].min.x), "{w}x{h}: {foot:?}");
    }
}

/// A file that cannot be written keeps the window open with the reason, whichever way the player
/// saves. Cancel still leaves.
#[test]
fn options_that_cannot_be_saved_say_so() {
    let mut p = Player::new("options-fail", 1920.0, 1080.0);
    let in_the_way = p.dir.join("file");
    std::fs::write(&in_the_way, b"no folder").unwrap();
    TEST_OPTIONS_PATH.set(Some(in_the_way.join("options.json")));
    let before = p.get::<GameOptions>().clone();
    p.open_options();
    p.press(OptionsModalBtn::Toggle(OptionsRow::XpKickers));
    let shown = |p: &mut Player| {
        let texts = with::<Text>(&mut p.app).into_iter().filter(|e| rect_of(p.app.world(), *e).is_some()).collect::<Vec<_>>();
        texts.into_iter().any(|e| p.app.world().get::<Text>(e).unwrap().0.starts_with("Save failed"))
    };
    p.press(OptionsModalBtn::SaveAndClose);
    p.frame();
    assert!(p.options_window() == (true, false) && shown(&mut p));
    assert_eq!(cut_texts(&mut p.app), Vec::<String>::new());
    p.press(OptionsModalBtn::Cancel);
    p.frame();
    assert!(p.options_window() == (true, true) && !shown(&mut p));
    p.answer(UnsavedIn::Options, UnsavedChoice::Save);
    p.frame();
    assert!(p.options_window() == (true, false) && shown(&mut p));
    p.press(OptionsModalBtn::Cancel);
    p.answer(UnsavedIn::Options, UnsavedChoice::Discard);
    assert_eq!((p.options_window(), p.get::<GameOptions>()), ((false, false), &before));
}
