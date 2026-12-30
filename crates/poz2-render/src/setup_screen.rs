//! Milestone 54: the "Locate Company of Heroes 2" screen.
//!
//! Shown instead of a terminal error when auto-discovery finds no install. The player
//! types or pastes the folder, or picks it with the OS folder dialog, or clicks one of
//! the Steam libraries found on the PC. A folder holding `RelicCoH2.module` and
//! `CoH2/Archives/AttribArchive.sga` is saved to `profiles.json` (`coh2_dir`) and the
//! game restarts into it. The folder can also be packed first ([`crate::asset_packer_ui`]);
//! the game then restarts into the compact copy.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bevy::app::AppExit;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;

use crate::ui_button::{Button, Interaction};
use crate::asset_packer_ui::{AssetPacker, AssetPackerPlugin, PACK_BUTTON_LABEL};

const BG: Color = Color::srgb(0.07, 0.08, 0.09);
const PANEL: Color = Color::srgb(0.13, 0.14, 0.15);
const EDGE: Color = Color::srgb(0.45, 0.40, 0.28);
const GOLD: Color = Color::srgb(0.93, 0.80, 0.45);
const PAPER: Color = Color::srgb(0.90, 0.88, 0.82);
const MUTED: Color = Color::srgb(0.62, 0.62, 0.60);
const OK_GREEN: Color = Color::srgb(0.45, 0.85, 0.45);
const ERR_RED: Color = Color::srgb(0.95, 0.45, 0.40);
const BTN_IDLE: Color = Color::srgb(0.20, 0.21, 0.22);
const BTN_HOVER: Color = Color::srgb(0.30, 0.31, 0.30);
const BTN_GO: Color = Color::srgb(0.20, 0.42, 0.22);
const MAX_TEXT: usize = 400;

/// What the player is doing on the screen.
#[derive(Resource)]
struct LocateState {
    text: String,
    status: String,
    status_ok: bool,
    libraries: Vec<PathBuf>,
    browse_result: Arc<Mutex<Option<Option<PathBuf>>>>,
    browsing: bool,
    chosen: Arc<Mutex<Option<PathBuf>>>,
    profiles_json: Option<PathBuf>,
    exit_in: Option<f32>,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SetupButton {
    Browse,
    Paste,
    Clear,
    UseFolder,
    /// Pack the typed folder, then play from the pack.
    Compact,
    Quit,
    Library(usize),
}

#[derive(Component)]
struct PathFieldText;

#[derive(Component)]
struct StatusText;

/// What the screen decided (what `main` does next).
pub enum LocateOutcome {
    /// A valid install the player picked (already saved to `profiles.json` when possible).
    Chosen(PathBuf),
    /// The window was closed or Quit was pressed.
    Cancelled,
}

/// Steam libraries that exist on this PC (shown as one-click suggestions).
fn existing_libraries() -> Vec<PathBuf> {
    poz2_vfs::steam::candidate_library_roots()
        .into_iter()
        .filter(|lib| lib.join("steamapps").is_dir())
        .take(5)
        .collect()
}

/// Run the setup window until the player picks a valid folder or quits.
pub fn run_locate_screen(reason: &str) -> LocateOutcome {
    let chosen = Arc::new(Mutex::new(None));
    let profiles_json = poz2_vfs::steam::profiles_json_path();
    let state = LocateState {
        text: String::new(),
        status: reason.to_string(),
        status_ok: false,
        libraries: existing_libraries(),
        browse_result: Arc::new(Mutex::new(None)),
        browsing: false,
        chosen: chosen.clone(),
        profiles_json,
        exit_in: None,
    };
    crate::startup::log_line(&format!(
        "setup screen: {} Steam libraries on this PC: {:?}",
        state.libraries.len(),
        state.libraries
    ));
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: format!("{} v{} - Locate Company of Heroes 2", poz2_version::PRODUCT_NAME, poz2_version::POZ2_VERSION),
                    resolution: bevy::window::WindowResolution::new(980, 640),
                    ..default()
                }),
                ..default()
            })
            .set(bevy::log::LogPlugin {
                custom_layer: crate::startup::bevy_log_layer,
                ..default()
            }),
    )
    // M68 BUG-252: a full Latin-1 system font (no install is mounted yet).
    .add_plugins(crate::ui_font::UiFontPlugin { choice: crate::ui_font::load_ui_font(None) })
    // M71: the same plates as the game, drawn procedurally for the same reason.
    .add_plugins((crate::ui_chrome::UiChromePlugin::new(None), crate::typography::TextShadowPlugin))
    .insert_resource(ClearColor(BG))
    .insert_resource(state)
    .add_plugins((AssetPackerPlugin { remember: true }, LocateScreenPlugin));
    app.run();
    let picked = chosen.lock().ok().and_then(|mut c| c.take());
    match picked {
        Some(dir) => LocateOutcome::Chosen(dir),
        None => LocateOutcome::Cancelled,
    }
}

/// The screen itself, without a window.
struct LocateScreenPlugin;

impl Plugin for LocateScreenPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_locate_ui).add_systems(
            Update,
            (
                type_into_field,
                handle_setup_buttons,
                poll_browse_result,
                use_finished_pack,
                refresh_setup_text,
                exit_after_success,
            )
                .chain(),
        );
    }
}

fn spawn_button(parent: &mut ChildSpawnerCommands<'_>, button: SetupButton, label: &str, width: Val, color: Color) {
    parent
        .spawn((
            Button,
            button,
            Node {
                width,
                height: Val::Px(36.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(0.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(color),
            BorderColor::all(EDGE),
        ))
        .with_children(|b| {
            b.spawn((Text::new(label), TextFont { font_size: FontSize::Px(15.0), ..default() }, TextColor(PAPER)));
        });
}

fn spawn_locate_ui(mut commands: Commands, state: Res<LocateState>) {
    commands.spawn(Camera2d);
    commands
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(900.0),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(12.0),
                    padding: UiRect::all(Val::Px(22.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(EDGE),
            ))
            .with_children(|panel| {
                panel.spawn((Text::new("Locate Company of Heroes 2"), TextFont { font_size: FontSize::Px(30.0), ..default() }, TextColor(GOLD)));
                panel.spawn((
                    Text::new(
                        "Platoon of Zeroes 2 plays with the game files of your own Steam copy of Company of Heroes 2, \
                         but could not find them on its own.\n\
                         Pick the folder that holds RelicCoH2.exe. It is usually\n  \
                         Windows: C:\\Program Files (x86)\\Steam\\steamapps\\common\\Company of Heroes 2\n  \
                         Linux:   ~/.local/share/Steam/steamapps/common/Company of Heroes 2\n\
                         Tip: in Steam, right-click Company of Heroes 2 > Manage > Browse local files, then copy that folder's path.",
                    ),
                    TextFont { font_size: FontSize::Px(14.0), ..default() },
                    TextColor(PAPER),
                ));
                panel
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            min_height: Val::Px(40.0),
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                            border: UiRect::all(Val::Px(2.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.04, 0.04, 0.05)),
                        BorderColor::all(GOLD),
                    ))
                    .with_children(|field| {
                        field.spawn((PathFieldText, Text::new(""), TextFont { font_size: FontSize::Px(16.0), ..default() }, TextColor(PAPER)));
                    });
                panel
                    .spawn(Node { column_gap: Val::Px(8.0), flex_wrap: FlexWrap::Wrap, ..default() })
                    .with_children(|row| {
                        spawn_button(row, SetupButton::Browse, "Browse...", Val::Px(130.0), BTN_IDLE);
                        spawn_button(row, SetupButton::Paste, "Paste (Ctrl+V)", Val::Px(150.0), BTN_IDLE);
                        spawn_button(row, SetupButton::Clear, "Clear", Val::Px(90.0), BTN_IDLE);
                    });
                let heading = if state.libraries.is_empty() {
                    "No Steam library found automatically.".to_string()
                } else {
                    "Steam libraries on this PC (click one to check it):".to_string()
                };
                panel.spawn((Text::new(heading), TextFont { font_size: FontSize::Px(13.0), ..default() }, TextColor(MUTED)));
                panel
                    .spawn(Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(4.0), ..default() })
                    .with_children(|col| {
                        for (i, lib) in state.libraries.iter().enumerate() {
                            spawn_button(col, SetupButton::Library(i), &lib.display().to_string(), Val::Percent(100.0), BTN_IDLE);
                        }
                    });
                panel.spawn((StatusText, Text::new(""), TextFont { font_size: FontSize::Px(15.0), ..default() }, TextColor(ERR_RED)));
                panel
                    .spawn(Node { column_gap: Val::Px(10.0), ..default() })
                    .with_children(|row| {
                        spawn_button(row, SetupButton::UseFolder, "Use This Folder (Enter)", Val::Px(240.0), BTN_GO);
                        spawn_button(row, SetupButton::Compact, PACK_BUTTON_LABEL, Val::Px(370.0), BTN_IDLE);
                        spawn_button(row, SetupButton::Quit, "Quit", Val::Px(100.0), BTN_IDLE);
                    });
                let mut footer = String::new();
                if let Some(p) = &state.profiles_json {
                    footer.push_str(&format!("The folder is remembered in {}\n", p.display()));
                }
                if let Some(p) = crate::startup::app_log_path() {
                    footer.push_str(&format!("Log: {}", p.display()));
                }
                panel.spawn((Text::new(footer), TextFont { font_size: FontSize::Px(12.0), ..default() }, TextColor(MUTED)));
            });
        });
}

fn type_into_field(
    mut events: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<LocateState>,
    packer: Res<AssetPacker>,
) {
    if packer.is_open() {
        events.clear();
        return;
    }
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight]);
    for ev in events.read() {
        if ev.state != ButtonState::Pressed || state.exit_in.is_some() {
            continue;
        }
        if ctrl {
            // Ctrl+V pastes; other shortcuts are ignored (never typed as letters).
            if ev.key_code == KeyCode::KeyV {
                paste(&mut state);
            }
            continue;
        }
        match &ev.logical_key {
            Key::Enter => submit(&mut state),
            Key::Backspace => {
                state.text.pop();
            }
            Key::Space if state.text.len() < MAX_TEXT => state.text.push(' '),
            Key::Character(chars) => {
                for c in chars.chars().filter(|c| !c.is_control()) {
                    if state.text.len() < MAX_TEXT {
                        state.text.push(c);
                    }
                }
            }
            _ => {}
        }
    }
}

fn paste(state: &mut LocateState) {
    match crate::startup::read_clipboard() {
        Some(text) => {
            state.text = poz2_vfs::steam::trim_path_text(&text);
            submit(state);
        }
        None => {
            state.status = "Nothing to paste. Type the path instead.".into();
            state.status_ok = false;
        }
    }
}

/// The install in the typed folder; without one the status line says why.
fn typed_install(state: &mut LocateState) -> Option<PathBuf> {
    let typed = PathBuf::from(poz2_vfs::steam::trim_path_text(&state.text));
    let dir = poz2_vfs::normalize_coh2_dir(&typed);
    if dir.is_none() {
        state.status = poz2_vfs::steam::explain_invalid_coh2_dir(&typed);
        state.status_ok = false;
        crate::startup::log_line(&format!("setup screen: rejected {:?}: {}", typed, state.status));
    }
    dir
}

/// Start the game from the pack the player just made.
fn use_finished_pack(mut state: ResMut<LocateState>, mut packer: ResMut<AssetPacker>) {
    if packer.has_made()
        && let Some(dir) = packer.take_made()
    {
        state.text = dir.display().to_string();
        submit(&mut state);
    }
}

/// Check the typed folder; on success save it and close the window.
fn submit(state: &mut LocateState) {
    let Some(dir) = typed_install(state) else {
        return;
    };
    let mut status = format!("Found Company of Heroes 2 in {}. Starting Platoon of Zeroes 2...", dir.display());
    if let Some(profiles) = &state.profiles_json
        && let Err(err) = poz2_vfs::steam::save_coh2_dir_to_profiles(profiles, &dir) {
            status.push_str(&format!(" (could not remember it: {err})"));
        }
    crate::startup::log_line(&format!("setup screen: chose {}", dir.display()));
    state.text = dir.display().to_string();
    state.status = status;
    state.status_ok = true;
    if let Ok(mut chosen) = state.chosen.lock() {
        *chosen = Some(dir);
    }
    // Leave the confirmation on screen for a moment.
    state.exit_in = Some(0.6);
}

fn handle_setup_buttons(
    mut buttons: Query<(&Interaction, &SetupButton, &mut BackgroundColor), Changed<Interaction>>,
    mut state: ResMut<LocateState>,
    mut packer: ResMut<AssetPacker>,
    mut exit: MessageWriter<AppExit>,
) {
    for (interaction, button, mut bg) in &mut buttons {
        let idle = if *button == SetupButton::UseFolder { BTN_GO } else { BTN_IDLE };
        match interaction {
            Interaction::Hovered => bg.0 = BTN_HOVER,
            Interaction::None => bg.0 = idle,
            Interaction::Pressed => {
                bg.0 = idle;
                if state.exit_in.is_some() {
                    continue;
                }
                match *button {
                    SetupButton::Browse if !state.browsing => {
                        state.browsing = true;
                        state.status = "Choose the Company of Heroes 2 folder in the window that opened...".into();
                        state.status_ok = true;
                        let slot = state.browse_result.clone();
                        std::thread::spawn(move || {
                            let picked = crate::startup::browse_for_folder("Select your Company of Heroes 2 folder");
                            if let Ok(mut s) = slot.lock() {
                                *s = Some(picked);
                            }
                        });
                    }
                    SetupButton::Browse => {}
                    SetupButton::Paste => paste(&mut state),
                    SetupButton::Clear => {
                        state.text.clear();
                        state.status.clear();
                    }
                    SetupButton::UseFolder => submit(&mut state),
                    SetupButton::Compact => {
                        if let Some(dir) = typed_install(&mut state) {
                            state.status = format!("Found Company of Heroes 2 in {}.", dir.display());
                            state.status_ok = true;
                            packer.open(&dir, "english");
                        }
                    }
                    SetupButton::Quit => {
                        exit.write(AppExit::Success);
                    }
                    SetupButton::Library(i) => {
                        if let Some(lib) = state.libraries.get(i).cloned() {
                            state.text = lib.display().to_string();
                            submit(&mut state);
                            if !state.status_ok {
                                state.status = format!(
                                    "Company of Heroes 2 is not installed in the Steam library {}. Install it in Steam, or pick another folder.",
                                    lib.display()
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

fn poll_browse_result(mut state: ResMut<LocateState>) {
    if !state.browsing {
        return;
    }
    let result = state.browse_result.lock().ok().and_then(|mut s| s.take());
    let Some(result) = result else {
        return;
    };
    state.browsing = false;
    match result {
        Some(dir) => {
            state.text = dir.display().to_string();
            submit(&mut state);
        }
        None => {
            state.status = "No folder chosen (or no folder picker is installed). You can also type or paste the path.".into();
            state.status_ok = false;
        }
    }
}

fn refresh_setup_text(
    state: Res<LocateState>,
    time: Res<Time>,
    mut field: Query<&mut Text, (With<PathFieldText>, Without<StatusText>)>,
    mut status: Query<(&mut Text, &mut TextColor), (With<StatusText>, Without<PathFieldText>)>,
) {
    let caret = if state.exit_in.is_none() && ((time.elapsed_secs() * 2.0) as u32).is_multiple_of(2) { "|" } else { " " };
    for mut text in &mut field {
        let want = if state.text.is_empty() && state.exit_in.is_none() {
            format!("{caret} type or paste the folder path here")
        } else {
            format!("{}{caret}", state.text)
        };
        if text.0 != want {
            text.0 = want;
        }
    }
    for (mut text, mut color) in &mut status {
        if text.0 != state.status {
            text.0.clone_from(&state.status);
        }
        let want = if state.status_ok { OK_GREEN } else { ERR_RED };
        if color.0 != want {
            color.0 = want;
        }
    }
}

fn exit_after_success(mut state: ResMut<LocateState>, time: Res<Time>, mut exit: MessageWriter<AppExit>) {
    if let Some(left) = state.exit_in.as_mut() {
        *left -= time.delta_secs();
        if *left <= 0.0 {
            exit.write(AppExit::Success);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_packer_ui::tests_support::{Folder, press, settle, wait_for_pack};
    use crate::asset_packer_ui::PackerButton;
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, ui_app, with};

    fn locate_app(folder: &Folder, w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LocateState {
            text: String::new(),
            status: String::new(),
            status_ok: false,
            libraries: vec!["/games/SteamLibrary".into(); 5],
            browse_result: Arc::default(),
            browsing: false,
            chosen: Arc::default(),
            profiles_json: Some(folder.0.join("profiles.json")),
            exit_in: None,
        })
        .add_message::<AppExit>()
        .add_plugins((AssetPackerPlugin { remember: false }, LocateScreenPlugin));
        app.insert_resource(folder.packer());
        settle(&mut app);
        app
    }

    #[test]
    fn a_folder_can_be_packed_and_played_from_right_away() {
        let folder = Folder::new("setup");
        let mut app = locate_app(&folder, 980.0, 640.0);
        press(&mut app, SetupButton::Compact);
        assert!(!app.world().resource::<AssetPacker>().is_open(), "nothing typed yet");
        assert!(!app.world().resource::<LocateState>().status_ok);

        app.world_mut().resource_mut::<LocateState>().text = folder.install().display().to_string();
        press(&mut app, SetupButton::Compact);
        assert!(app.world().resource::<AssetPacker>().is_open());
        assert!(app.world().resource::<LocateState>().exit_in.is_none(), "the screen stays for the packer");
        press(&mut app, PackerButton::Start);
        wait_for_pack(&mut app);
        assert!(app.world().resource::<LocateState>().chosen.lock().unwrap().is_none(), "the report is read first");
        press(&mut app, PackerButton::Close);
        let state = app.world().resource::<LocateState>();
        assert_eq!(state.chosen.lock().unwrap().as_deref(), Some(folder.out().as_path()));
        assert!(state.exit_in.is_some());
        let saved = poz2_vfs::steam::saved_coh2_dir_from_profiles(&folder.0.join("profiles.json"));
        assert_eq!(saved.as_deref(), Some(folder.out().as_path()));
    }

    #[test]
    fn the_locate_screen_fits_its_window() {
        let folder = Folder::new("setup-fit");
        let mut app = locate_app(&folder, 980.0, 640.0);
        let k = 1.0 / app.world().resource::<UiScale>().0;
        let screen = Rect::new(0.0, 0.0, 980.0 * k, 640.0 * k);
        let mut boxes: Vec<Rect> = Vec::new();
        for e in with::<SetupButton>(&mut app) {
            let rect = rect_of(app.world(), e).expect("shown");
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{rect:?} in {screen:?}");
            assert!(boxes.iter().all(|b| !overlap(rect, *b)), "{rect:?}");
            boxes.push(rect);
        }
        assert_eq!(boxes.len(), 11);
        assert_eq!(cut_texts(&mut app), Vec::<String>::new());
    }
}
