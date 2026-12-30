//! Options → Display Mode at run time: the window's mode, the monitor it takes, and the
//! pointer held inside a full screen so its edges scroll the map.
//!
//! An exclusive mode is only ever asked for on a monitor that is there now and has modes, and
//! it is the best of them, whatever the desktop is set to; without one the game goes borderless,
//! which is safe with no monitor at all. (Bevy up to 0.15 ended the program over a monitor it
//! could not find.)

use bevy::prelude::*;
use bevy::window::{
    CursorGrabMode, CursorOptions, Monitor, MonitorSelection, PrimaryMonitor, PrimaryWindow, VideoMode, VideoModeSelection,
    WindowMode, WindowPosition,
};

use crate::gui::PauseMenuState;
use crate::lobby::{DisplayMode, GameOptions, LobbyState};

/// A monitor as far as the choice of one goes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Screen {
    entity: Entity,
    primary: bool,
    /// The middle of the window is on it.
    under_window: bool,
    /// The best of the video modes it lists to switch to, if any.
    best: Option<VideoMode>,
}

/// The widest, then the highest, then the fastest of `modes`: the first of several alike.
fn best_mode(modes: &[VideoMode]) -> Option<VideoMode> {
    let rank = |m: &VideoMode| (m.physical_size.x, m.physical_size.y, m.refresh_rate_millihertz);
    modes.iter().copied().rev().max_by_key(rank)
}

/// The window mode for `choice`: exclusive on the window's own monitor, then the primary, then
/// any other that can do it.
fn window_mode(choice: DisplayMode, screens: &[Screen]) -> WindowMode {
    match choice {
        DisplayMode::Windowed => WindowMode::Windowed,
        DisplayMode::BorderlessFullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
        DisplayMode::Fullscreen => screens
            .iter()
            .filter_map(|s| Some((s, s.best?)))
            .max_by_key(|(s, _)| (s.under_window, s.primary, std::cmp::Reverse(s.entity)))
            .map_or(WindowMode::BorderlessFullscreen(MonitorSelection::Current), |(s, best)| {
                WindowMode::Fullscreen(MonitorSelection::Entity(s.entity), VideoModeSelection::Specific(best))
            }),
    }
}

/// What to do about `choice` when the window stands in `applied` (`None`: as it was opened, see
/// [`DisplayMode::startup_window_mode`]). `Some(None)`: it is so already. `None`: wait, the
/// monitors are not known yet.
fn mode_change(applied: Option<DisplayMode>, choice: DisplayMode, screens: &[Screen]) -> Option<Option<WindowMode>> {
    match applied {
        Some(now) if now == choice => Some(None),
        None if choice != DisplayMode::Fullscreen => Some(None),
        None if screens.is_empty() => None,
        _ => Some(Some(window_mode(choice, screens))),
    }
}

/// Whether the window's middle lies on a monitor at `at`, `size` (physical px).
fn holds(position: WindowPosition, window: UVec2, at: IVec2, size: UVec2) -> bool {
    let WindowPosition::At(corner) = position else { return false };
    let middle = corner + window.as_ivec2() / 2;
    middle.cmpge(at).all() && middle.cmplt(at + size.as_ivec2()).all()
}

/// Put the primary window in Options → Display Mode whenever that changes, and only then:
/// another option must not make a full screen blink.
pub(crate) fn apply_display_mode(
    options: Option<Res<GameOptions>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    monitors: Query<(Entity, &Monitor, Has<PrimaryMonitor>)>,
    mut applied: Local<Option<DisplayMode>>,
) {
    let (Some(options), Ok(mut window)) = (options, windows.single_mut()) else { return };
    let choice = options.display_mode;
    if *applied == Some(choice) {
        return;
    }
    let size = window.resolution.physical_size();
    let screens: Vec<Screen> = monitors
        .iter()
        .map(|(entity, m, primary)| Screen {
            entity,
            primary,
            under_window: holds(window.position, size, m.physical_position, m.physical_size()),
            best: best_mode(&m.video_modes),
        })
        .collect();
    let Some(change) = mode_change(*applied, choice, &screens) else { return };
    *applied = Some(choice);
    if let Some(mode) = change.filter(|mode| window.mode != *mode) {
        window.mode = mode;
    }
}

/// Frames a window keeps its size and mode before the pointer is held in it again. A hold
/// asked for while the system is still switching the screen is refused, or takes the old size.
const SETTLE_FRAMES: u32 = 12;

/// How the pointer is held, never [`CursorGrabMode::Locked`]: a pointer pinned to one spot
/// plays no strategy game. On a full screen with another monitor beside it the pointer runs
/// off the edge that should scroll the map, so a match holds it. Not in the menus, not once the
/// player has gone to another program, and not while a second window of the game (the tactical
/// map) is there to be reached.
fn cursor_grab(mode: WindowMode, focused: bool, playing: bool, windows: usize) -> CursorGrabMode {
    // Where the system cannot confine a pointer, winit would pin it to one spot instead.
    let can = !cfg!(target_os = "macos");
    if can && mode != WindowMode::Windowed && focused && playing && windows == 1 {
        CursorGrabMode::Confined
    } else {
        CursorGrabMode::None
    }
}

/// Hold or let go of the pointer as [`cursor_grab`] says.
///
/// On Windows not through the window: winit holds a hidden pointer on the one pixel in the
/// middle of it, and the game hides the system's pointer to draw the retail one. That was the
/// mouse stuck in the middle of a full screen. [`clip_pointer`] fences it in there instead.
pub(crate) fn hold_cursor_in_fullscreen(
    lobby: Option<Res<LobbyState>>,
    pause: Option<Res<PauseMenuState>>,
    all: Query<(), With<Window>>,
    mut windows: Query<(&Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut settling: Local<(Option<(WindowMode, UVec2)>, u32)>,
    mut fenced: Local<bool>,
) {
    let Ok((window, mut options)) = windows.single_mut() else { return };
    let now = (window.mode, window.resolution.physical_size());
    let (seen, frames) = &mut *settling;
    if seen.replace(now) == Some(now) {
        *frames = frames.saturating_add(1);
    } else {
        *frames = 0;
    }
    let playing = lobby.is_some_and(|l| !l.open) && pause.is_none_or(|p| !p.open);
    let mut grab = cursor_grab(window.mode, window.focused, playing, all.iter().len());
    if *frames < SETTLE_FRAMES {
        grab = CursorGrabMode::None;
    }
    if cfg!(windows) {
        let fence = grab == CursorGrabMode::Confined;
        if fence || *fenced {
            clip_pointer(fence);
        }
        *fenced = fence;
        grab = CursorGrabMode::None;
    }
    if options.grab_mode != grab {
        options.grab_mode = grab;
    }
}

/// Fence the pointer into the game's window, or take the fence down. Called every frame it
/// stands: the system drops it when another program comes to the front, and winit when the
/// pointer enters the window.
#[cfg(windows)]
fn clip_pointer(fence: bool) {
    use core::ffi::c_void;
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetClientRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
        fn MapWindowPoints(from: *mut c_void, to: *mut c_void, points: *mut Rect, count: u32) -> i32;
        fn GetClipCursor(rect: *mut Rect) -> i32;
        fn ClipCursor(rect: *const Rect) -> i32;
    }
    // SAFETY: plain calls on this thread; every pointer is null where that is allowed or a
    // `Rect` that outlives the call. A `RECT` is two `POINT`s, as `MapWindowPoints` documents.
    unsafe {
        if !fence {
            ClipCursor(std::ptr::null());
            return;
        }
        // The caller checked that the game has the focus.
        let window = GetForegroundWindow();
        let (mut area, mut now) = (Rect::default(), Rect::default());
        if window.is_null() || GetClientRect(window, &mut area) == 0 {
            return;
        }
        MapWindowPoints(window, std::ptr::null_mut(), &mut area, 2);
        // Setting it again each frame would flood the window with mouse moves.
        if area.right > area.left && area.bottom > area.top && (GetClipCursor(&mut now) == 0 || now != area) {
            ClipCursor(&area);
        }
    }
}

#[cfg(not(windows))]
fn clip_pointer(_: bool) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_scale::{HudScale, sync_responsive_ui_scale, ui_scale_for};
    use bevy::window::WindowResolution;

    const FULL_HD: VideoMode =
        VideoMode { physical_size: UVec2::new(1920, 1080), bit_depth: 32, refresh_rate_millihertz: 60_000 };

    fn screen(n: u32, primary: bool, under_window: bool, has_modes: bool) -> Screen {
        Screen { entity: Entity::from_raw_u32(n).unwrap(), primary, under_window, best: has_modes.then_some(FULL_HD) }
    }

    fn exclusive(n: u32) -> WindowMode {
        WindowMode::Fullscreen(MonitorSelection::Entity(Entity::from_raw_u32(n).unwrap()), VideoModeSelection::Specific(FULL_HD))
    }

    const BORDERLESS: WindowMode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);

    #[test]
    fn exclusive_fullscreen_takes_a_monitor_that_is_there_or_goes_borderless() {
        let full = |screens: &[Screen]| window_mode(DisplayMode::Fullscreen, screens);
        let (left, right) = (screen(1, true, false, true), screen(2, false, true, true));
        assert_eq!(full(&[left, right]), exclusive(2), "the one the window is on");
        let away = Screen { under_window: false, ..right };
        assert_eq!(full(&[away, left]), exclusive(1), "or the primary");
        assert_eq!(full(&[away]), exclusive(2), "or whatever there is");
        assert_eq!(full(&[left, Screen { best: None, ..right }]), exclusive(1), "never one without a video mode");
        assert_eq!(full(&[Screen { best: None, ..right }]), BORDERLESS);
        assert_eq!(full(&[]), BORDERLESS, "no monitor: nothing that could panic");
        assert_eq!(window_mode(DisplayMode::Windowed, &[left]), WindowMode::Windowed);
        assert_eq!(window_mode(DisplayMode::BorderlessFullscreen, &[]), BORDERLESS);
    }

    #[test]
    fn exclusive_fullscreen_is_the_largest_and_fastest_picture_of_the_monitor() {
        let mode = |x, y, refresh_rate_millihertz, bit_depth| VideoMode {
            physical_size: UVec2::new(x, y),
            bit_depth,
            refresh_rate_millihertz,
        };
        let best = mode(2560, 1440, 144_000, 32);
        let modes = [FULL_HD, mode(2560, 1440, 60_000, 32), best, mode(2560, 1440, 144_000, 24), mode(1920, 1440, 240_000, 32)];
        assert_eq!(best_mode(&modes), Some(best));
        assert_eq!(best_mode(&[]), None);
    }

    #[test]
    fn a_mode_is_set_once_and_exclusive_waits_for_the_monitors() {
        use DisplayMode::{BorderlessFullscreen as B, Fullscreen as F, Windowed as W};
        let one = [screen(1, true, true, true)];
        assert_eq!(mode_change(None, W, &one), Some(None), "opened that way");
        assert_eq!(mode_change(None, B, &one), Some(None), "opened that way");
        assert_eq!(mode_change(None, F, &[]), None, "monitors not found yet");
        assert_eq!(mode_change(None, F, &one), Some(Some(exclusive(1))));
        for (now, next, mode) in [(W, B, BORDERLESS), (B, F, exclusive(1)), (F, W, WindowMode::Windowed), (W, F, exclusive(1))] {
            assert_eq!(mode_change(Some(now), next, &one), Some(Some(mode)), "{now:?} to {next:?}");
            assert_eq!(mode_change(Some(next), next, &one), Some(None));
        }
        assert_eq!(mode_change(Some(W), F, &[]), Some(Some(BORDERLESS)), "the monitors are gone");
    }

    #[test]
    fn the_window_is_on_the_monitor_its_middle_is_on() {
        let at = |x: i32, y: i32| WindowPosition::At(IVec2::new(x, y));
        let (window, full_hd) = (UVec2::new(1000, 800), UVec2::new(1920, 1080));
        let right = IVec2::new(1920, 0);
        assert!(holds(at(100, 100), window, IVec2::ZERO, full_hd));
        assert!(!holds(at(100, 100), window, right, full_hd));
        // Most of it hangs over to the right.
        assert!(holds(at(1500, 100), window, right, full_hd) && !holds(at(1500, 100), window, IVec2::ZERO, full_hd));
        // A monitor to the left of the primary has negative places.
        assert!(holds(at(-1800, 50), window, IVec2::new(-1920, 0), full_hd));
        assert!(!holds(WindowPosition::Automatic, window, IVec2::ZERO, full_hd), "unknown under Wayland");
    }

    #[test]
    fn the_pointer_is_held_only_in_a_match_on_a_full_screen() {
        let held = CursorGrabMode::Confined;
        for mode in [BORDERLESS, exclusive(1)] {
            assert_eq!(cursor_grab(mode, true, true, 1), held);
            assert_eq!(cursor_grab(mode, false, true, 1), CursorGrabMode::None, "gone to another program");
            assert_eq!(cursor_grab(mode, true, false, 1), CursorGrabMode::None, "in a menu");
            assert_eq!(cursor_grab(mode, true, true, 2), CursorGrabMode::None, "the tactical map has its own window");
        }
        assert_eq!(cursor_grab(WindowMode::Windowed, true, true, 1), CursorGrabMode::None);
        for mode in [WindowMode::Windowed, BORDERLESS, exclusive(1)] {
            for bits in 0..8u32 {
                let grab = cursor_grab(mode, bits & 1 != 0, bits & 2 != 0, if bits & 4 != 0 { 2 } else { 1 });
                assert_ne!(grab, CursorGrabMode::Locked);
            }
        }
    }

    /// The real systems, from a window on the second monitor to exclusive fullscreen and back.
    #[test]
    fn the_window_pointer_and_hud_follow_the_option_in_the_same_frame() {
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = false;
        let mut app = App::new();
        app.insert_resource(GameOptions::default())
            .insert_resource(lobby)
            .init_resource::<UiScale>()
            .add_systems(Update, (apply_display_mode, hold_cursor_in_fullscreen, sync_responsive_ui_scale).chain());
        let monitor = |x: i32, size: UVec2| Monitor {
            name: None,
            physical_width: size.x,
            physical_height: size.y,
            physical_position: IVec2::new(x, 0),
            refresh_rate_millihertz: None,
            scale_factor: 1.0,
            video_modes: vec![VideoMode { physical_size: size, ..FULL_HD }],
        };
        let (small, large) = (UVec2::new(1920, 1080), UVec2::new(3840, 2160));
        app.world_mut().spawn((monitor(0, small), PrimaryMonitor));
        let second = app.world_mut().spawn(monitor(1920, large)).id();
        let window = app
            .world_mut()
            .spawn((
                Window {
                    resolution: WindowResolution::new(1440, 900),
                    position: WindowPosition::At(IVec2::new(2500, 300)),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.update();
        let state = |app: &App| {
            let w = app.world().get::<Window>(window).unwrap();
            (w.mode, app.world().get::<CursorOptions>(window).unwrap().grab_mode, app.world().resource::<UiScale>().0)
        };
        let scale = |w: f32, h: f32| ui_scale_for(Vec2::new(w, h), HudScale::Auto, true);
        assert_eq!(state(&app), (WindowMode::Windowed, CursorGrabMode::None, scale(1440.0, 900.0)));

        // The option changes; the system gives the window its new size with the mode.
        app.world_mut().resource_mut::<GameOptions>().display_mode = DisplayMode::Fullscreen;
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(3840.0, 2160.0);
        app.update();
        let want = WindowMode::Fullscreen(
            MonitorSelection::Entity(second),
            VideoModeSelection::Specific(VideoMode { physical_size: large, ..FULL_HD }),
        );
        assert_eq!(state(&app), (want, CursorGrabMode::None, scale(3840.0, 2160.0)), "not while the screen switches");
        for _ in 0..SETTLE_FRAMES {
            app.update();
        }
        let held = if cfg!(windows) { CursorGrabMode::None } else { CursorGrabMode::Confined };
        assert_eq!(state(&app), (want, held, scale(3840.0, 2160.0)));

        // Another option leaves the mode alone, even with the monitor list in flux.
        app.world_mut().entity_mut(second).despawn();
        app.world_mut().resource_mut::<GameOptions>().master_volume = 0.3;
        app.update();
        assert_eq!(state(&app).0, want);

        app.world_mut().resource_mut::<GameOptions>().display_mode = DisplayMode::Windowed;
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(1440.0, 900.0);
        app.update();
        assert_eq!(state(&app), (WindowMode::Windowed, CursorGrabMode::None, scale(1440.0, 900.0)));
    }
}
