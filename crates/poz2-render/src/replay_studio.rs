//! The replay studio: finding the good moments of a match and filming them.
//!
//! Under the replay bar sits a second timeline with a coloured mark for every highlight
//! ([`poz2_replay::highlights`]): squads wiped out, tanks destroyed, barrages, changes of the
//! lead and close calls. A click on a mark, or `[` and `]`, goes there and turns the camera to
//! it. Beside it are the tools for filming, which a spectator of a live match has as well:
//!
//! * a free camera (`Ctrl+Shift+C`) that goes down to the ground, turns all the way round and
//!   glides; switching it off puts the camera back where it was,
//! * hiding everything drawn over the battlefield (`Ctrl+H`, back with `Ctrl+H` or `Esc`),
//! * a picture (`F12`) or a series of them (`Ctrl+F12`), written to `outputs/captures/`.
//!
//! *Fair-Play Audit* holds every order of the replay against what its player could see
//! ([`crate::fair_play_audit`]); a badge beside the title says what came out.
//!
//! **Never for a player.** Everything here asks [`ViewerMode::sees_everything`] each frame and
//! is switched off, with the camera and the HUD as they were, the moment the answer is no. For
//! a player the keys keep the meaning they have everywhere else.

use std::f32::consts::{PI, TAU};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::ice_surface::SurfaceHeight;
use bevy::ecs::system::SystemParam;
use bevy::gizmos::config::GizmoConfigStore;
use bevy::input::InputSystems;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::camera::visibility::VisibilitySystems;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::tasks::AsyncComputeTaskPool;
use bevy::ui::{FocusPolicy, RelativeCursorPosition, UiSystems};
use poz2_replay::highlights::{Highlight, HighlightKind, HighlightScan, next_after, prev_before};
use poz2_sim::SimWorld;

use crate::camera::RtsCamera;
use crate::chat_ping::ChatState;
use crate::fair_play_audit::FairPlayAudit;
use crate::gui::{self, OptionsModalState, PauseMenuState, ReplayControlsBar};
use crate::input::{PlayerControlState, claim_ui_pointer, handle_player_rts_input};
use crate::keybinds::KeybindConfig;
use crate::lobby::{LobbyState, ReplayPlaybackState};
use crate::minimap::aim_camera_at_ground;
use crate::observer_hud::{CHIP_Z, ObserverHud, ViewerMode, control_observer_hud, in_match, set_text, show, spawn_line};
use crate::postgame::{clip_chars, mmss_from_tick};
use crate::ui_button::{Button, Interaction};
use crate::{ReplaySnapshotCache, SimResource};

/// As wide as the replay bar above it.
const PANEL_W: f32 = 648.0;
/// Where the panel goes when there is no replay bar.
const PANEL_TOP: f32 = 66.0;
const PANEL_GAP: f32 = 3.0;
const PIP_W: f32 = 6.0;
/// The message line, over the panel.
const MESSAGE_Z: i32 = CHIP_Z + 1;

const PANEL_BG: Color = Color::srgba(0.035, 0.045, 0.055, 0.90);
const TRACK_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.75);
const TRACK_FILL: Color = Color::srgb(0.30, 0.33, 0.36);
const TEXT: Color = Color::srgb(0.90, 0.92, 0.90);
const DIM: Color = Color::srgb(0.62, 0.66, 0.68);
const GOLD: Color = Color::srgb(0.98, 0.82, 0.32);
const CAUTION: Color = Color::srgb(1.0, 0.72, 0.22);
const BUTTON_BG: Color = Color::srgba(0.10, 0.115, 0.13, 0.92);
const BUTTON_HOVER: Color = Color::srgba(0.22, 0.24, 0.27, 0.96);
const BUTTON_ON: Color = Color::srgb(0.42, 0.31, 0.06);
const BUTTON_REC: Color = Color::srgb(0.62, 0.09, 0.08);
const BUTTON_EDGE: Color = Color::srgb(0.42, 0.46, 0.50);

const MESSAGE_SECS: f32 = 4.0;
const HINT_SECS: f32 = 2.5;
const HIDDEN_HINT: &str = "Ctrl+H or Esc shows the HUD";

fn kind_color(kind: HighlightKind) -> Color {
    match kind {
        HighlightKind::SquadWipe => Color::srgb(0.98, 0.58, 0.20),
        HighlightKind::TankKill => Color::srgb(0.95, 0.25, 0.22),
        HighlightKind::Barrage => Color::srgb(0.98, 0.90, 0.36),
        HighlightKind::VpSwing => Color::srgb(0.36, 0.68, 0.98),
        HighlightKind::CloseCall => Color::srgb(0.82, 0.48, 0.96),
    }
}

fn kind_name(kind: HighlightKind) -> &'static str {
    match kind {
        HighlightKind::SquadWipe => "SQUAD WIPE",
        HighlightKind::TankKill => "TANK KILL",
        HighlightKind::Barrage => "BARRAGE",
        HighlightKind::VpSwing => "LEAD CHANGE",
        HighlightKind::CloseCall => "CLOSE CALL",
    }
}

/// `TANK KILL  04:12  Panther destroyed by IS-2`.
fn describe_highlight(h: &Highlight) -> String {
    format!("{}  {}  {}", kind_name(h.kind), mmss_from_tick(h.tick), clip_chars(&h.label, 60))
}

// =======================================================================================
// The free camera
// =======================================================================================

/// Pitch range: nearly along the ground to nearly straight down.
const FREE_PITCH: (f32, f32) = (0.035, 1.48);
const FREE_DISTANCE: (f32, f32) = (3.0, 120.0);
/// What switching it on glides to, if the camera is steeper or farther.
const OPENING_PITCH: f32 = 0.32;
const OPENING_DISTANCE: f32 = 28.0;
/// It looks at a point this high over the ground, a soldier's chest.
const LOOK_HEIGHT_M: f32 = 1.0;
const EYE_CLEARANCE_M: f32 = 0.8;
/// The camera stays this far inside the playable area.
const EDGE_M: f32 = 2.0;
/// How quickly it follows the hand (1/s).
const GLIDE: f32 = 5.0;
/// The tactical camera pans and is kept off the map's edge by less than this in a frame; more
/// is a jump, by the minimap or a hotkey, and the free camera goes along.
const JUMP_M: f32 = 45.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    focus: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
}

impl Pose {
    fn of(cam: &RtsCamera) -> Self {
        Self { focus: cam.focus, distance: cam.distance, yaw: cam.yaw, pitch: cam.pitch }
    }

    fn write(&self, cam: &mut RtsCamera) {
        cam.focus = self.focus;
        cam.distance = self.distance;
        cam.yaw = self.yaw;
        if cam.yaw.abs() > PI {
            cam.yaw = (cam.yaw + PI).rem_euclid(TAU) - PI;
        }
        cam.pitch = self.pitch;
    }
}

/// The ground the free camera may move over.
struct Ground<'a> {
    half: Vec2,
    height: &'a dyn Fn(f32, f32) -> f32,
}

impl Ground<'_> {
    fn at(&self, x: f32, z: f32) -> f32 {
        let y = (self.height)(x, z);
        if y.is_finite() { y } else { 0.0 }
    }

    fn hold(&self, pose: &mut Pose) {
        let lim = (self.half - EDGE_M).max(Vec2::ZERO);
        pose.focus.x = pose.focus.x.clamp(-lim.x, lim.x);
        pose.focus.z = pose.focus.z.clamp(-lim.y, lim.y);
        pose.focus.y = self.at(pose.focus.x, pose.focus.z) + LOOK_HEIGHT_M;
        pose.distance = pose.distance.clamp(FREE_DISTANCE.0, FREE_DISTANCE.1);
        pose.pitch = pose.pitch.clamp(FREE_PITCH.0, FREE_PITCH.1);
    }
}

/// What the hand asks of the free camera in a frame.
#[derive(Debug, Clone, Copy, Default)]
struct CamHand {
    /// Right and forward, `-1..=1` each.
    pan: Vec2,
    /// Mouse movement (px) that turns, and that drags the ground along.
    turn: Vec2,
    drag: Vec2,
    /// Notches of the wheel, and the turn keys (`-1..=1`).
    zoom: f32,
    spin: f32,
    fast: bool,
}

#[derive(Debug, Clone, Copy)]
struct FreeCam {
    /// The tactical camera as it was.
    before: Pose,
    goal: Pose,
    now: Pose,
}

impl FreeCam {
    fn new(before: Pose) -> Self {
        let mut goal = before;
        goal.pitch = goal.pitch.min(OPENING_PITCH);
        goal.distance = goal.distance.min(OPENING_DISTANCE);
        Self { before, goal, now: before }
    }

    fn look_at(&mut self, x: f32, z: f32) {
        for pose in [&mut self.goal, &mut self.now] {
            (pose.focus.x, pose.focus.z) = (x, z);
        }
    }

    fn step(&mut self, hand: CamHand, ground: &Ground, dt: f32) {
        let goal = &mut self.goal;
        let forward = Vec3::new(-goal.yaw.sin(), 0.0, -goal.yaw.cos());
        let right = Vec3::new(goal.yaw.cos(), 0.0, -goal.yaw.sin());
        let speed = (goal.distance * 0.9).clamp(5.0, 70.0) * if hand.fast { 2.5 } else { 1.0 };
        let pan = hand.pan.clamp_length_max(1.0) * speed * dt;
        goal.focus += right * pan.x + forward * pan.y;
        let drag = hand.drag * goal.distance * 0.0022;
        goal.focus += forward * drag.y - right * drag.x;
        goal.yaw += hand.spin * 1.2 * dt - hand.turn.x * 0.0045;
        goal.pitch += hand.turn.y * 0.0035;
        goal.distance *= (1.0 - hand.zoom * 0.1).clamp(0.6, 1.5);
        ground.hold(goal);

        let follow = 1.0 - (-GLIDE * dt.max(0.0)).exp();
        self.now.focus = self.now.focus.lerp(goal.focus, follow);
        self.now.distance += (goal.distance - self.now.distance) * follow;
        self.now.yaw += (goal.yaw - self.now.yaw) * follow;
        self.now.pitch += (goal.pitch - self.now.pitch) * follow;
        ground.hold(&mut self.now);
        // Over a rise the eye goes up with the ground, and still looks where it did.
        for _ in 0..3 {
            let eye = self.now.eye();
            let short = ground.at(eye.x, eye.z) + EYE_CLEARANCE_M - eye.y;
            if short <= 0.0 {
                break;
            }
            let rise = ((eye.y + short - self.now.focus.y) / self.now.distance).clamp(-1.0, 1.0);
            self.now.pitch = rise.asin().clamp(self.now.pitch, FREE_PITCH.1);
        }
    }
}

impl Pose {
    fn eye(&self) -> Vec3 {
        let dir = Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), self.yaw.cos() * self.pitch.cos());
        self.focus + dir * self.distance
    }
}

// =======================================================================================
// State
// =======================================================================================

/// Which recording the highlights belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Recording {
    seed: u64,
    map: String,
    name: String,
    ticks: u64,
    orders: usize,
}

impl Recording {
    fn is(&self, replay: &ReplayPlaybackState, world: &SimWorld) -> bool {
        self.seed == world.seed
            && self.ticks == replay.total_ticks
            && self.orders == replay.commands.len()
            && self.map == world.map_name
            && self.name == replay.replay_name
    }
}

#[derive(Resource)]
pub struct ReplayStudio {
    /// What the keys asked for since the buttons were last looked at.
    asked: Vec<StudioButton>,
    hud_hidden: bool,
    free_cam_on: bool,
    free_cam: Option<FreeCam>,
    /// A jump to a highlight turns the camera to it.
    camera_follows: bool,
    look_at: Option<(f32, f32)>,
    highlights: Vec<Highlight>,
    /// Goes up when `highlights` changes, for the marks on the timeline.
    version: u64,
    recording: Option<Recording>,
    scan: Option<HighlightScan>,
    scan_revision: u64,
    audit: FairPlayAudit,
    message: Option<(String, f32)>,
    /// The tick a held mouse button last asked for on the timeline.
    dragged_to: Option<u64>,
}

impl Default for ReplayStudio {
    fn default() -> Self {
        Self {
            asked: Vec::new(),
            hud_hidden: false,
            free_cam_on: false,
            free_cam: None,
            camera_follows: true,
            look_at: None,
            highlights: Vec::new(),
            version: 0,
            recording: None,
            scan: None,
            scan_revision: 0,
            audit: FairPlayAudit::Idle,
            message: None,
            dragged_to: None,
        }
    }
}

impl ReplayStudio {
    fn say(&mut self, what: impl Into<String>) {
        self.message = Some((what.into(), MESSAGE_SECS));
    }

    fn hide_hud(&mut self, hidden: bool) {
        self.hud_hidden = hidden;
        self.message = hidden.then(|| (HIDDEN_HINT.to_string(), HINT_SECS));
    }

    /// Everything off. The camera and the HUD are put back by the systems that changed them.
    fn switch_off(&mut self) {
        self.asked.clear();
        self.hud_hidden = false;
        self.free_cam_on = false;
        self.look_at = None;
        self.message = None;
        self.dragged_to = None;
        self.audit.cancel();
    }

    fn forget_recording(&mut self) {
        self.audit.forget();
        if self.recording.take().is_some() || self.scan.is_some() || !self.highlights.is_empty() {
            self.scan = None;
            self.scan_revision = 0;
            self.highlights.clear();
            self.version += 1;
        }
    }

    fn go_to(&mut self, replay: &mut ReplayPlaybackState, index: usize) {
        let Some(h) = self.highlights.get(index) else { return };
        replay.request_seek_to(h.start());
        if self.camera_follows && h.pos.is_some() {
            self.look_at = h.pos;
        }
        let what = describe_highlight(h);
        self.say(what);
    }

    /// To the next highlight (`true`) or the one before.
    fn step_highlight(&mut self, replay: &mut ReplayPlaybackState, forward: bool) {
        let here = replay.seek_base_tick();
        let found = if forward { next_after(&self.highlights, here) } else { prev_before(&self.highlights, here) };
        let index = found.and_then(|h| self.highlights.iter().position(|o| std::ptr::eq(o, h)));
        match index {
            Some(index) => self.go_to(replay, index),
            None => {
                let searching = self.scan.as_ref().filter(|s| !s.is_done()).map(|s| (s.progress() * 100.0) as u32);
                self.say(match (forward, searching) {
                    (true, Some(done)) => format!("No later highlight yet: {done}% of the match searched"),
                    (true, None) => "No later highlight".to_string(),
                    (false, _) => "No earlier highlight".to_string(),
                });
            }
        }
    }

    /// `12 highlights`, with how far the search has come while it runs.
    fn status(&self) -> String {
        let count = match self.highlights.len() {
            0 => "No highlights".to_string(),
            1 => "1 highlight".to_string(),
            n => format!("{n} highlights"),
        };
        match &self.scan {
            Some(scan) if !scan.is_done() => format!("{count} so far, {}% searched", (scan.progress() * 100.0) as u32),
            _ => count,
        }
    }
}

// =======================================================================================
// Pictures and clips
// =======================================================================================

/// Where pictures go, from the folder the game runs in. Git ignores all of `outputs/`.
const CAPTURE_DIR: &str = "outputs/captures";
const CLIP_FPS: f64 = 30.0;
/// Pictures of a clip on their way to the disk. When the disk cannot keep up, the clip has
/// fewer pictures and the game keeps its pace.
const CLIP_IN_FLIGHT: u32 = 4;
const CLIP_MAX_SECS: f64 = 60.0;
const CLIP_MAX_BYTES: u64 = 4 << 30;
/// How long a stopped clip waits for its last pictures.
const CLIP_PATIENCE_SECS: f64 = 5.0;

/// `20261225_143012-123`, UTC.
fn stamp(now: SystemTime) -> String {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    // Civil date from days since 1970, by the eras of 400 years.
    let days = (secs / 86_400) as i64 + 719_468;
    let era = days / 146_097;
    let doe = days % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    format!("{year:04}{month:02}{day:02}_{h:02}{m:02}{s:02}-{:03}", since.subsec_millis())
}

/// The first of `name.ext`, `name_2.ext`, ... that is not there yet.
fn unused(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let ext = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    let mut path = dir.join(format!("{name}{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name}_{n}{ext}"));
        n += 1;
    }
    path
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What has reached the disk of a clip.
#[derive(Debug, Default)]
struct ClipLog {
    /// Number and time (s) of each picture written.
    frames: Vec<(u32, f64)>,
    in_flight: u32,
    bytes: u64,
    error: Option<String>,
}

struct Clip {
    dir: PathBuf,
    started: f64,
    next_at: f64,
    frames: u32,
    stopped: Option<f64>,
    log: Arc<Mutex<ClipLog>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Clip {
    fn new(dir: PathBuf, now: f64) -> Self {
        Self { dir, started: now, next_at: now, frames: 0, stopped: None, log: Arc::default() }
    }

    fn frame_name(number: u32) -> String {
        format!("frame_{number:05}.png")
    }

    /// The next picture's number, if one is due and the disk keeps up.
    fn take(&mut self, now: f64) -> Option<u32> {
        if now < self.next_at || locked(&self.log).in_flight >= CLIP_IN_FLIGHT {
            return None;
        }
        // Even steps, but none made up for after a hitch.
        self.next_at = (self.next_at + 1.0 / CLIP_FPS).max(now);
        self.frames += 1;
        locked(&self.log).in_flight += 1;
        Some(self.frames)
    }

    fn full(&self, now: f64) -> bool {
        let log = locked(&self.log);
        now - self.started >= CLIP_MAX_SECS || log.bytes >= CLIP_MAX_BYTES || log.error.is_some()
    }

    fn settled(&self, now: f64) -> bool {
        self.stopped.is_some_and(|at| locked(&self.log).in_flight == 0 || now - at >= CLIP_PATIENCE_SECS)
    }
}

/// The list `ffmpeg` reads: every picture and how long it stays.
fn frame_list(frames: &[(u32, f64)]) -> String {
    let mut out = String::from("ffconcat version 1.0\n");
    for (i, (number, at)) in frames.iter().enumerate() {
        let next = frames.get(i + 1).map_or(at + 1.0 / CLIP_FPS, |f| f.1);
        out.push_str(&format!("file {}\nduration {:.4}\n", Clip::frame_name(*number), (next - at).max(0.001)));
    }
    // The last length only counts when the picture is named again.
    if let Some((number, _)) = frames.last() {
        out.push_str(&format!("file {}\n", Clip::frame_name(*number)));
    }
    out
}

/// Makes a video of a clip, run in its folder.
const FFMPEG: &str = "ffmpeg -f concat -i clip.ffconcat -vf \"scale=trunc(iw/2)*2:trunc(ih/2)*2\" -r 30 -c:v libx264 -crf 18 -pix_fmt yuv420p clip.mp4";

/// Write what goes with a clip's pictures. Returns what to tell the viewer.
fn finish_clip(dir: &Path, log: &ClipLog) -> String {
    let mut frames = log.frames.clone();
    frames.sort_by_key(|f| f.0);
    if frames.is_empty() {
        return format!("The clip has no pictures: {}", log.error.as_deref().unwrap_or("none was taken"));
    }
    let written = std::fs::write(dir.join("clip.ffconcat"), frame_list(&frames))
        .and_then(|()| std::fs::write(dir.join("make_video.txt"), format!("{FFMPEG}\n")));
    match (written, &log.error) {
        (Err(err), _) => format!("The clip's frame list was not saved: {err}"),
        (_, Some(err)) => format!("Clip {} stopped at {} pictures: {err}", file_name(dir), frames.len()),
        _ => format!("Clip saved: {} ({} pictures)", file_name(dir), frames.len()),
    }
}

#[derive(Resource)]
pub struct StudioCapture {
    dir: PathBuf,
    photo_asked: bool,
    /// The studio itself stays out of the picture taken this frame.
    photo_now: bool,
    clip: Option<Clip>,
    finishing: Vec<Clip>,
    /// What the threads that write have to say.
    reports: Arc<Mutex<Vec<String>>>,
}

impl Default for StudioCapture {
    fn default() -> Self {
        Self {
            dir: PathBuf::from(CAPTURE_DIR),
            photo_asked: false,
            photo_now: false,
            clip: None,
            finishing: Vec::new(),
            reports: Arc::default(),
        }
    }
}

impl StudioCapture {
    fn start_clip(&mut self, now: f64) {
        let dir = unused(&self.dir, &format!("clip_{}", stamp(SystemTime::now())), "");
        self.clip = Some(Clip::new(dir, now));
    }

    fn stop_clip(&mut self, now: f64) {
        if let Some(mut clip) = self.clip.take() {
            clip.stopped = Some(now);
            self.finishing.push(clip);
        }
    }
}

/// Take a picture of this frame and hand it to `save` away from the frame's own thread.
fn shoot(commands: &mut Commands, save: impl FnOnce(Image) + Send + Sync + 'static) {
    let mut save = Some(save);
    commands.spawn(Screenshot::primary_window()).observe(move |mut shot: On<ScreenshotCaptured>| {
        if let Some(save) = save.take() {
            let image = std::mem::take(&mut shot.event_mut().image);
            AsyncComputeTaskPool::get_or_init(Default::default).spawn(async move { save(image) }).detach();
        }
    });
}

/// Save `image` at `path`. Returns the size of the file.
fn save_png(image: &Image, path: &Path) -> Result<u64, String> {
    crate::write_screenshot_png(image, path).map_err(|err| err.to_string())?;
    Ok(std::fs::metadata(path).map_or(0, |m| m.len()))
}

/// Take the pictures asked for, and see clips to their end. A window gives one picture a frame.
fn take_captures(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut capture: ResMut<StudioCapture>,
    mut studio: ResMut<ReplayStudio>,
) {
    let now = time.elapsed_secs_f64();
    let capture = &mut *capture;
    capture.photo_now = std::mem::take(&mut capture.photo_asked);
    if capture.photo_now {
        let path = unused(&capture.dir, &format!("poz2_{}", stamp(SystemTime::now())), "png");
        let reports = Arc::clone(&capture.reports);
        shoot(&mut commands, move |image| {
            let said = match save_png(&image, &path) {
                Ok(_) => {
                    slog!("Snapshot saved: {}", path.display());
                    format!("Saved {}", file_name(&path))
                }
                Err(err) => {
                    swarn!("Snapshot {} was not saved: {err}", path.display());
                    format!("The snapshot was not saved: {err}")
                }
            };
            locked(&reports).push(said);
        });
    }
    if capture.clip.as_ref().is_some_and(|clip| clip.full(now)) {
        capture.stop_clip(now);
    }
    if !capture.photo_now
        && let Some(clip) = &mut capture.clip
        && let Some(number) = clip.take(now)
    {
        let (path, log) = (clip.dir.join(Clip::frame_name(number)), Arc::clone(&clip.log));
        shoot(&mut commands, move |image| {
            let saved = save_png(&image, &path);
            let mut log = locked(&log);
            log.in_flight = log.in_flight.saturating_sub(1);
            match saved {
                Ok(bytes) => {
                    log.bytes += bytes;
                    log.frames.push((number, now));
                }
                Err(err) => log.error = Some(err),
            }
        });
    }
    capture.finishing.retain(|clip| {
        if !clip.settled(now) {
            return true;
        }
        let (dir, log, reports) = (clip.dir.clone(), Arc::clone(&clip.log), Arc::clone(&capture.reports));
        AsyncComputeTaskPool::get_or_init(Default::default)
            .spawn(async move {
                let said = finish_clip(&dir, &locked(&log));
                slog!("{said}. To make a video of it, run this in {}: {FFMPEG}", dir.display());
                locked(&reports).push(said);
            })
            .detach();
        false
    });
    if let Some(said) = locked(&capture.reports).pop() {
        studio.say(said);
    }
}

// =======================================================================================
// Hiding the HUD
// =======================================================================================

/// What was changed to draw a frame without the HUD, to be put back before the next one.
#[derive(Resource, Default)]
struct PutAway {
    nodes: Vec<(Entity, Visibility)>,
    gizmos: Vec<std::any::TypeId>,
}

#[derive(SystemParam)]
struct UiRoots<'w, 's> {
    nodes: Query<
        'w,
        's,
        (Entity, &'static mut Visibility, Has<ChildOf>, Has<UiTargetCamera>, Has<StudioPanel>, Has<StudioMessage>),
        With<Node>,
    >,
}

/// Take the HUD out of the frame about to be drawn. Only the drawing sees it: everything is
/// back before any other system looks, so what a screen shows or hides itself still counts.
fn put_hud_away(
    studio: Res<ReplayStudio>,
    capture: Res<StudioCapture>,
    mut away: ResMut<PutAway>,
    mut roots: UiRoots,
    gizmos: Option<ResMut<GizmoConfigStore>>,
) {
    let all = studio.hud_hidden;
    if !all && !capture.photo_now {
        return;
    }
    let quiet = capture.photo_now || capture.clip.is_some();
    for (entity, mut visibility, child, elsewhere, panel, message) in &mut roots.nodes {
        let hide = if message { quiet } else { all || panel };
        let want = match (child, *visibility) {
            // Another window's picture is not this one's.
            _ if elsewhere || !hide => continue,
            (false, Visibility::Hidden) | (true, Visibility::Hidden | Visibility::Inherited) => continue,
            (false, _) => Visibility::Hidden,
            // It would show in spite of its hidden screen.
            (true, Visibility::Visible) => Visibility::Inherited,
        };
        away.nodes.push((entity, *visibility));
        *visibility = want;
    }
    if all && let Some(mut gizmos) = gizmos {
        for (id, config, _) in gizmos.iter_mut() {
            if config.enabled {
                config.enabled = false;
                away.gizmos.push(*id);
            }
        }
    }
}

fn bring_hud_back(
    mut away: ResMut<PutAway>,
    mut nodes: Query<&mut Visibility>,
    gizmos: Option<ResMut<GizmoConfigStore>>,
) {
    if away.nodes.is_empty() && away.gizmos.is_empty() {
        return;
    }
    for (entity, was) in away.nodes.drain(..) {
        if let Ok(mut visibility) = nodes.get_mut(entity) {
            *visibility = was;
        }
    }
    let ids = std::mem::take(&mut away.gizmos);
    if let Some(mut gizmos) = gizmos {
        for (id, config, _) in gizmos.iter_mut() {
            config.enabled |= ids.contains(id);
        }
    }
}

// =======================================================================================
// Keys and buttons
// =======================================================================================

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StudioButton {
    Previous,
    Next,
    CameraFollows,
    FreeCam,
    HideHud,
    Snapshot,
    Clip,
    FairPlay,
}

impl StudioButton {
    const ALL: [StudioButton; 8] = [
        StudioButton::Previous,
        StudioButton::Next,
        StudioButton::CameraFollows,
        StudioButton::FreeCam,
        StudioButton::HideHud,
        StudioButton::Snapshot,
        StudioButton::Clip,
        StudioButton::FairPlay,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Previous => "[ PREV",
            Self::Next => "NEXT ]",
            Self::CameraFollows => "CAM SNAP",
            Self::FreeCam => "FREE CAM",
            Self::HideHud => "HIDE HUD",
            Self::Snapshot => "SNAPSHOT",
            Self::Clip => "REC CLIP",
            Self::FairPlay => "Fair-Play Audit",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Self::Previous => "Previous highlight  [",
            Self::Next => "Next highlight  ]",
            Self::CameraFollows => "Turn the camera to a highlight when you go to it",
            Self::FreeCam => "Free camera  Ctrl+Shift+C: WASD, Q / E, right drag, wheel",
            Self::HideHud => "Hide everything but the battlefield  Ctrl+H",
            Self::Snapshot => "Save a picture to outputs/captures  F12",
            Self::Clip => "Save a series of pictures to outputs/captures  Ctrl+F12",
            Self::FairPlay => "Check every order against what its player could see through the fog",
        }
    }

    /// Whether only a recording has it: a live match cannot be wound back.
    fn needs_timeline(self) -> bool {
        matches!(self, Self::Previous | Self::Next | Self::CameraFollows | Self::FairPlay)
    }
}

/// What may be in front of the match and takes the keys for itself.
#[derive(SystemParam)]
pub(crate) struct InFront<'w> {
    lobby: Option<Res<'w, LobbyState>>,
    keybinds: Option<Res<'w, KeybindConfig>>,
    chat: Option<Res<'w, ChatState>>,
    pause: Option<Res<'w, PauseMenuState>>,
    options: Option<Res<'w, OptionsModalState>>,
}

impl InFront<'_> {
    fn menu(&self) -> bool {
        self.pause.as_ref().is_some_and(|p| p.open)
            || self.options.as_ref().is_some_and(|o| o.open)
            || self.keybinds.as_ref().is_some_and(|k| k.modal_open)
    }

    fn typing(&self) -> bool {
        self.chat.as_ref().is_some_and(|c| c.typing)
    }

    fn in_match(&self) -> bool {
        in_match(self.lobby.as_deref())
    }
}

/// Read the studio's keys before anyone else and take them out of the frame: `Ctrl+H` asks for
/// help, `Esc` opens the pause menu and `[` winds back five seconds everywhere else.
pub(crate) fn read_studio_keys(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    hud: Res<ObserverHud>,
    front: InFront,
    mut studio: ResMut<ReplayStudio>,
) {
    use KeyCode::*;
    if !hud.mode.sees_everything() || !front.in_match() || front.typing() || front.menu() {
        return;
    }
    let ctrl = keys.any_pressed([ControlLeft, ControlRight]);
    let shift = keys.any_pressed([ShiftLeft, ShiftRight]);
    let alt = keys.any_pressed([AltLeft, AltRight]);
    let bare = !ctrl && !shift && !alt;
    let mut take = |key: KeyCode, when: bool, what: StudioButton| {
        if when && keys.clear_just_pressed(key) {
            studio.asked.push(what);
        }
    };
    let replay = hud.mode == ViewerMode::Replay;
    take(BracketLeft, bare && replay, StudioButton::Previous);
    take(BracketRight, bare && replay, StudioButton::Next);
    take(KeyC, ctrl && shift && !alt, StudioButton::FreeCam);
    take(KeyH, ctrl && !shift && !alt, StudioButton::HideHud);
    take(F12, bare, StudioButton::Snapshot);
    take(F12, ctrl && !shift && !alt, StudioButton::Clip);
    if studio.hud_hidden && keys.clear_just_pressed(Escape) {
        studio.asked.push(StudioButton::HideHud);
    }
    if studio.free_cam_on {
        // They fly the camera now and are no hotkeys.
        for key in [KeyW, KeyA, KeyS, KeyD, KeyQ, KeyE] {
            keys.clear_just_pressed(key);
        }
    }
}

/// Do what the keys and buttons ask, if whoever sits here may.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_studio(
    time: Res<Time<Real>>,
    hud: Res<ObserverHud>,
    front: InFront,
    mut studio: ResMut<ReplayStudio>,
    mut capture: ResMut<StudioCapture>,
    mut replay: Option<ResMut<ReplayPlaybackState>>,
    mut ctrl: ResMut<PlayerControlState>,
    buttons: Query<(&StudioButton, &Interaction), Changed<Interaction>>,
    pips: Query<(&Pip, &Interaction), Changed<Interaction>>,
    track: Query<(&Interaction, &RelativeCursorPosition), With<StudioTrack>>,
    boxes: Query<&Interaction, Or<(With<StudioPanel>, With<StudioButton>, With<Pip>, With<StudioTrack>, With<VerdictBadge>)>>,
) {
    let now = time.elapsed_secs_f64();
    let studio = &mut *studio;
    if !hud.mode.sees_everything() || !front.in_match() {
        studio.switch_off();
        capture.photo_asked = false;
        capture.stop_clip(now);
        return;
    }
    if studio.hud_hidden && front.menu() {
        // A menu nobody can see would hold the match.
        studio.hide_hud(false);
    }
    if let Some((_, left)) = &mut studio.message {
        *left -= time.delta_secs();
        if *left <= 0.0 {
            studio.message = None;
        }
    }
    claim_ui_pointer(&mut ctrl, boxes.iter().any(|i| *i != Interaction::None));
    let mut asked = std::mem::take(&mut studio.asked);
    asked.extend(buttons.iter().filter(|(_, i)| **i == Interaction::Pressed).map(|(b, _)| *b));
    let mut replay = replay.as_deref_mut().filter(|r| r.active && hud.mode == ViewerMode::Replay);
    for button in asked {
        match button {
            StudioButton::Previous | StudioButton::Next => {
                if let Some(replay) = replay.as_deref_mut() {
                    studio.step_highlight(replay, button == StudioButton::Next);
                }
            }
            StudioButton::CameraFollows => studio.camera_follows = !studio.camera_follows,
            StudioButton::FreeCam => {
                studio.free_cam_on = !studio.free_cam_on;
                studio.say(if studio.free_cam_on { "Free camera on" } else { "Free camera off" });
            }
            StudioButton::HideHud => studio.hide_hud(!studio.hud_hidden),
            StudioButton::Snapshot => capture.photo_asked = true,
            StudioButton::Clip if capture.clip.is_some() => capture.stop_clip(now),
            StudioButton::Clip => {
                capture.start_clip(now);
                studio.say("Recording a clip. Ctrl+F12 stops it.");
            }
            // `follow_recording` starts it, which has the match's first world.
            StudioButton::FairPlay => {
                if replay.is_some() {
                    studio.audit.ask();
                }
            }
        }
    }
    let Some(replay) = replay else { return };
    if let Some((pip, _)) = pips.iter().find(|(_, i)| **i == Interaction::Pressed) {
        studio.go_to(replay, pip.0);
    }
    let held = track.iter().find(|(i, _)| **i == Interaction::Pressed);
    let Some(at) = held.and_then(|(_, cursor)| crate::engine_helpers::cursor_share(cursor)) else {
        studio.dragged_to = None;
        return;
    };
    let tick = (f64::from(at.x.clamp(0.0, 1.0)) * replay.total_ticks as f64).round() as u64;
    if studio.dragged_to != Some(tick) {
        studio.dragged_to = Some(tick);
        replay.request_seek_to(tick);
    }
}

// =======================================================================================
// Camera and highlights
// =======================================================================================

/// Move the camera: to a highlight, or freely. Runs after the tactical camera, which a viewer
/// gets back exactly as it was.
#[allow(clippy::too_many_arguments)]
fn drive_camera(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut motion: MessageReader<MouseMotion>,
    mut wheel: MessageReader<MouseWheel>,
    hud: Res<ObserverHud>,
    front: InFront,
    ctrl: Res<PlayerControlState>,
    sim: Res<SimResource>,
    mut studio: ResMut<ReplayStudio>,
    mut camera: Query<(&mut RtsCamera, &mut Transform)>,
) {
    let moved: Vec2 = motion.read().map(|m| m.delta).sum();
    let notches: f32 = wheel.read().map(|w| w.y).sum();
    let Ok((mut cam, mut transform)) = camera.single_mut() else { return };
    let studio = &mut *studio;
    // Asked again here: nothing between the buttons and the camera may slip through.
    let on = studio.free_cam_on && hud.mode.sees_everything() && front.in_match();
    let look_at = studio.look_at.take().filter(|_| hud.mode.sees_everything());
    if !on {
        studio.free_cam_on = false;
        let back = studio.free_cam.take();
        if let Some(free) = back {
            free.before.write(&mut cam);
        }
        if let Some((x, z)) = look_at {
            aim_camera_at_ground(&mut cam, &sim.world, x, z);
        }
        if back.is_some() || look_at.is_some() {
            *transform = cam.compute_transform();
        }
        return;
    }
    let dt = time.delta_secs().min(0.1);
    let free = match &mut studio.free_cam {
        Some(free) => {
            let gone = cam.focus.xz().distance(free.now.focus.xz());
            if gone > JUMP_M {
                free.look_at(cam.focus.x, cam.focus.z);
            }
            free
        }
        None => studio.free_cam.insert(FreeCam::new(Pose::of(&cam))),
    };
    if let Some((x, z)) = look_at {
        free.look_at(x, z);
    }
    let mut hand = CamHand::default();
    if !front.typing() && !front.menu() {
        let axis = |more: KeyCode, less: KeyCode| f32::from(keys.pressed(more)) - f32::from(keys.pressed(less));
        // With Ctrl or Alt they belong to somebody else.
        if !keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::AltRight]) {
            hand.pan = Vec2::new(axis(KeyCode::KeyD, KeyCode::KeyA), axis(KeyCode::KeyW, KeyCode::KeyS));
            hand.spin = axis(KeyCode::KeyQ, KeyCode::KeyE);
        }
        hand.fast = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        if !ctrl.ui_pointer_busy {
            hand.zoom = notches;
            if mouse.pressed(MouseButton::Middle) {
                hand.drag = moved;
            } else if mouse.pressed(MouseButton::Right) || keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]) {
                hand.turn = moved;
            }
        }
    }
    let map = sim.world.map();
    let height = |x: f32, z: f32| sim.world.surface_at(x, z);
    let ground = Ground {
        half: Vec2::new(map.info.playable_width, map.info.playable_height) * 0.5,
        height: &height,
    };
    free.step(hand, &ground, dt);
    free.now.write(&mut cam);
    *transform = cam.compute_transform();
}

/// Search a replay for highlights as soon as it plays, audit it when asked to, and pick up what
/// was found.
fn follow_recording(
    replay: Option<Res<ReplayPlaybackState>>,
    snapshots: Option<Res<ReplaySnapshotCache>>,
    sim: Res<SimResource>,
    mut studio: ResMut<ReplayStudio>,
) {
    let Some(replay) = replay.filter(|r| r.active) else {
        if studio.recording.is_some() {
            studio.forget_recording();
        }
        return;
    };
    if !studio.recording.as_ref().is_some_and(|r| r.is(&replay, &sim.world)) {
        // The world before the first order. It may be the last replay's for a moment.
        let start = snapshots.as_deref().and_then(|s| s.latest_at_or_before(0));
        let Some(start) = start.filter(|w| w.seed == sim.world.seed && w.map_name == sim.world.map_name) else {
            return;
        };
        studio.forget_recording();
        studio.recording = Some(Recording {
            seed: sim.world.seed,
            map: sim.world.map_name.clone(),
            name: replay.replay_name.clone(),
            ticks: replay.total_ticks,
            orders: replay.commands.len(),
        });
        match HighlightScan::start(start.clone(), replay.commands.clone(), replay.total_ticks) {
            Ok(scan) => studio.scan = Some(scan),
            Err(err) => swarn!("No highlights: the search could not start ({err})"),
        }
    }
    if studio.audit.is_asked()
        && let Some(start) = snapshots.as_deref().and_then(|s| s.latest_at_or_before(0))
    {
        studio.audit.begin(&replay, start.clone());
    }
    // A look at an audit that runs is no change.
    if studio.bypass_change_detection().audit.poll() {
        let badge = studio.audit.badge();
        studio.say(badge.map(|(text, _)| format!("Fair-play audit: {text}")).unwrap_or_default());
    }
    let news = studio.scan.as_ref().map(|s| (s.revision(), s)).filter(|(r, _)| *r != studio.scan_revision);
    if let Some((revision, scan)) = news {
        let found = scan.found();
        studio.highlights = found;
        studio.scan_revision = revision;
        studio.version += 1;
    }
}

// =======================================================================================
// The panel
// =======================================================================================

#[derive(Component)]
pub(crate) struct StudioPanel;

/// Root of the line of text that says what was done.
#[derive(Component)]
struct StudioMessage;

/// The boxes of the studio that come, go and move.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum StudioBox {
    Panel,
    Message,
    /// The match was recorded with other numbers than this game plays with.
    Caution,
    Timeline,
    /// The part of the timeline that has been played.
    Played,
    Tip,
    /// What the fair-play audit says.
    Verdict,
}

/// The box of [`StudioBox::Verdict`]: the pointer on it shows the reasons.
#[derive(Component)]
struct VerdictBadge;

#[derive(Component)]
struct StudioTrack;

/// The highlight of this number, on the timeline.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
struct Pip(usize);

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum StudioText {
    Title,
    Status,
    Tip,
    Message,
    Caution,
    Verdict,
    Button(StudioButton),
}

fn spawn_studio(mut commands: Commands) {
    commands
        .spawn((
            StudioPanel,
            crate::ui_clicks::ClicksLikeAWindow,
            StudioBox::Panel,
            Interaction::default(),
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(PANEL_TOP),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-PANEL_W * 0.5)),
                width: Val::Px(PANEL_W),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(PANEL_BG),
            GlobalZIndex(CHIP_Z),
        ))
        .with_children(|panel| {
            panel
                .spawn(Node { justify_content: JustifyContent::SpaceBetween, height: Val::Px(15.0), ..default() })
                .with_children(|row| {
                    row.spawn(Node { column_gap: Val::Px(10.0), ..default() }).with_children(|left| {
                        spawn_line(left, StudioText::Title, 11.0, GOLD, None);
                        left.spawn((
                            StudioBox::Verdict,
                            VerdictBadge,
                            Interaction::default(),
                            FocusPolicy::Block,
                            Node {
                                padding: UiRect::horizontal(Val::Px(6.0)),
                                align_items: AlignItems::Center,
                                display: Display::None,
                                border_radius: BorderRadius::all(Val::Px(3.0)),
                                ..default()
                            },
                            BackgroundColor(BUTTON_BG),
                        ))
                        .with_children(|badge| spawn_line(badge, StudioText::Verdict, 11.0, TEXT, None));
                    });
                    spawn_line(row, StudioText::Status, 11.0, DIM, None);
                });
            panel
                .spawn((StudioBox::Caution, Node { height: Val::Px(16.0), display: Display::None, ..default() }))
                .with_children(|row| spawn_line(row, StudioText::Caution, 12.0, CAUTION, None));
            panel
                .spawn((StudioBox::Timeline, Node { height: Val::Px(16.0), ..default() }))
                .with_children(|row| {
                    row.spawn((
                        StudioTrack,
                        Interaction::default(),
                        RelativeCursorPosition::default(),
                        FocusPolicy::Block,
                        Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                        BackgroundColor(TRACK_BG),
                    ))
                    .with_children(|track| {
                        track.spawn((
                            StudioBox::Played,
                            FocusPolicy::Pass,
                            Node {
                                position_type: PositionType::Absolute,
                                height: Val::Percent(100.0),
                                width: Val::Percent(0.0),
                                ..default()
                            },
                            BackgroundColor(TRACK_FILL),
                        ));
                    });
                });
            panel.spawn(Node { column_gap: Val::Px(4.0), ..default() }).with_children(|row| {
                for button in StudioButton::ALL {
                    row.spawn((
                        Button,
                        button,
                        Node {
                            height: Val::Px(22.0),
                            // Two words need more room than one.
                            flex_grow: if button == StudioButton::FairPlay { 1.6 } else { 1.0 },
                            flex_basis: Val::Px(0.0),
                            border: UiRect::all(Val::Px(1.0)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BackgroundColor(BUTTON_BG),
                        BorderColor::all(BUTTON_EDGE),
                    ))
                    .with_children(|b| spawn_line(b, StudioText::Button(button), 11.0, TEXT, None));
                }
            });
            panel
                .spawn((
                    StudioBox::Tip,
                    FocusPolicy::Pass,
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Percent(100.0),
                        left: Val::Px(0.0),
                        right: Val::Px(0.0),
                        height: Val::Px(20.0),
                        align_items: AlignItems::Center,
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(PANEL_BG),
                ))
                .with_children(|tip| spawn_line(tip, StudioText::Tip, 12.0, TEXT, None));
        });
    commands
        .spawn((
            StudioMessage,
            StudioBox::Message,
            FocusPolicy::Pass,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                bottom: Val::Percent(34.0),
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            GlobalZIndex(MESSAGE_Z),
        ))
        .with_children(|root| {
            root.spawn((
                FocusPolicy::Pass,
                Node { padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)), ..default() },
                BackgroundColor(PANEL_BG),
            ))
            .with_children(|line| spawn_line(line, StudioText::Message, 13.0, TEXT, None));
        });
}

/// Where along the timeline (0 to 1) a tick is.
fn along(tick: u64, total: u64) -> f32 {
    (tick as f64 / total.max(1) as f64).clamp(0.0, 1.0) as f32
}

#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
struct PanelNodes<'w, 's> {
    boxes: Query<
        'w,
        's,
        (&'static StudioBox, &'static mut Node, Option<&'static mut BackgroundColor>),
        (Without<StudioButton>, Without<ReplayControlsBar>),
    >,
    badge: Query<'w, 's, &'static Interaction, With<VerdictBadge>>,
    buttons: Query<
        'w,
        's,
        (&'static StudioButton, &'static Interaction, &'static mut Node, &'static mut BackgroundColor),
        (Without<StudioBox>, Without<ReplayControlsBar>),
    >,
    texts: Query<'w, 's, (&'static StudioText, &'static mut Text, &'static mut TextColor)>,
}

/// Bring the panel up to date.
#[allow(clippy::too_many_arguments)]
fn paint_studio(
    mut commands: Commands,
    time: Res<Time<Real>>,
    hud: Res<ObserverHud>,
    front: InFront,
    studio: Res<ReplayStudio>,
    capture: Res<StudioCapture>,
    replay: Option<Res<ReplayPlaybackState>>,
    bar: Query<(&Node, &ComputedNode, &UiGlobalTransform), With<ReplayControlsBar>>,
    mut nodes: PanelNodes,
    track: Query<Entity, With<StudioTrack>>,
    pips: Query<(Entity, &Pip, &Interaction)>,
    mut drawn: Local<Option<(u64, u64)>>,
) {
    let shown = hud.mode.sees_everything() && front.in_match();
    let replay = replay.filter(|r| shown && r.active && hud.mode == ViewerMode::Replay);
    let mut top = PANEL_TOP;
    if let Some((_, size, at)) = bar.iter().find(|(node, ..)| replay.is_some() && node.display != Display::None) {
        let k = size.inverse_scale_factor();
        let bottom = (at.translation.y + size.size().y * 0.5) * k;
        top = top.max(bottom + PANEL_GAP);
    }
    let total = replay.as_ref().map_or(0, |r| r.total_ticks);
    let want = Some((studio.version, total));
    if *drawn != want {
        *drawn = want;
        for (pip, ..) in &pips {
            commands.entity(pip).despawn();
        }
        for track in &track {
            commands.entity(track).with_children(|track| {
                for (i, h) in studio.highlights.iter().enumerate() {
                    track.spawn((
                        Button,
                        Pip(i),
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(along(h.tick, total) * 100.0),
                            margin: UiRect::left(Val::Px(-PIP_W * 0.5)),
                            width: Val::Px(PIP_W),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(kind_color(h.kind)),
                    ));
                }
            });
        }
    }

    let hovered = pips.iter().find(|(.., i)| **i != Interaction::None);
    let mut tip = hovered.and_then(|(_, pip, _)| studio.highlights.get(pip.0)).map(|h| (describe_highlight(h), kind_color(h.kind)));
    for (button, interaction, mut node, mut fill) in &mut nodes.buttons {
        show(&mut node, replay.is_some() || !button.needs_timeline());
        let over = *interaction != Interaction::None;
        if over {
            let said = studio.audit.detail().filter(|_| *button == StudioButton::FairPlay);
            tip = Some((said.unwrap_or_else(|| button.tip().to_string()), TEXT));
        }
        let on = match button {
            StudioButton::CameraFollows => studio.camera_follows,
            StudioButton::FreeCam => studio.free_cam_on,
            StudioButton::HideHud => studio.hud_hidden,
            StudioButton::FairPlay => studio.audit.in_progress(),
            _ => false,
        };
        let color = match button {
            StudioButton::Clip if capture.clip.is_some() => BUTTON_REC,
            _ if on => BUTTON_ON,
            _ if over => BUTTON_HOVER,
            _ => BUTTON_BG,
        };
        fill.set_if_neq(BackgroundColor(color));
    }
    let at = replay.as_ref().map_or(0.0, |r| along(r.current_tick, total));
    let caution = replay.as_ref().and_then(|r| r.caution);
    let verdict = studio.audit.badge().filter(|_| replay.is_some());
    if verdict.is_some() && nodes.badge.iter().any(|i| *i != Interaction::None) {
        tip = studio.audit.detail().map(|why| (why, TEXT));
    }
    for (which, mut node, fill) in &mut nodes.boxes {
        match which {
            StudioBox::Panel => {
                show(&mut node, shown);
                if node.top != Val::Px(top) {
                    node.top = Val::Px(top);
                }
            }
            StudioBox::Caution => show(&mut node, caution.is_some()),
            StudioBox::Message => show(&mut node, shown && studio.message.is_some()),
            StudioBox::Timeline => show(&mut node, replay.is_some()),
            StudioBox::Tip => show(&mut node, tip.is_some()),
            StudioBox::Verdict => {
                show(&mut node, verdict.is_some());
                if let (Some((_, color)), Some(mut fill)) = (&verdict, fill) {
                    fill.set_if_neq(BackgroundColor(*color));
                }
            }
            StudioBox::Played => {
                let width = Val::Percent((at * 1000.0).round() / 10.0);
                if node.width != width {
                    node.width = width;
                }
            }
        }
    }
    let recorded = capture.clip.as_ref().map(|c| time.elapsed_secs_f64() - c.started);
    for (which, mut text, mut color) in &mut nodes.texts {
        let (want, tint) = match which {
            StudioText::Title => {
                let title = if hud.mode == ViewerMode::Replay { "REPLAY STUDIO" } else { "CASTER TOOLS" };
                (title.to_string(), GOLD)
            }
            StudioText::Status if replay.is_some() => (studio.status(), DIM),
            StudioText::Status => (String::new(), DIM),
            StudioText::Tip => tip.clone().unwrap_or((String::new(), TEXT)),
            StudioText::Message => (studio.message.as_ref().map(|m| m.0.clone()).unwrap_or_default(), TEXT),
            StudioText::Caution => (caution.unwrap_or_default().to_string(), CAUTION),
            StudioText::Verdict => (verdict.as_ref().map(|v| v.0.clone()).unwrap_or_default(), TEXT),
            StudioText::Button(StudioButton::Clip) if recorded.is_some() => {
                (format!("STOP {}s", recorded.unwrap_or_default() as u32), TEXT)
            }
            StudioText::Button(button) => (button.label().to_string(), TEXT),
        };
        set_text(&mut text, &mut color, want, tint);
    }
}

pub struct ReplayStudioPlugin;

impl Plugin for ReplayStudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ReplayStudio>()
            .init_resource::<StudioCapture>()
            .init_resource::<PutAway>()
            .add_systems(Startup, spawn_studio)
            .add_systems(First, bring_hud_back)
            .add_systems(PreUpdate, read_studio_keys.after(InputSystems))
            .add_systems(
                Update,
                (
                    run_studio
                        .after(control_observer_hud)
                        .after(gui::handle_command_gui_clicks)
                        .before(handle_player_rts_input),
                    follow_recording.after(crate::sync_replay_session),
                    drive_camera.after(crate::apply_options_scroll_speed).before(crate::fog::update_fog_shroud),
                    paint_studio.after(run_studio).after(follow_recording),
                ),
            )
            .add_systems(
                PostUpdate,
                (take_captures, put_hud_away)
                    .chain()
                    .after(UiSystems::Prepare)
                    .before(VisibilitySystems::VisibilityPropagate),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_button::Interaction;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};
    use bevy::input::ButtonState;
    use bevy::input::keyboard::{Key, KeyboardInput, NativeKey};
    use bevy::input::mouse::MouseButtonInput;
    use poz2_replay::fair_play::FairPlayVerdict;
    use poz2_sim::SIM_TICK_HZ;

    const SIZES: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
    const TOTAL: u64 = 40 * 60 * SIM_TICK_HZ as u64;

    fn highlights() -> Vec<Highlight> {
        let at = |secs: u64, kind, label: &str, pos| Highlight::new(secs * 8, kind, 0, label, pos);
        vec![
            at(60, HighlightKind::SquadWipe, "MG42 Heavy Machine Gun Team wiped out by Conscripts", Some((20.0, -10.0))),
            at(400, HighlightKind::TankKill, "Panther destroyed by IS-2", Some((-30.0, 25.0))),
            at(900, HighlightKind::Barrage, "Railway Artillery", Some((5.0, 5.0))),
            at(1500, HighlightKind::VpSwing, "Allies take the lead 210-204", None),
            at(2390, HighlightKind::CloseCall, "Axis hold on at 12 VP", None),
        ]
    }

    fn replay_state() -> ReplayPlaybackState {
        ReplayPlaybackState { active: true, total_ticks: TOTAL, replay_name: "test".into(), ..Default::default() }
    }

    /// The studio over a 4v4, watched as `mode`.
    fn studio_app(w: f32, h: f32, mode: ViewerMode) -> App {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>()
            .init_resource::<PauseMenuState>()
            .insert_resource(crate::observer_hud::tests::four_v_four())
            .insert_resource(ObserverHud { mode, ..ObserverHud::default() })
            .add_plugins(ReplayStudioPlugin);
        if mode == ViewerMode::Replay {
            app.insert_resource(replay_state());
        }
        app.world_mut().spawn((camera(), Transform::default()));
        app.update();
        // No search runs here, so the list stays.
        let mut studio = app.world_mut().resource_mut::<ReplayStudio>();
        studio.highlights = highlights();
        studio.version += 1;
        for _ in 0..4 {
            app.update();
        }
        app
    }

    fn camera() -> RtsCamera {
        RtsCamera {
            focus: Vec3::new(12.0, 0.0, -8.0),
            distance: 38.0,
            yaw: 0.4,
            pitch: 0.7,
            bounds_half_x: 128.0,
            bounds_half_z: 128.0,
            base_elevation: 0.0,
        }
    }

    /// The keyboard reports `keys` going down or up.
    fn keyboard(app: &mut App, keys: &[KeyCode], state: ButtonState) {
        for &key_code in keys {
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        }
    }

    /// Hold `keys` for a frame, then let go for one.
    fn press(app: &mut App, keys: &[KeyCode]) {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            keyboard(app, keys, state);
            app.update();
        }
    }

    /// Click with the left button at `at`, a point of the layout.
    fn click(app: &mut App, at: Vec2) {
        let k = app.world().resource::<UiScale>().0;
        let mut windows = app.world_mut().query::<(Entity, &mut Window)>();
        let (window, mut shape) = windows.single_mut(app.world_mut()).unwrap();
        shape.set_cursor_position(Some(at * k));
        for state in [ButtonState::Pressed, ButtonState::Released] {
            // The windowless app has no visibility pass, and the pointer only finds what is seen.
            for mut seen in app.world_mut().query::<&mut InheritedVisibility>().iter_mut(app.world_mut()) {
                *seen = InheritedVisibility::VISIBLE;
            }
            app.world_mut().write_message(MouseButtonInput { button: MouseButton::Left, state, window });
            app.update();
        }
    }

    fn studio(app: &App) -> &ReplayStudio {
        app.world().resource::<ReplayStudio>()
    }

    fn pose(app: &mut App) -> (Pose, Transform) {
        let (cam, at) = app.world_mut().query::<(&RtsCamera, &Transform)>().single(app.world()).unwrap();
        (Pose::of(cam), *at)
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-studio-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    // ---- Highlights ----

    #[test]
    fn the_keys_step_through_the_highlights_and_turn_the_camera() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let asked = |app: &App| app.world().resource::<ReplayPlaybackState>().seek_request;
        press(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(asked(&app), Some(60 * 8 - 24), "three seconds before the first");
        let (cam, _) = pose(&mut app);
        assert_eq!((cam.focus.x, cam.focus.z), (20.0, -10.0));
        press(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(asked(&app), Some(400 * 8 - 24));
        press(&mut app, &[KeyCode::BracketLeft]);
        assert_eq!(asked(&app), Some(60 * 8 - 24));
        press(&mut app, &[KeyCode::BracketLeft]);
        assert_eq!(asked(&app), Some(60 * 8 - 24), "nothing before the first");
        assert_eq!(studio(&app).message.as_ref().unwrap().0, "No earlier highlight");
        // With the camera left alone only the match moves.
        app.world_mut().resource_mut::<ReplayStudio>().camera_follows = false;
        press(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(asked(&app), Some(400 * 8 - 24));
        let (cam, _) = pose(&mut app);
        assert_eq!((cam.focus.x, cam.focus.z), (20.0, -10.0));
    }

    #[test]
    fn a_click_on_a_mark_goes_there_and_not_where_the_track_was_hit() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let pips = with::<Pip>(&mut app);
        assert_eq!(pips.len(), 5);
        let third = pips.into_iter().find(|e| app.world().get::<Pip>(*e) == Some(&Pip(2))).unwrap();
        let mark = rect_of(app.world(), third).unwrap();
        click(&mut app, mark.center());
        let asked = |app: &App| app.world().resource::<ReplayPlaybackState>().seek_request;
        assert_eq!(asked(&app), Some(900 * 8 - 24));
        assert_eq!(studio(&app).message.as_ref().unwrap().0, "BARRAGE  15:00  Railway Artillery");
        let (cam, _) = pose(&mut app);
        assert_eq!((cam.focus.x, cam.focus.z), (5.0, 5.0));
        assert!(app.world().resource::<PlayerControlState>().ui_pointer_busy, "no click on the battlefield");

        let track = with::<StudioTrack>(&mut app)[0];
        let track = rect_of(app.world(), track).unwrap();
        click(&mut app, Vec2::new(track.min.x + track.width() * 0.5, track.center().y));
        let middle = asked(&app).unwrap();
        assert!(middle.abs_diff(TOTAL / 2) <= TOTAL / 500, "{middle}");
    }

    /// A real recording is searched as soon as it plays, and forgotten when it ends.
    #[test]
    fn a_replay_is_searched_while_it_plays() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let world = app.world().resource::<SimResource>().world.clone();
        app.world_mut().resource_mut::<ReplayPlaybackState>().total_ticks = 40;
        app.insert_resource(ReplaySnapshotCache { keyframes: vec![world] });
        app.update();
        assert!(studio(&app).recording.is_some());
        assert!(studio(&app).highlights.is_empty(), "the last match's are gone");
        for _ in 0..2000 {
            if studio(&app).scan.as_ref().unwrap().is_done() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(studio(&app).scan.as_ref().unwrap().progress(), 1.0);
        app.world_mut().resource_mut::<ReplayPlaybackState>().active = false;
        app.update();
        assert!(studio(&app).recording.is_none() && studio(&app).scan.is_none());
    }

    /// The button, the badge while it runs and after, and nothing left over from a studio that
    /// was closed or from the replay before.
    #[test]
    fn the_audit_runs_beside_the_match_and_its_badge_shows_the_verdict() {
        use poz2_sim::SimCommand;
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let mut world = app.world().resource::<SimResource>().world.clone();
        world.tick = 0;
        let hidden = *world.squads.iter().find(|(id, s)| s.team == 1 && !world.is_squad_visible_to_team(**id, 0)).expect("a squad in the fog").0;
        {
            let mut replay = app.world_mut().resource_mut::<ReplayPlaybackState>();
            replay.total_ticks = 40;
            replay.build = poz2_version::wire_version();
            replay.commands = vec![(4, 0, SimCommand::AttackSquad { squad_id: 999_999, target_id: hidden })];
        }
        app.insert_resource(ReplaySnapshotCache { keyframes: vec![world] });
        app.update();
        let badge = |app: &mut App| {
            let at = with::<VerdictBadge>(app)[0];
            rect_of(app.world(), at)?;
            let text = app.world().get::<Children>(at).unwrap()[0];
            Some((app.world().get::<Text>(text).unwrap().0.clone(), app.world().get::<BackgroundColor>(at).unwrap().0))
        };
        assert_eq!(badge(&mut app), None);
        let button = with::<StudioButton>(&mut app).into_iter().find(|e| app.world().get::<StudioButton>(*e) == Some(&StudioButton::FairPlay)).unwrap();
        let button = rect_of(app.world(), button).unwrap().center();
        let settle = |app: &mut App| {
            for _ in 0..4_000 {
                if !studio(app).audit.in_progress() {
                    break;
                }
                app.update();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            app.update();
        };
        click(&mut app, button);
        settle(&mut app);
        let (text, color) = badge(&mut app).expect("a verdict");
        assert_eq!((text.as_str(), color), ("Advisory: 1 finding", crate::fair_play_audit::verdict_color(FairPlayVerdict::Advisory)));
        assert_eq!(studio(&app).message.as_ref().unwrap().0, "Fair-play audit: Advisory: 1 finding");

        // Another replay: the verdict was about the last one.
        app.world_mut().resource_mut::<ReplayPlaybackState>().replay_name = "the next".into();
        app.update();
        assert!(matches!(studio(&app).audit, FairPlayAudit::Idle));
        assert_eq!(badge(&mut app), None);

        // Closed while it runs: nothing is there when the studio opens again.
        app.world_mut().resource_mut::<ReplayStudio>().asked.push(StudioButton::FairPlay);
        app.update();
        app.world_mut().resource_mut::<ObserverHud>().mode = ViewerMode::Player;
        app.world_mut().resource_mut::<ReplayStudio>().audit = FairPlayAudit::Asked;
        app.update();
        app.world_mut().resource_mut::<ObserverHud>().mode = ViewerMode::Replay;
        for _ in 0..20 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(studio(&app).audit, FairPlayAudit::Idle));

        // A live match has no such button.
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Spectator);
        app.world_mut().resource_mut::<ReplayStudio>().asked.push(StudioButton::FairPlay);
        app.update();
        assert!(matches!(studio(&app).audit, FairPlayAudit::Idle));
    }

    // ---- Free camera ----

    #[test]
    fn the_free_camera_stays_over_the_map_and_above_the_ground() {
        // A slope with a ridge across it.
        let height = |x: f32, z: f32| x * 0.2 + if z.abs() < 6.0 { 14.0 } else { 0.0 };
        let ground = Ground { half: Vec2::new(100.0, 80.0), height: &height };
        let start = Pose::of(&camera());
        let hands = [
            CamHand { pan: Vec2::new(1.0, 1.0), fast: true, ..default() },
            CamHand { pan: Vec2::new(-1.0, 0.0), turn: Vec2::new(40.0, -90.0), ..default() },
            CamHand { zoom: 3.0, spin: 1.0, ..default() },
            CamHand { zoom: -3.0, turn: Vec2::new(0.0, 120.0), ..default() },
            CamHand { drag: Vec2::new(300.0, -300.0), ..default() },
            CamHand { turn: Vec2::new(9.0, -400.0), spin: -1.0, ..default() },
        ];
        let mut free = FreeCam::new(start);
        for (i, hand) in hands.iter().cycle().take(hands.len() * 3).enumerate() {
            for _ in 0..200 {
                free.step(*hand, &ground, 1.0 / 60.0);
                let now = free.now;
                assert!(now.focus.x.abs() <= 98.0 && now.focus.z.abs() <= 78.0, "{i}: {now:?}");
                assert!((FREE_DISTANCE.0..=FREE_DISTANCE.1).contains(&now.distance), "{i}: {now:?}");
                assert!((FREE_PITCH.0..=FREE_PITCH.1).contains(&now.pitch), "{i}: {now:?}");
                assert!(now.eye().is_finite());
                let eye = now.eye();
                // Steeply under a cliff the pitch ends first.
                assert!(
                    eye.y >= ground.at(eye.x, eye.z) - 0.5 || now.pitch >= FREE_PITCH.1 - 1e-3,
                    "{i}: the eye {eye} is under the ground"
                );
            }
        }
    }

    #[test]
    fn it_glides_goes_low_and_turns_all_the_way_round() {
        let flat = |_: f32, _: f32| 0.0;
        let ground = Ground { half: Vec2::splat(100.0), height: &flat };
        let mut free = FreeCam::new(Pose::of(&camera()));
        free.step(CamHand::default(), &ground, 1.0 / 60.0);
        assert!(free.now.pitch > 0.6, "no jump on the first frame");
        for _ in 0..240 {
            free.step(CamHand { turn: Vec2::new(0.0, -20.0), zoom: 1.0, ..default() }, &ground, 1.0 / 60.0);
        }
        assert!(free.now.pitch < 0.31, "lower than the tactical camera goes: {}", free.now.pitch);
        assert!(free.now.distance < 3.5, "closer too: {}", free.now.distance);
        assert!(free.now.eye().y >= EYE_CLEARANCE_M - 0.01);
        let from = free.now.yaw;
        for _ in 0..400 {
            free.step(CamHand { spin: 1.0, ..default() }, &ground, 1.0 / 60.0);
        }
        assert!(free.now.yaw - from > TAU);
        let mut cam = camera();
        free.now.write(&mut cam);
        assert!(cam.yaw.abs() <= PI + 1e-4);
        // The same second at another frame rate ends in about the same place.
        let run = |fps: u32| {
            let mut free = FreeCam::new(Pose::of(&camera()));
            for _ in 0..fps {
                free.step(CamHand { pan: Vec2::Y, ..default() }, &ground, 1.0 / fps as f32);
            }
            free.now.focus
        };
        assert!(run(30).distance(run(144)) < 1.0, "{} {}", run(30), run(144));
    }

    const FREE: [KeyCode; 3] = [KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::KeyC];

    #[test]
    fn switching_it_off_puts_the_tactical_camera_back() {
        for mode in [ViewerMode::Replay, ViewerMode::Spectator] {
            let mut app = studio_app(1920.0, 1080.0, mode);
            let (before, _) = pose(&mut app);
            press(&mut app, &FREE);
            assert!(studio(&app).free_cam_on, "{mode:?}");
            keyboard(&mut app, &[KeyCode::KeyW], ButtonState::Pressed);
            for _ in 0..30 {
                std::thread::sleep(std::time::Duration::from_millis(3));
                app.update();
            }
            let (moved, _) = pose(&mut app);
            assert!(moved.focus.distance(before.focus) > 0.1 && moved.pitch < before.pitch, "{mode:?}: {moved:?}");
            keyboard(&mut app, &[KeyCode::KeyW], ButtonState::Released);
            press(&mut app, &FREE);
            let (after, at) = pose(&mut app);
            assert_eq!(after, before, "{mode:?}");
            assert_eq!(at, camera().compute_transform(), "{mode:?}");
        }
    }

    /// The keys do nothing for a player and stay there for whoever they belong to, and whoever
    /// becomes a player ("Resume Live") loses the free camera and sees the HUD at once.
    #[test]
    fn a_live_player_never_gets_any_of_it() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Player);
        let (before, _) = pose(&mut app);
        for keys in [&FREE[..], &[KeyCode::ControlLeft, KeyCode::KeyH], &[KeyCode::F12], &[KeyCode::BracketRight]] {
            keyboard(&mut app, keys, ButtonState::Pressed);
            app.update();
            let input = app.world().resource::<ButtonInput<KeyCode>>();
            assert!(input.just_pressed(*keys.last().unwrap()), "{keys:?} was taken from a player");
            keyboard(&mut app, keys, ButtonState::Released);
            app.update();
        }
        // Even if something else set the switches.
        {
            let mut studio = app.world_mut().resource_mut::<ReplayStudio>();
            studio.free_cam_on = true;
            studio.hud_hidden = true;
            studio.look_at = Some((50.0, 50.0));
            studio.asked = StudioButton::ALL.to_vec();
        }
        app.update();
        let capture = app.world().resource::<StudioCapture>();
        assert!(!capture.photo_asked && !capture.photo_now && capture.clip.is_none());
        assert!(!studio(&app).free_cam_on && !studio(&app).hud_hidden);
        assert_eq!(pose(&mut app).0, before);
        let panel = with::<StudioPanel>(&mut app)[0];
        assert!(rect_of(app.world(), panel).is_none(), "no panel for a player");

        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let (before, _) = pose(&mut app);
        press(&mut app, &FREE);
        press(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyH]);
        assert!(studio(&app).free_cam_on && studio(&app).hud_hidden);
        app.world_mut().resource_mut::<ObserverHud>().mode = ViewerMode::Player;
        app.update();
        assert!(!studio(&app).free_cam_on && !studio(&app).hud_hidden);
        assert_eq!(pose(&mut app).0, before);
        assert!(app.world().resource::<PutAway>().nodes.is_empty());
    }

    // ---- Hiding the HUD ----

    #[test]
    fn the_hud_goes_and_comes_back_as_it_was() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let spawn = |app: &mut App, v: Visibility| app.world_mut().spawn((Node::default(), v)).id();
        let plain = spawn(&mut app, Visibility::Inherited);
        let already = spawn(&mut app, Visibility::Hidden);
        let stubborn = spawn(&mut app, Visibility::Visible);
        app.world_mut().entity_mut(plain).add_child(stubborn);
        let mut gizmos = GizmoConfigStore::default();
        gizmos.insert(bevy::gizmos::config::GizmoConfig::default(), bevy::gizmos::config::DefaultGizmoConfigGroup);
        app.insert_resource(gizmos);
        let see = |app: &App, e: Entity| *app.world().get::<Visibility>(e).unwrap();
        let gizmos_on = |app: &App| {
            app.world().resource::<GizmoConfigStore>().config::<bevy::gizmos::config::DefaultGizmoConfigGroup>().0.enabled
        };
        let hide = [KeyCode::ControlLeft, KeyCode::KeyH];
        for restore in [&hide[..], &[KeyCode::Escape]] {
            press(&mut app, &hide);
            let panel = with::<StudioPanel>(&mut app)[0];
            for root in [plain, already, panel] {
                assert_eq!(see(&app, root), Visibility::Hidden);
            }
            assert_eq!(see(&app, stubborn), Visibility::Inherited, "it goes with its screen");
            assert!(!gizmos_on(&app));
            let hint = with::<StudioMessage>(&mut app)[0];
            assert!(rect_of(app.world(), hint).is_some(), "the way back is on screen");
            assert_eq!(studio(&app).message.as_ref().unwrap().0, HIDDEN_HINT);
            press(&mut app, restore);
            assert!(!studio(&app).hud_hidden);
            assert_eq!(see(&app, plain), Visibility::Inherited);
            assert_eq!(see(&app, already), Visibility::Hidden, "what was hidden stays hidden");
            assert_eq!(see(&app, stubborn), Visibility::Visible);
            assert!(gizmos_on(&app));
        }
        // A menu that opens is never invisible.
        press(&mut app, &hide);
        app.world_mut().resource_mut::<PauseMenuState>().open = true;
        app.update();
        assert!(!studio(&app).hud_hidden);
        assert_eq!(see(&app, plain), Visibility::Inherited);
    }

    /// With the renderer's own visibility pass and the parking of hidden screens: what is put
    /// away is not drawn, the studio's line of text is, and the pointer finds nothing.
    #[test]
    fn a_hidden_hud_is_not_drawn() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        app.init_asset::<Mesh>().init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>();
        app.add_plugins((bevy::camera::visibility::VisibilityPlugin, crate::ui_park::UiParkPlugin));
        app.update();
        let drawn = |app: &App, e: Entity| app.world().get::<InheritedVisibility>(e).unwrap().get();
        let panel = with::<StudioPanel>(&mut app)[0];
        let pip = with::<Pip>(&mut app)[0];
        assert!(drawn(&app, panel) && drawn(&app, pip));
        press(&mut app, &[KeyCode::ControlLeft, KeyCode::KeyH]);
        assert!(!drawn(&app, panel) && !drawn(&app, pip));
        let message = with::<StudioMessage>(&mut app)[0];
        assert!(drawn(&app, message));
        press(&mut app, &[KeyCode::Escape]);
        assert!(drawn(&app, panel) && drawn(&app, pip));
    }

    /// The studio's place among the client's own systems leads round in no circle.
    #[test]
    fn it_finds_its_place_in_the_frame() {
        let mut app = App::new();
        app.add_plugins((crate::observer_hud::ObserverHudPlugin, ReplayStudioPlugin));
        app.add_systems(
            Update,
            (
                crate::handle_lobby_ui_and_network,
                crate::sync_lobby_launch_and_chat,
                crate::handle_sim_controls,
                gui::handle_command_gui_clicks,
                handle_player_rts_input,
                crate::apply_replay_seek,
                crate::step_simulation,
                crate::drive_session_peer,
                crate::sync_replay_session,
                crate::camera::update_rts_camera,
                crate::apply_camera_zoom_ceiling,
                crate::apply_options_scroll_speed,
                crate::fog::update_fog_shroud,
            )
                .chain(),
        );
        app.world_mut().schedule_scope(Update, |world, schedule| schedule.initialize(world).unwrap());
    }

    // ---- Pictures ----

    #[test]
    fn pictures_go_to_the_ignored_folder_under_the_time_they_were_taken() {
        let at = |secs: u64, ms: u32| stamp(UNIX_EPOCH + std::time::Duration::new(secs, ms * 1_000_000));
        assert_eq!(at(0, 0), "19700101_000000-000");
        assert_eq!(at(951_782_399, 7), "20000228_235959-007");
        assert_eq!(at(951_782_400, 0), "20000229_000000-000");
        assert_eq!(at(1_798_209_012, 123), "20261225_143012-123");
        let ignored = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.gitignore")).unwrap();
        assert!(ignored.lines().any(|l| l == "/outputs/"));
        assert_eq!(StudioCapture::default().dir, Path::new("outputs/captures"));

        let dir = scratch("names");
        let first = unused(&dir, "poz2_x", "png");
        assert_eq!(file_name(&first), "poz2_x.png");
        std::fs::write(&first, "").unwrap();
        assert_eq!(file_name(&unused(&dir, "poz2_x", "png")), "poz2_x_2.png");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn picture() -> Image {
        use bevy::asset::RenderAssetUsages;
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let size = Extent3d { width: 5, height: 3, depth_or_array_layers: 1 };
        let format = TextureFormat::Rgba8UnormSrgb;
        Image::new_fill(size, TextureDimension::D2, &[200, 40, 10, 255], format, RenderAssetUsages::default())
    }

    /// Give every picture asked for to its observer, as the renderer does.
    fn develop(app: &mut App) -> usize {
        let shots = with::<Screenshot>(app);
        for shot in &shots {
            app.world_mut().trigger(ScreenshotCaptured { entity: *shot, image: picture() });
            app.world_mut().despawn(*shot);
        }
        shots.len()
    }

    /// Run frames until the studio says something that starts with `what`.
    fn wait_for(app: &mut App, what: &str) -> String {
        for _ in 0..1000 {
            app.update();
            develop(app);
            if let Some((said, _)) = studio(app).message.as_ref().filter(|m| m.0.starts_with(what)) {
                return said.clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never said {what:?}, but {:?}", studio(app).message);
    }

    #[test]
    fn a_snapshot_leaves_the_studio_out_and_names_its_file() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Replay);
        let dir = scratch("snapshot");
        app.world_mut().resource_mut::<StudioCapture>().dir = dir.join("captures");
        app.world_mut().resource_mut::<ReplayStudio>().asked.push(StudioButton::Snapshot);
        app.update();
        let panel = with::<StudioPanel>(&mut app)[0];
        assert_eq!(app.world().get::<Visibility>(panel), Some(&Visibility::Hidden));
        assert_eq!(develop(&mut app), 1);
        app.update();
        assert_eq!(app.world().get::<Visibility>(panel), Some(&Visibility::Inherited), "for that frame only");
        let said = wait_for(&mut app, "Saved ");
        let name = said.strip_prefix("Saved ").unwrap();
        assert!(name.starts_with("poz2_") && name.ends_with(".png"), "{name}");
        let bytes = std::fs::read(dir.join("captures").join(name)).unwrap();
        assert_eq!(&bytes[..4], &[137, 80, 78, 71]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_clip_is_a_folder_of_pictures_and_their_times() {
        let mut app = studio_app(1920.0, 1080.0, ViewerMode::Spectator);
        let dir = scratch("clip");
        app.world_mut().resource_mut::<StudioCapture>().dir = dir.clone();
        app.world_mut().resource_mut::<ReplayStudio>().asked.push(StudioButton::Clip);
        let mut taken = 0;
        while taken < 5 {
            app.update();
            taken += develop(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.world().resource::<StudioCapture>().clip.is_some());
        app.world_mut().resource_mut::<ReplayStudio>().asked.push(StudioButton::Clip);
        let said = wait_for(&mut app, "Clip saved");
        assert!(said.ends_with("(5 pictures)"), "{said}");
        let folder = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        assert!(file_name(&folder).starts_with("clip_"));
        for n in 1..=5 {
            assert!(folder.join(Clip::frame_name(n)).exists(), "picture {n}");
        }
        let list = std::fs::read_to_string(folder.join("clip.ffconcat")).unwrap();
        assert!(list.starts_with("ffconcat version 1.0\nfile frame_00001.png\nduration 0."), "{list}");
        assert!(std::fs::read_to_string(folder.join("make_video.txt")).unwrap().starts_with("ffmpeg "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Thirty a second whatever the frame rate, none while the disk is behind, and an end.
    #[test]
    fn a_clip_keeps_its_pace_and_its_limits() {
        let mut clip = Clip::new(PathBuf::new(), 10.0);
        let mut frames = 0;
        for i in 0..288 {
            if clip.take(10.0 + f64::from(i) / 144.0).is_some() {
                frames += 1;
                locked(&clip.log).in_flight = 0;
            }
        }
        assert!((58..=61).contains(&frames), "{frames} in two seconds");
        let slow = (0..20).filter(|i| clip.take(20.0 + f64::from(*i)).is_some()).count();
        assert_eq!(slow, CLIP_IN_FLIGHT as usize, "no more wait for the disk than that");
        assert!(!clip.full(10.0 + CLIP_MAX_SECS - 1.0) && clip.full(10.0 + CLIP_MAX_SECS));
        locked(&clip.log).bytes = CLIP_MAX_BYTES;
        assert!(clip.full(11.0));
        clip.stopped = Some(50.0);
        assert!(!clip.settled(51.0) && clip.settled(50.0 + CLIP_PATIENCE_SECS));
        let list = frame_list(&[(1, 0.0), (2, 0.05), (4, 0.1)]);
        let lines: Vec<&str> = list.lines().collect();
        assert_eq!(
            lines,
            [
                "ffconcat version 1.0",
                "file frame_00001.png",
                "duration 0.0500",
                "file frame_00002.png",
                "duration 0.0500",
                "file frame_00004.png",
                "duration 0.0333",
                "file frame_00004.png",
            ]
        );
    }

    // ---- Layout ----

    fn inside(outer: Rect, inner: Rect) -> bool {
        outer.contains(inner.min + 0.5) && outer.contains(inner.max - 0.5)
    }

    /// Below the replay bar, clear of the chips and of the caster's columns, every mark on the
    /// timeline and every caption whole.
    #[test]
    fn the_panel_fits_at_every_window_size() {
        for (w, h) in SIZES {
            for mode in [ViewerMode::Replay, ViewerMode::Spectator] {
                let name = format!("{w}x{h} {mode:?}");
                let mut app = studio_app(w, h, mode);
                app.add_systems(Update, gui::sync_battlefield_event_feed);
                spawn_screen(&mut app, |commands, icons| {
                    crate::spawn_hud(commands, icons);
                    gui::spawn_coh2_bottom_and_commander_hud(commands, icons, poz2_sim::Faction::Soviet);
                });
                app.world_mut().resource_mut::<ReplayStudio>().say(describe_highlight(&highlights()[0]));
                let mut report = crate::fair_play_audit::tests::report(FairPlayVerdict::Suspicious, 88, 99);
                report.players[0].name = "Obergefreiter Schmidt".into();
                report.warnings.push("recorded by a build of another day and place".into());
                app.world_mut().resource_mut::<ReplayStudio>().audit = FairPlayAudit::Done(Box::new(report));
                // The longest caption under the panel.
                let tipped = if mode == ViewerMode::Replay { StudioButton::FairPlay } else { StudioButton::FreeCam };
                let mut buttons = app.world_mut().query::<(&StudioButton, &mut Interaction)>();
                for (button, mut interaction) in buttons.iter_mut(app.world_mut()) {
                    if *button == tipped {
                        *interaction = Interaction::Hovered;
                    }
                }
                // The focus system would take the hover back at once.
                app.world_mut().run_system_cached(paint_studio).unwrap();
                app.world_mut().run_schedule(PostUpdate);

                let k = app.world().resource::<UiScale>().0;
                let panel_entity = with::<StudioPanel>(&mut app)[0];
                let panel = rect_of(app.world(), panel_entity).expect("the panel shows");
                assert!((panel.center().x - w / k * 0.5).abs() < 1.0, "{name}: centred");
                assert!(panel.max.y < h / k * 0.5, "{name}: it leaves the battlefield free: {panel:?}");
                let bar = with::<ReplayControlsBar>(&mut app)[0];
                let bar = rect_of(app.world(), bar);
                assert_eq!(bar.is_some(), mode == ViewerMode::Replay, "{name}");
                if let Some(bar) = bar {
                    assert!(!overlap(bar, panel), "{name}: {panel:?} on the replay bar {bar:?}");
                    assert!(panel.min.y - bar.max.y < 8.0, "{name}: right below it");
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{name}");
                assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{name}");

                let mut shown = Vec::new();
                for e in with::<StudioButton>(&mut app) {
                    let button = *app.world().get::<StudioButton>(e).unwrap();
                    let rect = rect_of(app.world(), e);
                    assert_eq!(rect.is_some(), mode == ViewerMode::Replay || !button.needs_timeline(), "{name}: {button:?}");
                    shown.extend(rect.map(|r| (button, r)));
                }
                for (i, (a, ra)) in shown.iter().enumerate() {
                    assert!(inside(panel, *ra), "{name}: {a:?} leaves the panel");
                    for (b, rb) in &shown[i + 1..] {
                        assert!(!overlap(*ra, *rb), "{name}: {a:?} on {b:?}");
                    }
                }
                let track = with::<StudioTrack>(&mut app)[0];
                let track = rect_of(app.world(), track);
                assert_eq!(track.is_some(), mode == ViewerMode::Replay, "{name}");
                if let Some(track) = track {
                    let list = highlights();
                    for e in with::<Pip>(&mut app) {
                        let h = &list[app.world().get::<Pip>(e).unwrap().0];
                        let pip = rect_of(app.world(), e).expect("a mark");
                        let want = track.min.x + track.width() * along(h.tick, TOTAL);
                        assert!((pip.center().x - want).abs() < 1.5, "{name}: {} at {}", h.label, pip.center().x);
                        assert!(pip.width() >= 4.0 && pip.min.x >= panel.min.x && pip.max.x <= panel.max.x, "{name}");
                    }
                }
                let tip = with::<StudioBox>(&mut app)
                    .into_iter()
                    .find(|e| app.world().get::<StudioBox>(*e) == Some(&StudioBox::Tip))
                    .unwrap();
                let tip = rect_of(app.world(), tip).expect("the tip shows");
                assert!(!overlap(tip, panel), "{name}: the tip hides the buttons");
                let message = with::<StudioMessage>(&mut app)[0];
                assert!(rect_of(app.world(), message).is_some(), "{name}");
            }
        }
    }

    #[test]
    fn a_mark_says_what_and_when() {
        let list = highlights();
        assert_eq!(describe_highlight(&list[1]), "TANK KILL  06:40  Panther destroyed by IS-2");
        let colors: Vec<Color> = HighlightKind::ALL.map(kind_color).to_vec();
        for (i, a) in colors.iter().enumerate() {
            assert!(colors[i + 1..].iter().all(|b| a != b), "every kind has a colour of its own");
        }
    }
}
