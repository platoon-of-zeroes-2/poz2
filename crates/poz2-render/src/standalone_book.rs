//! `poz2-client --encyclopedia`: the program as nothing but its [`crate::encyclopedia`].
//!
//! No map, no models, no sounds, no wallpaper and no match are read: only the archives' tables,
//! the interface's pictures and its fonts, so the window is there at once and small. The numbers
//! are the ones a match would have, with the player's mods on them ([`BookStats`]).
//!
//! **Mods.** The header's MODS opens the same window as in the lobby ([`crate::mod_manager`]).
//! What is switched there is on the page at once: a native pack goes on a copy of the stats that
//! are in memory; a `mod.json` folder or an `.sga` archive can change any table, so the archives
//! are read again behind the open page. A pack stays on for the game too, as from the lobby.
//!
//! **The way out.** QUIT, or Escape once there is nothing left to put away ([`step_out`]).
//!
//! With `--capture-ui DIR` it photographs itself ([`Shot`]) and ends.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use poz2_net::ModSet;
use poz2_sim::{ArmyStatsDb, Faction};
use poz2_vfs::{ModRegistry, SgaArchive, Vfs};

use crate::encyclopedia::{BookButton, BookStats, Encyclopedia, EncyclopediaPlugin, LoadChange, Shelf, clear_the_room};
use crate::gui::{PreloadedUiIcons, UiIconBank};
use crate::lobby::{GameOptions, LobbyState};
use crate::ui_button::Interaction;
use crate::{Args, hud_panels, mod_manager, on_first_use, typography, ui_button, ui_chrome, ui_font, ui_layout_fixes, ui_scroll, ui_theme};

/// The archives as they are mounted, and what is read from them.
struct Tables {
    vfs: Vfs,
    /// With the `tuning.json` patches of the mods that are on, without the native packs.
    stats: ArmyStatsDb,
    /// Archives of these mods that could not be opened, by file name.
    torn: Vec<String>,
}

fn read_tables(install_dir: &Path, locale: &str, registry: &ModRegistry) -> Result<Tables> {
    let mut vfs = Vfs::mount(install_dir, locale)?;
    vfs.mount_mod_overlay(registry);
    let mut stats = ArmyStatsDb::load_from_vfs(&vfs);
    stats.apply_tuning_patch(&registry.merged_tuning_patch());
    let archives = registry.enabled().flat_map(|record| &record.sga_paths);
    let torn = archives.filter(|path| SgaArchive::open(path).is_err()).map(|path| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let torn = torn.collect();
    Ok(Tables { vfs, stats, torn })
}

fn kit_icons(stats: &ArmyStatsDb) -> Vec<String> {
    let mut icons: Vec<String> = stats.squad_kits.values().flat_map(|kit| kit.icon_symbols()).map(|icon| icon.to_string()).collect();
    icons.extend(stats.retail_constructions.iter().map(|row| row.spec.icon_name.clone()));
    icons.sort();
    icons.dedup();
    icons
}

pub(crate) fn run(args: &Args, install_dir: &Path) -> Result<()> {
    let begun = Instant::now();
    let registry = ModRegistry::discover(Some(install_dir));
    let Tables { vfs, stats: base, torn } = read_tables(install_dir, &args.locale, &registry)?;
    println!("Encyclopedia: {} archives and {} tables read in {} ms.", vfs.archive_count(), base.rgds_loaded, begun.elapsed().as_millis());
    let mounted: Vec<String> = registry.enabled().map(|m| m.manifest.id.clone()).collect();
    let (icons, faces) = std::thread::scope(|threads| {
        let icons = threads.spawn(|| PreloadedUiIcons::load_with_kits(&vfs, &kit_icons(&base)));
        let faces = typography::RetailFaces::from_vfs(&vfs);
        (icons.join().unwrap_or_default(), faces)
    });

    let capture = args.capture_ui.clone();
    let mut stats = base.clone();
    let mut lobby = LobbyState::new(Vec::new(), "", true).with_mod_registry(registry);
    lobby.native_mods = mod_manager::ModManager::start(&mut stats, capture.is_some());
    if !torn.is_empty() {
        lobby.native_mods.set_notice(&not_opened(&torn));
    }

    let hud_style = hud_panels::HudStylePlugin::with_faces(&faces, &vfs);
    let chrome = ui_chrome::UiChromePlugin::new(Some(&vfs));
    let typewriter = faces.typewriter;
    let choice = match faces.body {
        Some(bytes) => ui_font::UiFontChoice { bytes: Some(bytes), source: ui_font::UiFontSource::Retail },
        None => ui_font::load_ui_font(Some(&vfs)),
    };
    // Every table that is shown is in memory now.
    drop(vfs);

    let options = GameOptions::load_or_default();
    let (width, height) = match &capture {
        Some(_) => crate::capture_suite_logical_size(args.width, args.height),
        None => (args.width.unwrap_or(1440.0), args.height.unwrap_or(900.0)),
    };
    let mut resolution = bevy::window::WindowResolution::new(width as u32, height as u32);
    if capture.is_some() {
        resolution.set_scale_factor_override(Some(1.0));
    }
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: format!("{} v{} - Encyclopedia", poz2_version::PRODUCT_NAME, poz2_version::POZ2_VERSION),
                    resolution,
                    ..default()
                }),
                ..default()
            })
            .set(crate::high_performance_render_plugin())
            .set(crate::frame_threads::plugin())
            .set(bevy::log::LogPlugin { custom_layer: crate::startup::bevy_log_layer, ..default() })
            .disable::<bevy::audio::AudioPlugin>(),
    )
    .insert_resource(bevy::render::error_handler::RenderErrorHandler(crate::graphics_error_is_a_crash))
    .insert_resource(ClearColor(crate::lobby::STEEL_BG))
    .add_plugins((ui_button::ButtonPlugin, ui_scroll::UiScrollPlugin, ui_layout_fixes::UiLayoutFixesPlugin))
    .add_plugins(ui_font::UiFontPlugin { choice })
    .add_plugins((hud_style, typography::TypographyPlugin { typewriter }, chrome, ui_theme::UiThemePlugin))
    .insert_resource(options)
    .insert_resource(lobby)
    .insert_resource(Pictures(icons))
    .insert_resource(BookStats(stats))
    .insert_resource(Source {
        install_dir: install_dir.to_path_buf(),
        locale: args.locale.clone(),
        base,
        shown: mounted.len(),
        mounted,
        packs: None,
        reading: None,
    })
    .insert_resource(Begun(Some(begun)))
    .add_plugins(StandaloneBookPlugin);
    if capture.is_none() {
        app.add_systems(Last, crate::graphics_presets::limit_frame_rate);
    }
    if let Some(dir) = capture {
        app.insert_resource(Tour { dir, shot: 0, frames: 0, saving: None, failed: false }).add_systems(Update, take_tour.after(follow_mods));
    }
    match app.run() {
        AppExit::Success => Ok(()),
        AppExit::Error(code) => anyhow::bail!("the encyclopedia ended with code {code}"),
    }
}

/// What the window does besides showing the book, without a window.
struct StandaloneBookPlugin;

impl Plugin for StandaloneBookPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiScale>()
            // The pictures go to the graphics card as they are shown.
            .add_plugins((mod_manager::ModManagerPlugin, EncyclopediaPlugin, on_first_use::OnFirstUsePlugin))
            .add_systems(Startup, open_book)
            .add_systems(PostStartup, clear_the_room)
            .add_systems(Update, (crate::sync_responsive_ui_scale, crate::lobby::hints::show_hints))
            // Before the page is drawn anew, so that it never shows the old numbers with the new mods.
            .add_systems(Update, (press_mods, follow_mods).chain().before(crate::encyclopedia::press_book_buttons))
            .add_systems(PostUpdate, step_out)
            .add_systems(Last, say_when_ready);
    }
}

/// The icons on their way to the graphics card.
#[derive(Resource, Default)]
struct Pictures(PreloadedUiIcons);

/// When the program began, until the first page is on the screen.
#[derive(Resource)]
struct Begun(Option<Instant>);

fn open_book(mut commands: Commands, mut book: ResMut<Encyclopedia>, pictures: Option<ResMut<Pictures>>, images: Option<ResMut<Assets<Image>>>) {
    commands.spawn(Camera2d);
    if let (Some(mut pictures), Some(mut images)) = (pictures, images) {
        let bank = UiIconBank::upload(&mut pictures.0, &mut images);
        commands.insert_resource(bank);
    }
    commands.remove_resource::<Pictures>();
    book.open(false);
    book.stand_alone(0);
}

fn say_when_ready(mut begun: ResMut<Begun>, frames: Option<Res<bevy::diagnostic::FrameCount>>) {
    // The renderer works one frame behind.
    if frames.is_some_and(|frames| frames.0 >= 2)
        && let Some(begun) = begun.0.take()
    {
        println!("Encyclopedia ready in {} ms.", begun.elapsed().as_millis());
    }
}

/// Where the numbers come from, and which mods are on them.
#[derive(Resource)]
struct Source {
    install_dir: PathBuf,
    locale: String,
    base: ArmyStatsDb,
    /// The archives and folders that are in `base`.
    mounted: Vec<String>,
    /// How many of them.
    shown: usize,
    /// The native packs that are in [`BookStats`]; `None` before the first look.
    packs: Option<ModSet>,
    reading: Option<Reading>,
}

/// The archives being read again, with these mods.
struct Reading {
    mods: Vec<String>,
    done: Arc<Mutex<Option<ReadAnew>>>,
}

/// The tables and the archives that could not be opened, or why there are none.
type ReadAnew = Result<(ArmyStatsDb, Vec<String>), String>;

fn not_opened(torn: &[String]) -> String {
    format!("Not on the page, for it could not be opened: {}", torn.join(", "))
}

fn press_mods(pressed: Query<(&Interaction, &BookButton), Changed<Interaction>>, mut lobby: ResMut<LobbyState>) {
    if pressed.iter().any(|(i, button)| *i == Interaction::Pressed && *button == BookButton::Mods) {
        lobby.mods_modal_open = true;
    }
}

/// Keep the numbers to the mods that are switched on.
fn follow_mods(mut lobby: ResMut<LobbyState>, mut source: ResMut<Source>, mut stats: ResMut<BookStats>, mut book: ResMut<Encyclopedia>) {
    let mut anew = false;
    let wanted = lobby.enabled_mod_ids();
    let read = source.reading.as_ref().and_then(|reading| reading.done.lock().ok()?.take());
    if let Some(read) = read {
        let mods = source.reading.take().map(|reading| reading.mods).unwrap_or_default();
        if mods != wanted {
            // Switched again meanwhile: these numbers were never asked for in the end.
            lobby.native_mods.set_notice("");
        } else {
            match read {
                Ok((base, torn)) => {
                    (source.base, source.shown, anew) = (base, mods.len(), true);
                    let said = if torn.is_empty() { "The page shows these mods.".into() } else { not_opened(&torn) };
                    lobby.native_mods.set_notice(&said);
                }
                Err(why) => lobby.native_mods.set_notice(&format!("The page keeps its numbers: {why}")),
            }
            // Tried once: a set of mods that cannot be read is not read again every frame.
            source.mounted = mods;
        }
    }
    if source.reading.is_none() && wanted != source.mounted {
        let done = Arc::new(Mutex::new(None));
        let (dir, locale, registry, out) = (source.install_dir.clone(), source.locale.clone(), lobby.mod_registry.clone(), done.clone());
        std::thread::spawn(move || {
            let read = read_tables(&dir, &locale, &registry).map(|tables| (tables.stats, tables.torn)).map_err(|why| format!("{why:#}"));
            if let Ok(mut out) = out.lock() {
                *out = Some(read);
            }
        });
        source.reading = Some(Reading { mods: wanted, done });
        lobby.native_mods.set_notice("Reading the archives with these mods...");
    }
    // The panel's Hot-Reload: the packs that are on, from disk again.
    if lobby.native_mods.hot_reload_requested {
        lobby.native_mods.hot_reload_requested = false;
        let said = match lobby.native_mods.reload_active(source.base.clone(), |_| Ok(())) {
            Ok(_) => "The packs that are on were read again.".to_string(),
            Err(why) => why,
        };
        lobby.native_mods.set_notice(&said);
        anew = true;
    }
    let packs = lobby.native_mods.mod_set();
    // The header counts what is in the numbers, not what is still being read.
    let on = source.shown + lobby.native_mods.active_roots().count();
    let first = source.packs.is_none();
    if anew || !first && source.packs.as_ref() != Some(&packs) {
        let mut next = source.base.clone();
        if let Err(why) = lobby.native_mods.apply(&mut next) {
            lobby.native_mods.set_notice(&why);
        }
        stats.0 = next;
    }
    if anew || source.packs.as_ref() != Some(&packs) {
        source.packs = Some(packs);
    }
    if !book.stands_alone_with(on) {
        book.stand_alone(on);
    }
}

/// Escape puts away the mods, then what the book has open, then the program; so does QUIT.
fn step_out(keys: Option<Res<ButtonInput<KeyCode>>>, mut lobby: ResMut<LobbyState>, mut book: ResMut<Encyclopedia>, mut exit: MessageWriter<AppExit>) {
    if keys.is_some_and(|keys| keys.just_pressed(KeyCode::Escape)) {
        if lobby.mods_modal_open {
            lobby.mods_modal_open = false;
        } else {
            book.step_back();
        }
    }
    if !book.is_open() {
        exit.write(AppExit::Success);
    }
}

// ---------------------------------------------------------------------------------------
// Pictures of itself
// ---------------------------------------------------------------------------------------

/// What it photographs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shot {
    Book,
    Pickups,
    Mods,
    /// Two units that have fought it out.
    Duel,
}

impl Shot {
    const ALL: [Self; 4] = [Self::Book, Self::Pickups, Self::Mods, Self::Duel];

    fn name(self) -> &'static str {
        match self {
            Self::Book => "standalone_01_book",
            Self::Pickups => "standalone_02_pickups",
            Self::Mods => "standalone_03_mods",
            Self::Duel => "standalone_04_duel",
        }
    }
}

#[derive(Resource)]
struct Tour {
    dir: PathBuf,
    shot: usize,
    frames: u32,
    /// Set while a picture is written: 0 for now, 1 when it is there, 2 when it failed.
    saving: Option<Arc<AtomicU8>>,
    failed: bool,
}

/// Frames for the layout, the fonts and the pictures to come to rest, and the most one may take.
const SETTLE: u32 = 60;
const PATIENCE: u32 = 600;

fn take_tour(mut commands: Commands, mut tour: ResMut<Tour>, mut book: ResMut<Encyclopedia>, shelf: Res<Shelf>, mut lobby: ResMut<LobbyState>, mut exit: MessageWriter<AppExit>) {
    tour.frames += 1;
    if let Some(saving) = tour.saving.clone() {
        let state = saving.load(Ordering::Acquire);
        if state == 0 && tour.frames < PATIENCE {
            return;
        }
        println!("Captured {}.png{}", Shot::ALL[tour.shot].name(), if state == 1 { "" } else { " FAILED" });
        tour.failed |= state != 1;
        (tour.saving, tour.frames) = (None, 0);
        tour.shot += 1;
        if tour.shot == Shot::ALL.len() {
            exit.write(if tour.failed { AppExit::error() } else { AppExit::Success });
        }
        return;
    }
    let Some(&shot) = Shot::ALL.get(tour.shot) else { return };
    if tour.frames == SETTLE / 2 {
        match shot {
            Shot::Book => book.stage_squad(&shelf, Faction::Soviet, "penal_battalion_mp", &[LoadChange::Vet(1)], false),
            Shot::Pickups => {
                let taken = [LoadChange::Vet(1), LoadChange::Pickup(0)];
                book.stage_squad(&shelf, Faction::Wehrmacht, "grenadier_squad_mp", &taken, true);
            }
            Shot::Mods => {
                mod_manager::stage_mods_demo(&mut lobby, true, false);
                lobby.mods_modal_open = true;
            }
            Shot::Duel => {
                lobby.mods_modal_open = false;
                book.stage_rivals(&shelf);
            }
        }
    }
    // Two that still fight have no result to show, and its page is laid out after that.
    if book.duel_runs() {
        tour.frames = tour.frames.min(SETTLE - 10);
    }
    if tour.frames < SETTLE {
        return;
    }
    let path = tour.dir.join(format!("{}.png", shot.name()));
    let state = Arc::new(AtomicU8::new(0));
    (tour.saving, tour.frames) = (Some(state.clone()), 0);
    if let Err(why) = std::fs::create_dir_all(&tour.dir) {
        eprintln!("Could not make {}: {why}", tour.dir.display());
    }
    commands.spawn(Screenshot::primary_window()).observe(move |shot: On<ScreenshotCaptured>| {
        let saved = crate::write_screenshot_png(&shot.image, &path);
        if let Err(why) = &saved {
            eprintln!("Could not write {}: {why}", path.display());
        }
        state.store(if saved.is_ok() { 1 } else { 2 }, Ordering::Release);
    });
}

#[cfg(test)]
#[path = "standalone_book_tests.rs"]
mod tests;
