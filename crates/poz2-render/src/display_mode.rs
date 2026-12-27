//! Options → Display Mode at run time: the window's mode, the monitor it takes, and the
//! pointer held inside a full screen so its edges scroll the map.
//!
//! `bevy_winit` 0.15 ends the program when exclusive fullscreen names a monitor it cannot find,
//! or one that lists no video mode. So an exclusive mode is only ever asked for on a monitor
//! that is there now and has modes; without one the game goes borderless, which is safe with no
//! monitor at all.

use bevy::prelude::*;
use bevy::window::{
    CursorGrabMode, Monitor, MonitorSelection, PrimaryMonitor, PrimaryWindow, WindowMode, WindowPosition,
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
    /// It lists video modes to switch to.
    has_modes: bool,
}

/// The window mode for `choice`: exclusive on the window's own monitor, then the primary, then
/// any other that can do it.
fn window_mode(choice: DisplayMode, screens: &[Screen]) -> WindowMode {
    match choice {
        DisplayMode::Windowed => WindowMode::Windowed,
        DisplayMode::BorderlessFullscreen => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
        DisplayMode::Fullscreen => screens
            .iter()
            .filter(|s| s.has_modes)
            .max_by_key(|s| (s.under_window, s.primary, std::cmp::Reverse(s.entity)))
            .map_or(WindowMode::BorderlessFullscreen(MonitorSelection::Current), |s| {
                WindowMode::Fullscreen(MonitorSelection::Entity(s.entity))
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
    let (Some(options), Ok(mut window)) = (options, windows.get_single_mut()) else { return };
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
            has_modes: !m.video_modes.is_empty(),
        })
        .collect();
    let Some(change) = mode_change(*applied, choice, &screens) else { return };
    *applied = Some(choice);
    if let Some(mode) = change.filter(|mode| window.mode != *mode) {
        window.mode = mode;
    }
}

/// How the pointer is held. On a full screen with another monitor beside it the pointer runs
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
pub(crate) fn hold_cursor_in_fullscreen(
    lobby: Option<Res<LobbyState>>,
    pause: Option<Res<PauseMenuState>>,
    all: Query<(), With<Window>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let Ok(mut window) = windows.get_single_mut() else { return };
    let playing = lobby.is_some_and(|l| !l.open) && pause.is_none_or(|p| !p.open);
    let grab = cursor_grab(window.mode, window.focused, playing, all.iter().len());
    if window.cursor_options.grab_mode != grab {
        window.cursor_options.grab_mode = grab;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_scale::{HudScale, sync_responsive_ui_scale, ui_scale_for};
    use bevy::window::{VideoMode, WindowResolution};

    fn screen(n: u32, primary: bool, under_window: bool, has_modes: bool) -> Screen {
        Screen { entity: Entity::from_raw(n), primary, under_window, has_modes }
    }

    fn exclusive(n: u32) -> WindowMode {
        WindowMode::Fullscreen(MonitorSelection::Entity(Entity::from_raw(n)))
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
        assert_eq!(full(&[left, Screen { has_modes: false, ..right }]), exclusive(1), "never one without a video mode");
        assert_eq!(full(&[Screen { has_modes: false, ..right }]), BORDERLESS);
        assert_eq!(full(&[]), BORDERLESS, "no monitor: nothing that could panic");
        assert_eq!(window_mode(DisplayMode::Windowed, &[left]), WindowMode::Windowed);
        assert_eq!(window_mode(DisplayMode::BorderlessFullscreen, &[]), BORDERLESS);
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
            video_modes: vec![VideoMode { physical_size: size, bit_depth: 32, refresh_rate_millihertz: 60_000 }],
        };
        let (small, large) = (UVec2::new(1920, 1080), UVec2::new(3840, 2160));
        app.world_mut().spawn((monitor(0, small), PrimaryMonitor));
        let second = app.world_mut().spawn(monitor(1920, large)).id();
        let window = app
            .world_mut()
            .spawn((
                Window {
                    resolution: WindowResolution::new(1440.0, 900.0),
                    position: WindowPosition::At(IVec2::new(2500, 300)),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.update();
        let state = |app: &App| {
            let w = app.world().get::<Window>(window).unwrap();
            (w.mode, w.cursor_options.grab_mode, app.world().resource::<UiScale>().0)
        };
        let scale = |w: f32, h: f32| ui_scale_for(Vec2::new(w, h), HudScale::Auto, true);
        assert_eq!(state(&app), (WindowMode::Windowed, CursorGrabMode::None, scale(1440.0, 900.0)));

        // The option changes; the system gives the window its new size with the mode.
        app.world_mut().resource_mut::<GameOptions>().display_mode = DisplayMode::Fullscreen;
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(3840.0, 2160.0);
        app.update();
        let want = WindowMode::Fullscreen(MonitorSelection::Entity(second));
        assert_eq!(state(&app), (want, CursorGrabMode::Confined, scale(3840.0, 2160.0)));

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
