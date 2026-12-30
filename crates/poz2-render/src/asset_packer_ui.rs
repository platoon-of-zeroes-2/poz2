//! The asset packer's window: copy the CoH2 files POZ2 reads into a compact folder (34 GB
//! become about 9.5 GB) without a command line.
//!
//! It opens from Options and from the "Locate Company of Heroes 2" screen. The work is
//! [`poz2_vfs::asset_packer`]'s, with all its refusals, on a thread of its own that mounts
//! the retail files afresh: a mod in play must not get into the pack. Once a pack has been
//! checked, the next start of the game plays from it. The original is never touched; the
//! window says that the space is only free once the player removes it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_vfs::asset_packer::{
    LEGAL_NOTICE, PackError, PackPhase, PackReport, PackResult, check_out_dir, discard_pack, is_packed_folder, pack,
    plan_pack, remember_pack,
};
use poz2_vfs::Vfs;

use crate::VfsResource;
use crate::lobby::widgets::{button, row, set_text, text};
use crate::ui_button::Interaction;
use crate::lobby::{
    BRASS, FIELD_BG, GO, GO_EDGE, GUNMETAL_PANEL, LobbyState, MILITARY_BRASS, MUTED, PAPER, ROW_BG, STEEL_EDGE,
    button_hover_style, set_display,
};

/// The caption of every way into this window.
pub(crate) const PACK_BUTTON_LABEL: &str = "Compact CoH2 Assets (34 GB -> ~9.5 GB)";
/// The pack's folder when the picked one has something in it, and in the data folder.
const PACK_FOLDER: &str = "compact-assets";
/// Over the Options window (236), which opens it.
pub(crate) const PACKER_Z: i32 = 238;
const ERROR_TEXT: Color = Color::srgb(1.0, 0.56, 0.48);

// ---------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------

/// How far the packing thread is, for the window.
#[derive(Debug, Clone, Default, PartialEq)]
struct Progress {
    /// `None` while the install is read and the pack planned.
    phase: Option<PackPhase>,
    current: String,
    files_done: u64,
    files_total: u64,
    bytes_written: u64,
    bytes_total: u64,
    /// What the install takes and the pack does not.
    saved: u64,
    fraction: f32,
}

/// A running pack. Dropping it cancels it and waits until its files are gone.
struct Job {
    progress: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<PackResult<PackReport>>>,
}

impl Job {
    fn start(source: PathBuf, locale: String, out: PathBuf) -> Self {
        let progress = Arc::new(Mutex::new(Progress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (shared, stop) = (progress.clone(), cancel.clone());
        let thread = std::thread::spawn(move || run_pack(&source, &locale, &out, &stop, &shared));
        Self { progress, cancel, thread: Some(thread) }
    }

    fn progress(&self) -> Progress {
        self.progress.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// The result, once the thread is done.
    fn result(&mut self) -> Option<PackResult<PackReport>> {
        let thread = self.thread.take_if(|t| t.is_finished())?;
        let broke = |_| Err(PackError::Refused("the packer stopped unexpectedly".into()));
        Some(thread.join().unwrap_or_else(broke))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_pack(
    source: &Path,
    locale: &str,
    out: &Path,
    cancel: &AtomicBool,
    shared: &Mutex<Progress>,
) -> PackResult<PackReport> {
    let vfs = Vfs::mount(source, locale)?;
    let plan = plan_pack(&vfs, locale, cancel)?;
    let saved = plan.install_bytes().saturating_sub(plan.payload_bytes());
    let result = pack(&vfs, &plan, locale, out, cancel, &mut |p| {
        if let Ok(mut shared) = shared.lock() {
            *shared = Progress {
                phase: Some(p.phase),
                current: p.current_archive.to_string(),
                files_done: p.files_done,
                files_total: p.files_total,
                bytes_written: p.bytes_written,
                bytes_total: p.bytes_total,
                saved,
                fraction: p.fraction(),
            };
        }
    });
    if result.is_err() {
        discard_pack(&plan, out);
    }
    result
}

/// An error with everything that led to it.
fn whole_error(error: &PackError) -> String {
    let mut text = error.to_string();
    let mut next = std::error::Error::source(error);
    while let Some(e) = next {
        text = format!("{e} ({text})");
        next = e.source();
    }
    text
}

fn gb(bytes: u64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

// ---------------------------------------------------------------------------------------
// The window's state
// ---------------------------------------------------------------------------------------

#[derive(Default)]
enum Step {
    #[default]
    Closed,
    /// Waiting for the player's word; with the reason why it cannot start.
    Ready(Option<String>),
    Running(Job),
    Done(String),
    Failed(String),
}

type PickedFolder = Arc<Mutex<Option<Option<PathBuf>>>>;

#[derive(Resource)]
pub(crate) struct AssetPacker {
    step: Step,
    source: PathBuf,
    locale: String,
    out: Option<PathBuf>,
    /// Where the finished pack is written down for the next start.
    exe_dir: Option<PathBuf>,
    profiles: Option<PathBuf>,
    /// The OS folder dialog, while it is open.
    browsing: Option<PickedFolder>,
    /// The pack just made; the setup screen starts the game from it.
    made: Option<PathBuf>,
    /// The bytes of the install and of its pack, once a job has counted them.
    counted: Option<(u64, u64)>,
}

impl AssetPacker {
    fn new(remember: bool) -> Self {
        let live = remember && !cfg!(test);
        Self {
            step: Step::Closed,
            source: PathBuf::new(),
            locale: "english".into(),
            out: poz2_vfs::paths::poz2_data_dir().filter(|_| live).map(|dir| dir.join(PACK_FOLDER)),
            exe_dir: poz2_vfs::paths::exe_dir().filter(|_| live),
            profiles: poz2_vfs::steam::profiles_json_path().filter(|_| live),
            browsing: None,
            made: None,
            counted: None,
        }
    }

    /// One press of Escape: the window closes, except on a running pack, which has a button to
    /// cancel it.
    pub(crate) fn step_back(&mut self) {
        if !matches!(self.step, Step::Running(_)) {
            self.step = Step::Closed;
        }
    }

    pub fn is_open(&self) -> bool {
        !matches!(self.step, Step::Closed)
    }

    /// Offer to pack the install `source`.
    pub fn open(&mut self, source: &Path, locale: &str) {
        if self.is_open() {
            return;
        }
        self.source = source.to_path_buf();
        self.locale = locale.to_string();
        self.made = None;
        self.step = Step::Ready(self.problem());
    }

    /// The finished pack, once, after the player closed the window.
    pub fn take_made(&mut self) -> Option<PathBuf> {
        if self.is_open() { None } else { self.made.take() }
    }

    /// Whether [`Self::take_made`] would give one.
    pub fn has_made(&self) -> bool {
        !self.is_open() && self.made.is_some()
    }

    fn problem(&self) -> Option<String> {
        if is_packed_folder(&self.source) {
            return Some("The game already plays from a compact folder. There is nothing left to pack.".into());
        }
        match &self.out {
            None => Some("Choose a folder for the pack first.".into()),
            Some(out) => check_out_dir(out, &self.source).err().map(|e| e.to_string()),
        }
    }

    /// Pack into `picked`, or into a new folder in it when it has other things in it.
    fn choose(&mut self, picked: &Path) {
        let inside = picked.join(PACK_FOLDER);
        let own = check_out_dir(picked, &self.source).is_ok();
        self.out = Some(if own { picked.to_path_buf() } else { inside });
        self.step = Step::Ready(self.problem());
    }

    fn start(&mut self) {
        self.step = match (self.problem(), &self.out) {
            (None, Some(out)) => {
                Step::Running(Job::start(self.source.clone(), self.locale.clone(), out.clone()))
            }
            (problem, _) => Step::Ready(problem),
        };
    }

    fn cancel(&mut self) {
        if let Step::Running(job) = &self.step {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Move on when the thread is done. Returns the files that now name the pack.
    fn poll(&mut self) -> Vec<PathBuf> {
        let Step::Running(job) = &mut self.step else { return Vec::new() };
        let progress = job.progress();
        if progress.bytes_total > 0 {
            self.counted = Some((progress.bytes_total + progress.saved, progress.bytes_total));
        }
        let Some(result) = job.result() else { return Vec::new() };
        let (report, out) = match (result, &self.out) {
            (Ok(report), Some(out)) => (report, out.clone()),
            (Err(PackError::Cancelled), _) => {
                self.step = Step::Ready(Some("Cancelled. What was copied is removed again.".into()));
                return Vec::new();
            }
            (Err(e), _) => {
                self.step = Step::Failed(whole_error(&e));
                return Vec::new();
            }
            (Ok(_), None) => return Vec::new(),
        };
        self.counted = Some((report.install_bytes, report.packed_bytes));
        let done = format!(
            "{} files copied and checked: {} instead of {}, {} smaller.\n",
            report.files_checked,
            gb(report.packed_bytes),
            gb(report.install_bytes),
            gb(report.saved_bytes()),
        );
        let remember = self.exe_dir.is_some() || self.profiles.is_some();
        let named = if remember {
            remember_pack(&out, self.exe_dir.as_deref(), self.profiles.as_deref())
        } else {
            Ok(Vec::new())
        };
        let (next, named) = match named {
            Ok(named) => (
                "POZ2 plays from it at the next start, unless --coh2-dir or COH2_DIR names another folder. Play a \
                 match that way first; the space is free once you then uninstall the game in Steam."
                    .to_string(),
                named,
            ),
            Err(e) => (
                format!("It could not be set as the game folder ({e}). Start POZ2 with --coh2-dir {}", out.display()),
                Vec::new(),
            ),
        };
        self.made = Some(out);
        self.step = Step::Done(done + &next);
        named
    }
}

// ---------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackerButton {
    /// In Options, on the Graphics tab.
    Open,
    Start,
    Choose,
    Cancel,
    Close,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum PackerText {
    Phase,
    Current,
    Files,
    Bytes,
    Saved,
}

#[derive(Component)]
struct PackerScreen;

#[derive(Component)]
struct PackerBody;

#[derive(Component)]
struct PackerBar;

/// The page the window shows. It is rebuilt when this changes; a running pack only moves the
/// texts and the bar.
#[derive(Clone, PartialEq)]
enum Page {
    Ready { source: String, out: String, problem: Option<String>, can_start: bool },
    Running,
    Done(String),
    Failed(String),
}

pub(crate) struct AssetPackerPlugin {
    /// Offer the player's data folder, and set a finished pack as the game folder. Off in
    /// capture runs; tests never do.
    pub remember: bool,
}

impl Plugin for AssetPackerPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(AssetPacker::new(self.remember))
            .add_systems(Startup, spawn_packer_screen)
            .add_systems(
                Update,
                (press_packer_buttons, take_picked_folder, follow_pack, show_packer_screen, show_pack_tip)
                    .chain()
                    // The tip belongs to Options, and shows what that did in the same frame.
                    .after(crate::gui::handle_options_modal),
            );
    }
}

fn spawn_packer_screen(mut commands: Commands) {
    commands
        .spawn((
            PackerScreen,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.025, 0.82)),
            FocusPolicy::Block,
            GlobalZIndex(PACKER_Z),
        ))
        .with_children(|screen| {
            screen.spawn((
                PackerBody,
                Node {
                    width: Val::Px(820.0),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(GUNMETAL_PANEL),
                BorderColor::all(STEEL_EDGE),
            ));
        });
}

fn press_packer_buttons(
    pressed: Query<(&Interaction, &PackerButton), Changed<Interaction>>,
    game: Option<Res<VfsResource>>,
    mut packer: ResMut<AssetPacker>,
) {
    for (interaction, kind) in &pressed {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match kind {
            PackerButton::Open => {
                if let Some(game) = &game {
                    packer.open(&game.install_dir, &game.locale);
                }
            }
            PackerButton::Start => packer.start(),
            PackerButton::Choose if packer.browsing.is_none() => {
                let slot = PickedFolder::default();
                packer.browsing = Some(slot.clone());
                std::thread::spawn(move || {
                    let picked = crate::startup::browse_for_folder("Choose a folder for the compact assets");
                    if let Ok(mut slot) = slot.lock() {
                        *slot = Some(picked);
                    }
                });
            }
            PackerButton::Choose => {}
            PackerButton::Cancel => packer.cancel(),
            PackerButton::Close => packer.step = Step::Closed,
        }
    }
}

/// What Compact CoH2 Assets does, over its button in Options while the pointer is on it.
#[derive(Component)]
pub(crate) struct PackTip;

#[derive(Component)]
struct PackTipText;

/// The hidden tip, in the option's own row: as wide as the row and above it, so it stays in
/// the window.
pub(crate) fn spawn_pack_tip(row: &mut ChildSpawnerCommands<'_>) {
    row.spawn((
        PackTip,
        crate::ui_chrome::NoChrome,
        crate::ui_theme::DarkGround,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(34.0),
            display: Display::None,
            padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(crate::gui::OPTIONS_SLATE.with_alpha(1.0)),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_child((
        PackTipText,
        Text::new(pack_tip(None, false)),
        TextFont { font_size: FontSize::Px(13.0), ..default() },
        TextColor(PAPER),
        Pickable::IGNORE,
    ));
}

/// The words of the tip. `counted` are the bytes of the install and of its pack, when a job has
/// counted them; `packed` is a game that already plays from a pack.
fn pack_tip(counted: Option<(u64, u64)>, packed: bool) -> String {
    if packed {
        return "The game already plays from a compact folder. There is nothing left to do.".into();
    }
    let (from, to) = counted.map_or(("about 34 GB".into(), "about 9.5 GB".into()), |(from, to)| (gb(from), gb(to)));
    format!(
        "Packs the game's archives ({from}) into a local cache ({to}) that loads faster and takes less disk space. \
         Your Steam install stays untouched. Optional, and only needed once."
    )
}

fn show_pack_tip(
    packer: Res<AssetPacker>,
    game: Option<Res<VfsResource>>,
    hovered: Query<(&PackerButton, &Interaction), Changed<Interaction>>,
    mut tips: Query<&mut Node, With<PackTip>>,
    mut texts: Query<&mut Text, With<PackTipText>>,
    mut over: Local<bool>,
) {
    for (_, interaction) in hovered.iter().filter(|(kind, _)| **kind == PackerButton::Open) {
        *over = *interaction != Interaction::None;
        if *over {
            let packed = game.as_ref().is_some_and(|game| is_packed_folder(&game.install_dir));
            for mut label in &mut texts {
                set_text(&mut label, pack_tip(packer.counted, packed));
            }
        }
    }
    for mut node in &mut tips {
        set_display(&mut node, *over && !packer.is_open());
    }
}

fn take_picked_folder(mut packer: ResMut<AssetPacker>) {
    let Some(slot) = &packer.browsing else { return };
    let Some(picked) = slot.lock().ok().and_then(|mut s| s.take()) else { return };
    packer.browsing = None;
    // Closed or started while the dialog was open: too late.
    if !matches!(packer.step, Step::Ready(_)) {
        return;
    }
    match picked {
        Some(dir) => packer.choose(&dir),
        None => {
            if packer.problem().is_some() {
                packer.step = Step::Ready(Some("No folder chosen, or no folder dialog is installed.".into()));
            }
        }
    }
}

fn follow_pack(mut packer: ResMut<AssetPacker>, lobby: Option<ResMut<LobbyState>>) {
    let named = packer.poll();
    // The lobby writes its own copy of the profiles; it has to agree with the file.
    if let (Some(mut lobby), Some(profiles)) = (lobby, &packer.profiles)
        && named.contains(profiles)
    {
        lobby.profiles.coh2_dir = packer.made.as_ref().map(|dir| dir.display().to_string());
    }
}

fn page(packer: &AssetPacker) -> Option<Page> {
    Some(match &packer.step {
        Step::Closed => return None,
        Step::Ready(note) => Page::Ready {
            source: packer.source.display().to_string(),
            out: packer.out.as_ref().map_or_else(|| "(none chosen)".into(), |p| p.display().to_string()),
            problem: note.clone(),
            can_start: packer.problem().is_none(),
        },
        Step::Running(_) => Page::Running,
        Step::Done(text) => Page::Done(text.clone()),
        Step::Failed(text) => Page::Failed(text.clone()),
    })
}

fn progress_line(role: PackerText, p: &Progress, cancelled: bool) -> String {
    match role {
        _ if cancelled && role == PackerText::Phase => "Stopping...".into(),
        PackerText::Phase => match p.phase {
            None => "Reading the game's archives...".into(),
            Some(PackPhase::Archives) => "Writing archives".into(),
            Some(PackPhase::PlainFiles) => "Copying plain files".into(),
            Some(PackPhase::Verifying) => "Checking every file against the game".into(),
        },
        PackerText::Current => p.current.clone(),
        PackerText::Files => format!("{} of {} files", p.files_done, p.files_total),
        PackerText::Bytes => format!("{} of {} written", gb(p.bytes_written), gb(p.bytes_total)),
        PackerText::Saved => format!("{} saved", gb(p.saved)),
    }
}

#[allow(clippy::type_complexity)]
fn show_packer_screen(
    mut commands: Commands,
    packer: Res<AssetPacker>,
    mut screens: Query<&mut Node, (With<PackerScreen>, Without<PackerBar>)>,
    bodies: Query<Entity, With<PackerBody>>,
    mut buttons: Query<(&PackerButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&PackerText, &mut Text)>,
    mut bars: Query<&mut Node, (With<PackerBar>, Without<PackerScreen>)>,
    mut shown: Local<Option<Page>>,
) {
    for mut node in &mut screens {
        set_display(&mut node, packer.is_open());
    }
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let (fill, border) = if *kind == PackerButton::Start { (GO, GO_EDGE) } else { (ROW_BG, BRASS) };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    if let Step::Running(job) = &packer.step {
        let progress = job.progress();
        let cancelled = job.cancel.load(Ordering::Relaxed);
        for (role, mut label) in &mut texts {
            set_text(&mut label, progress_line(*role, &progress, cancelled));
        }
        for mut node in &mut bars {
            let width = Val::Percent(progress.fraction * 100.0);
            if node.width != width {
                node.width = width;
            }
        }
    }
    let Some(page) = page(&packer) else { return };
    if shown.as_ref() == Some(&page) {
        return;
    }
    if let Ok(body) = bodies.single() {
        commands.entity(body).despawn_children().with_children(|p| spawn_page(p, &page));
        *shown = Some(page);
    }
}

fn spawn_page(p: &mut ChildSpawnerCommands<'_>, page: &Page) {
    text(p, "COMPACT COH2 ASSETS", 22.0, MILITARY_BRASS, None, ());
    let button = |r: &mut ChildSpawnerCommands<'_>, kind, label: &str, width| {
        let (fill, edge) = if kind == PackerButton::Start { (GO, GO_EDGE) } else { (ROW_BG, BRASS) };
        button(r, kind, label, (), Val::Px(width), 40.0, 15.0, fill, edge);
    };
    match page {
        Page::Ready { source, out, problem, can_start } => {
            text(
                p,
                "Copies only the files POZ2 plays with: 34 GB become about 9.5 GB. Campaigns, movies, low-detail \
                 copies and other languages stay behind. Your installed game is only read, never changed.",
                14.0,
                PAPER,
                None,
                (),
            );
            text(p, &format!("From: {source}"), 14.0, PAPER, None, ());
            text(p, &format!("To: {out}"), 14.0, PAPER, None, ());
            text(p, LEGAL_NOTICE, 12.0, MUTED, None, ());
            if let Some(problem) = problem {
                text(p, problem, 14.0, ERROR_TEXT, None, ());
            }
            p.spawn(row(10.0)).with_children(|r| {
                if *can_start {
                    button(r, PackerButton::Start, "START PACKING", 200.0);
                }
                button(r, PackerButton::Choose, "CHOOSE FOLDER...", 200.0);
                button(r, PackerButton::Close, "CLOSE", 130.0);
            });
        }
        Page::Running => {
            text(p, "", 16.0, PAPER, None, PackerText::Phase);
            text(p, "", 13.0, MUTED, None, PackerText::Current);
            p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(FIELD_BG),
                BorderColor::all(STEEL_EDGE),
            ))
            .with_children(|track| {
                let fill = Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() };
                track.spawn((PackerBar, fill, BackgroundColor(GO)));
            });
            p.spawn(row(28.0)).with_children(|r| {
                text(r, "", 14.0, PAPER, None, PackerText::Files);
                text(r, "", 14.0, PAPER, None, PackerText::Bytes);
                text(r, "", 14.0, GO_EDGE, None, PackerText::Saved);
            });
            p.spawn(row(10.0)).with_children(|r| button(r, PackerButton::Cancel, "CANCEL", 130.0));
        }
        Page::Done(report) => {
            text(p, "Finished.", 18.0, GO_EDGE, None, ());
            text(p, report, 14.0, PAPER, None, ());
            p.spawn(row(10.0)).with_children(|r| button(r, PackerButton::Close, "CLOSE", 130.0));
        }
        Page::Failed(why) => {
            text(p, "Not packed. What was copied is removed again.", 16.0, ERROR_TEXT, None, ());
            text(p, why, 14.0, PAPER, None, ());
            p.spawn(row(10.0)).with_children(|r| {
                button(r, PackerButton::Start, "TRY AGAIN", 160.0);
                button(r, PackerButton::Close, "CLOSE", 130.0);
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{rect_of, with};
    use poz2_vfs::asset_packer::write_archive;
    use poz2_vfs::{SgaArchive, SgaFileEntry, StorageType};

    fn crc(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// A made-up install, and room for what the packer writes. Removed afterwards.
    pub(crate) struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!("poz2-packer-ui-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            let folder = Self(path);
            for dir in ["game/CoH2/Archives", "game/CoH2/Locale/English", "game/CoH2/Movies", "exe"] {
                std::fs::create_dir_all(folder.0.join(dir)).unwrap();
            }
            folder.archive("AttribArchive", "attrib", &[("sbps/a.rgd", b"attributes")]);
            folder.archive(
                "Data",
                "data",
                &[("scenarios/mp/2p_x/2p_x.sgb", b"map"), ("scenarios/sp/m01/m01.sgb", b"mission")],
            );
            let game = folder.install();
            std::fs::write(game.join("CoH2/Movies/intro.usm"), vec![0u8; 5000]).unwrap();
            std::fs::write(game.join("CoH2/Locale/English/RelicCoH2.English.ucs"), b"1\tx").unwrap();
            std::fs::write(game.join("RelicCoH2.exe"), b"exe").unwrap();
            std::fs::write(
                game.join("RelicCoH2.module"),
                "[global]\nName = RelicCOH2\n\n[attrib:common]\narchive.01 = CoH2\\Archives\\AttribArchive\n\n\
                 [data:common]\narchive.01 = CoH2\\Archives\\Data\n",
            )
            .unwrap();
            folder
        }

        fn archive(&self, name: &str, alias: &str, entries: &[(&str, &[u8])]) {
            let raw = self.0.join("raw.bin");
            let (mut data, mut files) = (Vec::new(), Vec::new());
            for (path, bytes) in entries {
                files.push(SgaFileEntry {
                    path: (*path).into(),
                    alias: alias.into(),
                    data_rel_offset: data.len() as u32,
                    compressed_len: bytes.len() as u32,
                    uncompressed_len: bytes.len() as u32,
                    mtime: 7,
                    verification_type: 0,
                    storage_type: StorageType::Stored,
                    crc32: crc(bytes),
                });
                data.extend_from_slice(bytes);
            }
            std::fs::write(&raw, &data).unwrap();
            let all: Vec<usize> = (0..files.len()).collect();
            let source = SgaArchive {
                path: raw.clone(),
                name: name.into(),
                version: 7,
                data_offset: 0,
                block_size: 262_144,
                tocs: Vec::new(),
                files,
            };
            let to = self.install().join("CoH2/Archives").join(format!("{name}.sga"));
            write_archive(&source, &all, &to, &mut |_| Ok(())).unwrap();
            std::fs::remove_file(raw).unwrap();
        }

        pub fn install(&self) -> PathBuf {
            self.0.join("game")
        }

        pub fn out(&self) -> PathBuf {
            self.0.join(PACK_FOLDER)
        }

        /// A packer that writes nowhere but in this folder.
        pub fn packer(&self) -> AssetPacker {
            AssetPacker {
                out: Some(self.out()),
                exe_dir: Some(self.0.join("exe")),
                profiles: Some(self.0.join("profiles.json")),
                ..AssetPacker::new(false)
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn settle(app: &mut App) {
        for _ in 0..6 {
            app.update();
        }
    }

    pub(crate) fn press<T: Component + PartialEq>(app: &mut App, kind: T) {
        let found = with::<T>(app)
            .into_iter()
            .find(|e| app.world().get::<T>(*e) == Some(&kind) && rect_of(app.world(), *e).is_some())
            .expect("the button is on screen");
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        if let Ok(mut e) = app.world_mut().get_entity_mut(found) {
            e.insert(Interaction::None);
        }
        settle(app);
    }

    pub(crate) fn wait_for_pack(app: &mut App) {
        let begun = std::time::Instant::now();
        while matches!(app.world().resource::<AssetPacker>().step, Step::Running(_)) {
            assert!(begun.elapsed().as_secs() < 60, "the pack never ends");
            app.update();
        }
        settle(app);
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::{Folder, press, settle, wait_for_pack};
    use super::*;
    use crate::main_menu::{MainMenu, spawn_main_menu};
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, rect_of, ui_app, with};
    use poz2_vfs::steam::{COH2_PATH_FILE_NAME, saved_coh2_dir_from_profiles};

    fn app(folder: &Folder, w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(MainMenu { shown: true })
            .add_plugins(AssetPackerPlugin { remember: false })
            .add_systems(Startup, spawn_main_menu);
        app.insert_resource(folder.packer());
        settle(&mut app);
        app
    }

    fn open(app: &mut App, folder: &Folder) {
        app.world_mut().resource_mut::<AssetPacker>().open(&folder.install(), "english");
        settle(app);
    }

    fn lines(app: &mut App) -> String {
        let texts = with::<Text>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
        texts.map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_pack_made_in_the_window_is_what_the_game_starts_from_next() {
        let folder = Folder::new("done");
        let profiles = folder.0.join("profiles.json");
        poz2_vfs::steam::save_coh2_dir_to_profiles(&profiles, &folder.install()).unwrap();
        let mut app = app(&folder, 1280.0, 720.0);
        open(&mut app, &folder);
        assert!(lines(&mut app).contains("PERSONAL LOCAL USE ONLY"));
        press(&mut app, PackerButton::Start);
        wait_for_pack(&mut app);
        let text = lines(&mut app);
        assert!(text.contains("Finished.") && text.contains("copied and checked"), "{text}");

        assert!(is_packed_folder(&folder.out()));
        let named = std::fs::read_to_string(folder.0.join("exe").join(COH2_PATH_FILE_NAME)).unwrap();
        assert!(named.contains(&folder.out().display().to_string()));
        assert_eq!(saved_coh2_dir_from_profiles(&profiles), Some(folder.out()));
        // The lobby saves this copy the next time anything changes.
        let kept = app.world().resource::<LobbyState>().profiles.coh2_dir.clone();
        assert_eq!(kept, Some(folder.out().display().to_string()));
        let vfs = Vfs::mount(&folder.out(), "english").unwrap();
        assert_eq!(vfs.read("data/scenarios/mp/2p_x/2p_x.sgb").unwrap(), b"map");
        assert!(vfs.get("data/scenarios/sp/m01/m01.sgb").is_none());

        press(&mut app, PackerButton::Close);
        // Asked to pack the pack.
        app.world_mut().resource_mut::<AssetPacker>().open(&folder.out(), "english");
        settle(&mut app);
        assert!(lines(&mut app).contains("already plays from a compact folder"));
    }

    /// The way in is on the Graphics tab of Options, and on the setup screen of a player who has
    /// no game folder yet.
    #[test]
    fn the_main_menu_has_no_button_for_the_compact_assets() {
        let folder = Folder::new("menu");
        let mut app = app(&folder, 1280.0, 720.0);
        let text = lines(&mut app).to_ascii_lowercase();
        assert!(text.contains("options"), "the main menu is up: {text}");
        assert!(!text.contains("compact coh2") && !text.contains("assets"), "{text}");
        assert!(with::<PackerButton>(&mut app).is_empty());
    }

    #[test]
    fn a_cancelled_pack_goes_away_and_can_be_started_again() {
        let folder = Folder::new("cancel");
        let out = folder.out();
        let mut packer = folder.packer();
        packer.open(&folder.install(), "english");
        packer.start();
        packer.cancel();
        while matches!(packer.step, Step::Running(_)) {
            packer.poll();
        }
        // The thread may have been done before the cancel came.
        if packer.made.is_none() {
            assert!(matches!(&packer.step, Step::Ready(Some(note)) if note.contains("Cancelled")));
            assert!(std::fs::read_dir(&out).map_or(0, Iterator::count) == 0);
            assert!(!folder.0.join("exe").join(COH2_PATH_FILE_NAME).exists());
            packer.start();
            while matches!(packer.step, Step::Running(_)) {
                packer.poll();
            }
        }
        assert_eq!(packer.made, Some(out));

        // Cancelled before it began, for certain.
        let (stop, shared) = (AtomicBool::new(true), Mutex::default());
        let result = run_pack(&folder.install(), "english", &folder.0.join("other"), &stop, &shared);
        assert!(matches!(result, Err(PackError::Cancelled)));
        assert!(!folder.0.join("other").exists());
    }

    #[test]
    fn a_folder_it_must_not_write_to_cannot_be_started() {
        let folder = Folder::new("refuse");
        let mut app = app(&folder, 1280.0, 720.0);
        std::fs::create_dir_all(folder.0.join("repo/.git")).unwrap();
        open(&mut app, &folder);
        app.world_mut().resource_mut::<AssetPacker>().choose(&folder.0.join("repo"));
        settle(&mut app);
        assert!(lines(&mut app).contains("git work tree"));
        assert!(with::<PackerButton>(&mut app)
            .iter()
            .all(|e| app.world().get::<PackerButton>(*e) != Some(&PackerButton::Start)));
        app.world_mut().resource_mut::<AssetPacker>().start();
        assert!(!matches!(app.world().resource::<AssetPacker>().step, Step::Running(_)));

        // A folder with things in it gets a new one inside.
        std::fs::create_dir_all(folder.0.join("full")).unwrap();
        std::fs::write(folder.0.join("full/letter.txt"), b"mine").unwrap();
        let mut packer = app.world_mut().resource_mut::<AssetPacker>();
        packer.choose(&folder.0.join("full"));
        assert_eq!(packer.out, Some(folder.0.join("full").join(PACK_FOLDER)));
        assert_eq!(packer.problem(), None);
    }

    #[test]
    fn a_broken_install_ends_in_an_error_page() {
        let folder = Folder::new("broken");
        let mut app = app(&folder, 1280.0, 720.0);
        std::fs::write(folder.install().join("CoH2/Archives/Data.sga"), b"_ARCHIVE cut").unwrap();
        open(&mut app, &folder);
        press(&mut app, PackerButton::Start);
        wait_for_pack(&mut app);
        assert!(lines(&mut app).contains("Not packed."));
        assert!(!is_packed_folder(&folder.out()));
    }

    /// The tip over the Options button: there while the pointer is on it, all to be read, and in
    /// the window.
    #[test]
    fn the_tip_says_what_compact_assets_are_and_stays_in_the_window() {
        use crate::gui::{OptionsModalRoot, OptionsPage, OptionsSlate, spawn_options_modal};
        use crate::lobby::{GameOptions, OptionsTab};
        use crate::ui_chrome_tests::spawn_screen;
        let folder = Folder::new("tip");
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
            let mut app = app(&folder, w, h);
            crate::ui_chrome_tests::set_in_steel(&mut app);
            spawn_screen(&mut app, |commands, _| spawn_options_modal(commands, &GameOptions::default()));
            let root = with::<OptionsModalRoot>(&mut app)[0];
            app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Flex;
            for page in with::<OptionsPage>(&mut app) {
                let on = app.world().get::<OptionsPage>(page).unwrap().0 == OptionsTab::Graphics;
                set_display(&mut app.world_mut().get_mut::<Node>(page).unwrap(), on);
            }
            settle(&mut app);
            let tip = with::<PackTip>(&mut app)[0];
            assert_eq!(rect_of(app.world(), tip), None, "{w}x{h}: only while the pointer is there");
            let button = with::<PackerButton>(&mut app)
                .into_iter()
                .find(|e| app.world().get::<PackerButton>(*e) == Some(&PackerButton::Open))
                .unwrap();
            let point = |app: &mut App, to| {
                app.world_mut().entity_mut(button).insert(to);
                app.world_mut().run_schedule(Update);
                for _ in 0..4 {
                    app.world_mut().run_schedule(PostUpdate);
                }
            };
            for counted in [None, Some((34_123_456_789, 9_512_345_678))] {
                app.world_mut().resource_mut::<AssetPacker>().counted = counted;
                point(&mut app, Interaction::Hovered);
                let text = lines(&mut app);
                for part in ["Steam install stays untouched", "Optional", "loads faster"] {
                    assert!(text.contains(part), "{text}");
                }
                assert_eq!(text.contains("34.12 GB") && text.contains("9.51 GB"), counted.is_some(), "{text}");
                let slate = with::<OptionsSlate>(&mut app)[0];
                let slate = rect_of(app.world(), slate).unwrap();
                let place = rect_of(app.world(), tip).expect("the tip shows");
                assert!(slate.contains(place.min) && slate.contains(place.max), "{w}x{h}: {place:?} in {slate:?}");
                assert!(!crate::ui_chrome_tests::overlap(place, rect_of(app.world(), button).unwrap()));
                let words = with::<PackTipText>(&mut app)[0];
                let words = rect_of(app.world(), words).unwrap();
                assert!(place.contains(words.min) && place.contains(words.max), "{w}x{h}: {words:?} in {place:?}");
                assert!(words.height() > 30.0, "{w}x{h}: it wraps");
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
                // Drawn over the rows it covers.
                let rows = with::<crate::gui::OptionsModalBtn>(&mut app);
                let stack = &app.world().resource::<bevy::ui::UiStack>().uinodes;
                let depth = |e: Entity| stack.iter().position(|s| *s == e).unwrap();
                let covered: Vec<Entity> = rows
                    .into_iter()
                    .filter(|e| rect_of(app.world(), *e).is_some_and(|r| crate::ui_chrome_tests::overlap(r, place)))
                    .collect();
                assert!(!covered.is_empty() && covered.iter().all(|e| depth(*e) < depth(tip)), "{w}x{h}");
                point(&mut app, Interaction::None);
                assert_eq!(rect_of(app.world(), tip), None, "{w}x{h}");
            }
        }
    }

    /// The sizes in the tip are the real ones as soon as a pack was made.
    #[test]
    fn a_finished_pack_gives_the_tip_its_sizes() {
        let folder = Folder::new("sizes");
        let mut packer = folder.packer();
        packer.open(&folder.install(), "english");
        packer.start();
        // Escape does not stop a running pack.
        packer.step_back();
        assert!(packer.is_open());
        while matches!(packer.step, Step::Running(_)) {
            packer.poll();
        }
        let (install, pack) = packer.counted.unwrap();
        assert!(pack > 0 && install > pack + 4000, "the movie stays behind: {install} and {pack}");
        packer.step_back();
        assert!(!packer.is_open());
        assert!(pack_tip(packer.counted, true).contains("already plays from a compact folder"));
    }

    #[test]
    fn the_window_fits_every_window() {
        let folder = Folder::new("fit");
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut app = app(&folder, w, h);
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let screen = Rect::new(0.0, 0.0, w * k, h * k);
            open(&mut app, &folder);
            let running = Job {
                progress: Arc::new(Mutex::new(Progress {
                    phase: Some(PackPhase::Verifying),
                    current: "CoH2/Archives/ArtHighVehicles.sga".into(),
                    files_done: 120_000,
                    files_total: 130_000,
                    bytes_written: 9_500_000_000,
                    bytes_total: 9_500_000_000,
                    saved: 24_800_000_000,
                    fraction: 0.5,
                })),
                cancel: Arc::default(),
                thread: None,
            };
            let long = "/a/rather/long/folder/name".repeat(5);
            let steps = [
                Step::Ready(None),
                Step::Ready(Some(format!("{long} is not empty; pick a new folder"))),
                Step::Running(running),
                Step::Done(format!("Copied.\n{long}")),
                Step::Failed(long),
            ];
            for step in steps {
                app.world_mut().resource_mut::<AssetPacker>().step = step;
                settle(&mut app);
                for e in with::<PackerBody>(&mut app) {
                    let body = rect_of(app.world(), e);
                    assert!(body.is_some_and(|b| screen.contains(b.min) && screen.contains(b.max)), "{w}x{h}: {body:?}");
                }
                let text = lines(&mut app);
                if text.contains("saved") {
                    assert!(text.contains("120000 of 130000 files") && text.contains("24.80 GB saved"), "{text}");
                    assert!(text.contains("ArtHighVehicles"));
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            }
            app.world_mut().resource_mut::<AssetPacker>().step = Step::Closed;
        }
    }
}
