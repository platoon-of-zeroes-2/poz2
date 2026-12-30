use crate::ui_button::Interaction;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use poz2_sim::{BuildingKind, PlayerId, SimWorld};

/// Vertical field of view of the RTS camera (degrees).
pub const CAMERA_VFOV_DEG: f32 = 45.0;
/// The picture shape retail's lens angle is measured on. `data/camera.lua` calls
/// `FieldOfView = 59` "how wide the view is": the width of a 4:3 picture, which is 46°
/// high. Wider screens keep the height and see more to the sides.
const RETAIL_LENS_ASPECT: f32 = 4.0 / 3.0;
/// Camera distance when a match starts and after `Home`: retail's `DefaultHeight` of 38 m
/// through our lens ([`retail_eye_distance`]).
pub const DEFAULT_CAMERA_DISTANCE: f32 = 38.94;
/// Closest wheel zoom. The eye stays 12 m above the ground ([`settle_camera_focus`]),
/// which on flat ground at the default pitch is about this distance.
pub const MIN_CAMERA_DISTANCE: f32 = 20.0;
/// Farthest wheel zoom, with "Max Zoom Out" on Free.
pub const MAX_CAMERA_DISTANCE: f32 = 92.0;
/// Pitch after `Home` or a Backspace tilt reset: retail's `DefaultDeclination` of 40°.
pub const DEFAULT_CAMERA_PITCH: f32 = 40.0 * std::f32::consts::PI / 180.0;
/// How flat and how steep `Alt` + mouse tilts the camera. Steep is retail's `DeclAbove`
/// (80°). Retail goes down to 1°, which would look past the edge of the map.
const CAMERA_PITCH_RANGE: (f32, f32) = (0.55, 80.0 * std::f32::consts::PI / 180.0);

/// Retail's lens as a vertical angle (degrees).
pub fn retail_vertical_fov_deg() -> f32 {
    let half_width = (poz2_sim::RETAIL_CAMERA_FOV_DEG.to_radians() * 0.5).tan();
    2.0 * (half_width / RETAIL_LENS_ASPECT).atan().to_degrees()
}

/// The eye distance at which our lens frames what retail's frames from `retail_m`.
pub fn retail_eye_distance(retail_m: f32) -> f32 {
    let half = |deg: f32| (deg.to_radians() * 0.5).tan();
    retail_m * half(retail_vertical_fov_deg()) / half(CAMERA_VFOV_DEG)
}

/// Keyboard and screen-edge pan speed (m/s). It eases off zoomed in, as in retail, so the
/// ground crosses the screen at the same rate.
fn camera_pan_speed(distance: f32) -> f32 {
    if distance < DEFAULT_CAMERA_DISTANCE {
        55.0 * distance / DEFAULT_CAMERA_DISTANCE
    } else {
        (distance * 0.95).clamp(55.0, 260.0)
    }
}

/// `Q` / `E` turn rate in radians per second.
pub const CAMERA_ROTATE_SPEED: f32 = 1.6;
/// While a unit or building is selected, `Q` / `E` are also command-card hotkeys. A tap
/// shorter than this never turns the camera; holding past it does. `Alt` skips the wait.
pub const CAMERA_ROTATE_HOLD_SECS: f32 = 0.12;

#[derive(Component)]
pub struct RtsCamera {
    pub focus: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub bounds_half_x: f32,
    pub bounds_half_z: f32,
    pub base_elevation: f32,
}

fn view_direction(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
}

impl RtsCamera {
    pub fn compute_transform(&self) -> Transform {
        let eye = self.focus + view_direction(self.yaw, self.pitch) * self.distance;
        Transform::from_translation(eye).looking_at(self.focus, Vec3::Y)
    }
}

/// Yaw a match opens on.
///
/// With `face_battlefield` the camera stands behind the local HQ at `(hq_x, hq_z)` and
/// looks at the map centre `(0, 0)`: your base is at your back and the front is
/// straight ahead. Otherwise, and when the HQ sits on the centre itself, it is the
/// fixed north yaw `0.0`. The result is in `-PI..=PI`.
///
/// The camera's ground-plane forward is `(-sin yaw, -cos yaw)`, so the yaw that points
/// it along `(-hq_x, -hq_z)` is `atan2(hq_x, hq_z)`.
pub fn starting_camera_yaw(hq_x: f32, hq_z: f32, face_battlefield: bool) -> f32 {
    if !face_battlefield || !hq_x.is_finite() || !hq_z.is_finite() {
        return 0.0;
    }
    if hq_x * hq_x + hq_z * hq_z < 1.0 {
        return 0.0;
    }
    hq_x.atan2(hq_z)
}

/// Yaw change for one frame of `Q` / `E`.
///
/// `direction` is `+1.0` for rotate left (`Q`), `-1.0` for rotate right (`E`), `0.0`
/// when neither is held. `held_secs` is how long the key has been down, this frame
/// included. With nothing selected, or with `Alt` held, the camera turns at once; with
/// a unit or building selected it waits [`CAMERA_ROTATE_HOLD_SECS`] so a quick tap stays
/// a command-card hotkey.
pub fn camera_rotate_delta(
    direction: f32,
    held_secs: f32,
    selection_active: bool,
    alt_held: bool,
    dt: f32,
) -> f32 {
    if direction == 0.0 || !dt.is_finite() || dt <= 0.0 {
        return 0.0;
    }
    if selection_active && !alt_held && held_secs < CAMERA_ROTATE_HOLD_SECS {
        return 0.0;
    }
    direction.signum() * CAMERA_ROTATE_SPEED * dt
}

/// Ground position of `player`'s HQ, else the first building of their team.
/// `(right, forward)` the held camera-pan keys ask for, each in `-1..=1`.
///
/// Reads [`crate::keybinds::KeyAction::CameraPanUp`] and friends, so the WASD Camera
/// preset pans with `W` / `A` / `S` / `D`. Without a [`KeybindConfig`] the arrow keys
/// pan. `arrows_scrub` (a replay is playing) keeps Left / Right arrows for the timeline.
///
/// [`KeybindConfig`]: crate::keybinds::KeybindConfig
pub fn keyboard_pan_axes(
    keybinds: Option<&crate::keybinds::KeybindConfig>,
    keys: &ButtonInput<KeyCode>,
    arrows_scrub: bool,
) -> (f32, f32) {
    use crate::keybinds::KeyAction;
    let held = |action: KeyAction, fallback: KeyCode| -> bool {
        match keybinds {
            Some(kb) => kb.pan_held(action, keys),
            None => keys.pressed(fallback),
        }
    };
    let scrub_blocks = |action: KeyAction, fallback: KeyCode| -> bool {
        arrows_scrub
            && keybinds
                .and_then(|kb| kb.bindings.get(&action))
                .is_none_or(|chord| {
                    crate::keybinds::key_to_code(&chord.key) == Some(fallback)
                })
    };
    let mut forward = 0.0;
    let mut right = 0.0;
    if held(KeyAction::CameraPanUp, KeyCode::ArrowUp) {
        forward += 1.0;
    }
    if held(KeyAction::CameraPanDown, KeyCode::ArrowDown) {
        forward -= 1.0;
    }
    if held(KeyAction::CameraPanRight, KeyCode::ArrowRight)
        && !scrub_blocks(KeyAction::CameraPanRight, KeyCode::ArrowRight)
    {
        right += 1.0;
    }
    if held(KeyAction::CameraPanLeft, KeyCode::ArrowLeft)
        && !scrub_blocks(KeyAction::CameraPanLeft, KeyCode::ArrowLeft)
    {
        right -= 1.0;
    }
    (right, forward)
}

pub fn local_hq_position(world: &SimWorld, player: PlayerId) -> Option<(f32, f32)> {
    let team = world.players.get(player as usize).map(|p| p.team);
    world
        .buildings
        .iter()
        .find(|b| b.owner == player && b.kind == BuildingKind::Hq)
        .or_else(|| team.and_then(|team| world.buildings.iter().find(|b| b.team == team)))
        .map(|b| (b.x, b.z))
}

/// Centre of the enemy HQs of `player` (every HQ on another team), if any stand.
pub fn enemy_hq_centroid(world: &SimWorld, player: PlayerId) -> Option<(f32, f32)> {
    let team = world.players.get(player as usize).map(|p| p.team)?;
    let (mut sx, mut sz, mut n) = (0.0f32, 0.0f32, 0u32);
    for b in world.buildings.iter().filter(|b| b.kind == BuildingKind::Hq && b.team != team) {
        sx += b.x;
        sz += b.z;
        n += 1;
    }
    (n > 0).then_some((sx / n as f32, sz / n as f32))
}

/// Opening yaw of a match for the local `player`, from this client's own camera
/// preference: Face Battlefield stands behind the local HQ looking toward the enemy
/// HQs (the map centre when none is known); Classic is fixed north (`0.0`).
pub fn opening_camera_yaw(world: &SimWorld, player: PlayerId, face_battlefield: bool) -> f32 {
    let Some((hq_x, hq_z)) = local_hq_position(world, player) else {
        return 0.0;
    };
    if !face_battlefield {
        return 0.0;
    }
    match enemy_hq_centroid(world, player) {
        Some((ex, ez)) if (ex - hq_x).powi(2) + (ez - hq_z).powi(2) > 1.0 => {
            // Forward is (-sin yaw, -cos yaw); point it along (ex - hq_x, ez - hq_z).
            wrap_yaw((hq_x - ex).atan2(hq_z - ez))
        }
        _ => starting_camera_yaw(hq_x, hq_z, true),
    }
}

/// This client's camera preference: the Options menu's `face_battlefield_camera`
/// (client-local, never sent to the sim), else the lobby profile's camera button,
/// else Face Battlefield.
pub fn camera_faces_battlefield(
    options: Option<&crate::lobby::GameOptions>,
    lobby: Option<&crate::lobby::LobbyState>,
) -> bool {
    options
        .map(|o| o.face_battlefield_camera)
        .or_else(|| lobby.map(|l| l.camera_face_battlefield()))
        .unwrap_or(true)
}

/// How close to the window's edge (logical px) the pointer scrolls the map.
const EDGE_PAN_PX: f32 = 18.0;
/// The same over a HUD panel: only the outermost pixels, so a panel that touches the edge of
/// the screen does not stop the scrolling and its buttons do not start it.
const EDGE_PAN_OVER_HUD_PX: f32 = 3.0;

/// `(right, forward)`, each -1, 0 or 1: where a pointer at `at` in a window of `size` (both in
/// logical px, so the band is as wide on a scaled display) scrolls the map.
pub(crate) fn edge_pan_axes(at: Vec2, size: Vec2, over_hud: bool) -> (f32, f32) {
    if at.cmplt(Vec2::ZERO).any() || at.cmpgt(size).any() {
        return (0.0, 0.0);
    }
    let band = if over_hud { EDGE_PAN_OVER_HUD_PX } else { EDGE_PAN_PX };
    // The last pixel of a 1920 px window is 1919: count from its far side.
    let toward = |p: f32, len: f32| {
        if p <= band {
            -1.0
        } else if p >= len - 1.0 - band {
            1.0
        } else {
            0.0
        }
    };
    (toward(at.x, size.x), -toward(at.y, size.y))
}

/// The screen-edge scrolling of this frame. None while the camera is dragged on a map, nor
/// while a button is held on the HUD.
pub(crate) fn edge_pan(
    window: &Window,
    ctrl: Option<&crate::input::PlayerControlState>,
    mouse: &ButtonInput<MouseButton>,
) -> (f32, f32) {
    let over_hud = ctrl.is_some_and(|c| c.ui_pointer_busy);
    let dragging = ctrl.is_some_and(|c| c.map_pan.is_some())
        || mouse.pressed(MouseButton::Middle)
        || (over_hud && mouse.any_pressed([MouseButton::Left, MouseButton::Right]));
    match window.cursor_position() {
        Some(at) if !dragging => edge_pan_axes(at, Vec2::new(window.width(), window.height()), over_hud),
        _ => (0.0, 0.0),
    }
}

/// How fast the camera closes in on the point held on a map (per second).
const MAP_PAN_RATE: f32 = 16.0;

/// One frame of the camera following the point `to` held on the minimap or a tactical map. A
/// pixel there is a metre or two of ground: set outright, every pixel of a drag was a jolt.
/// Never past the point, however long the frame.
pub(crate) fn follow_map_pan(focus: Vec3, to: (f32, f32), dt: f32) -> Vec3 {
    let by = 1.0 - (-dt.max(0.0) * MAP_PAN_RATE).exp();
    Vec3::new(focus.x + (to.0 - focus.x) * by, focus.y, focus.z + (to.1 - focus.z) * by)
}

/// What the camera remembers between frames: the match whose opening shot it has
/// applied, the yaw `Home` returns to, and how long `Q` / `E` have been held.
#[derive(Default)]
pub struct CameraRuntime {
    /// `(seed, local player, map name)` of the match the opening shot was set for.
    match_key: Option<(u64, PlayerId, String)>,
    /// Sim tick seen last frame. A smaller tick on the same key is a restart.
    last_tick: u64,
    /// Opening yaw of the current match. `Home` and a double Backspace return here.
    home_yaw: f32,
    /// Seconds `Q` / `E` have been held, this frame included.
    rotate_held_secs: f32,
}

/// `true` when a different match (or a restart of this one) is on screen.
fn match_changed(runtime: &CameraRuntime, key: &(u64, PlayerId, String), tick: u64) -> bool {
    runtime.match_key.as_ref() != Some(key) || tick < runtime.last_tick
}

/// `focus.y` after Home. Uses the heightfield at the origin when a match is
/// loaded, otherwise the camera's stored flat elevation.
fn home_focus_y(base_elevation: f32, origin_sample: Option<f32>) -> f32 {
    origin_sample
        .filter(|y| y.is_finite())
        .unwrap_or(base_elevation)
}

/// Keep the focus inside the playable rectangle, ride the terrain, and hold
/// the eye at least 12 m above the ground under it.
///
/// `half_x` / `half_z` are the playable half-extents, or `bounds_half_*` when
/// no simulation is mounted. The border inset is `distance * 0.28`, clamped
/// to 8..=26 m, and `half - inset` is never negative. `sample` is
/// `heightfield.sample_world`.
pub fn settle_camera_focus(
    mut focus: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    half_x: f32,
    half_z: f32,
    dt: f32,
    sample: Option<&dyn Fn(f32, f32) -> f32>,
) -> Vec3 {
    if let Some(sample) = sample {
        let target_y = sample(focus.x, focus.z);
        if target_y.is_finite() && focus.y.is_finite() {
            let alpha = (dt * 8.0).clamp(0.0, 1.0);
            focus.y += (target_y - focus.y) * alpha;
        }
    }
    let half_x = if half_x.is_finite() {
        half_x.max(0.0)
    } else {
        0.0
    };
    let half_z = if half_z.is_finite() {
        half_z.max(0.0)
    } else {
        0.0
    };
    let inset = (distance * 0.28).clamp(8.0, 26.0);
    let lim_x = (half_x - inset).max(0.0);
    let lim_z = (half_z - inset).max(0.0);
    focus.x = focus.x.clamp(-lim_x, lim_x);
    focus.z = focus.z.clamp(-lim_z, lim_z);
    if let Some(sample) = sample {
        let dir = view_direction(yaw, pitch);
        let ground = sample(focus.x + dir.x * distance, focus.z + dir.z * distance);
        if ground.is_finite() && dir.y.is_finite() && focus.y.is_finite() {
            let eye_y = focus.y + dir.y * distance;
            let min_eye = ground + 12.0;
            if eye_y < min_eye {
                focus.y += min_eye - eye_y;
            }
        }
    }
    focus
}

/// Keep `yaw` in `-PI..=PI` so a long spin never loses float precision.
fn wrap_yaw(yaw: f32) -> f32 {
    if !yaw.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    let mut wrapped = yaw.rem_euclid(tau);
    if wrapped > std::f32::consts::PI {
        wrapped -= tau;
    }
    wrapped
}

#[allow(clippy::too_many_arguments, private_interfaces)]
pub fn update_rts_camera(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut motion_ev: MessageReader<MouseMotion>,
    mut wheel_ev: MessageReader<MouseWheel>,
    ctrl: Option<Res<crate::input::PlayerControlState>>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    options: Option<Res<crate::lobby::GameOptions>>,
    mut keybinds: Option<ResMut<crate::keybinds::KeybindConfig>>,
    mut query: Query<(&mut RtsCamera, &mut Transform)>,
    sim: Option<Res<crate::SimResource>>,
    mut runtime: Local<CameraRuntime>,
    pause: Option<Res<crate::gui::PauseMenuState>>,
    reset_button: Query<&Interaction, (Changed<Interaction>, With<crate::hud_layout::CameraResetButton>)>,
) {
    let Ok((mut cam, mut transform)) = query.single_mut() else {
        return;
    };

    // BUG-225: the pause menu, or a paused match (unless Options allows the camera while
    // paused), holds the camera still: no pan, zoom or turn.
    let typing_or_menu = chat.as_deref().is_some_and(|c| c.typing)
        || lobby.as_deref().is_some_and(|l| l.open)
        || keybinds.as_deref().is_some_and(|k| k.modal_open)
        || pause.as_deref().is_some_and(|p| p.input_frozen);
    let ui_busy = ctrl.as_deref().is_some_and(|c| c.ui_pointer_busy) || typing_or_menu;
    if typing_or_menu {
        motion_ev.clear();
        wheel_ev.clear();
        return;
    }

    let dt = time.delta_secs();

    // A new match (or a restart) opens on the player's chosen orientation and the
    // closer default zoom. `main.rs` points the focus at the HQ when it launches.
    if let Some(sim) = sim.as_deref() {
        let key = (
            sim.world.seed,
            sim.local_player_id,
            sim.world.map_name.clone(),
        );
        let tick = sim.world.tick;
        if match_changed(&runtime, &key, tick) {
            let face = camera_faces_battlefield(options.as_deref(), lobby.as_deref());
            let yaw = opening_camera_yaw(&sim.world, sim.local_player_id, face);
            cam.yaw = yaw;
            cam.pitch = DEFAULT_CAMERA_PITCH;
            cam.distance = crate::opening_camera_distance(options.as_deref());
            runtime.home_yaw = yaw;
            runtime.match_key = Some(key);
        }
        runtime.last_tick = tick;
    }

    // The Compact layout's CAM button: the opening view of where the camera stands.
    if reset_button.iter().any(|i| *i == Interaction::Pressed) {
        cam.yaw = runtime.home_yaw;
        cam.pitch = DEFAULT_CAMERA_PITCH;
        cam.distance = crate::opening_camera_distance(options.as_deref());
    }

    // Reset camera tilt (Backspace) or rotation (Backspace x2) per retail CoH2 defaults!
    // A double tap returns to the match's opening yaw.
    if let Some(ref mut kb) = keybinds
        && kb.just_pressed(crate::keybinds::KeyAction::ResetCameraTilt, &keys) {
            if kb.backspace_is_double_tap(time.elapsed_secs_f64()) {
                cam.yaw = runtime.home_yaw;
                cam.pitch = DEFAULT_CAMERA_PITCH;
            } else {
                cam.pitch = DEFAULT_CAMERA_PITCH;
            }
        }

    // Hold Q / E to turn the camera. With a squad or building selected a short tap
    // stays a command-card hotkey; Alt turns at once.
    let alt_held = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let (rotate_left, rotate_right) = match keybinds.as_deref() {
        Some(kb) => (
            kb.held(crate::keybinds::KeyAction::CameraRotateLeft, &keys),
            kb.held(crate::keybinds::KeyAction::CameraRotateRight, &keys),
        ),
        None => (keys.pressed(KeyCode::KeyQ), keys.pressed(KeyCode::KeyE)),
    };
    let direction = match (rotate_left, rotate_right) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => 0.0,
    };
    if direction == 0.0 {
        runtime.rotate_held_secs = 0.0;
    } else {
        runtime.rotate_held_secs += dt;
        let selection_active = ctrl.as_deref().is_some_and(|c| {
            !c.selected.is_empty()
                || c.selected_building.is_some()
                || c.selected_defense.is_some()
                || c.selected_beacon.is_some()
        });
        cam.yaw += camera_rotate_delta(
            direction,
            runtime.rotate_held_secs,
            selection_active,
            alt_held,
            dt,
        );
        cam.yaw = wrap_yaw(cam.yaw);
    }

    // Reset camera to center on Home. The focus sits on the heightfield at
    // the origin, not on the flat elevation stored when the map loaded.
    if keys.just_pressed(KeyCode::Home) {
        let origin = sim
            .as_deref()
            .map(|sim| sim.world.map().heightfield.sample_world(0.0, 0.0));
        cam.focus = Vec3::new(0.0, home_focus_y(cam.base_elevation, origin), 0.0);
        cam.distance = crate::opening_camera_distance(options.as_deref());
        cam.yaw = runtime.home_yaw;
        cam.pitch = DEFAULT_CAMERA_PITCH;
    }

    // Pan along camera's horizontal basis with Arrow Keys OR Screen-Edge Mouse Panning!
    let forward = Vec3::new(-cam.yaw.sin(), 0.0, -cam.yaw.cos()).normalize_or_zero();
    let right = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin()).normalize_or_zero();
    let pan_speed = camera_pan_speed(cam.distance);

    // While a replay plays, Left and Right arrows scrub the timeline instead of panning.
    let arrows_scrub = crate::replay_playback_active();
    let (pan_right, pan_forward) = keyboard_pan_axes(keybinds.as_deref(), &keys, arrows_scrub);
    let mut pan = forward * pan_forward + right * pan_right;

    // Retail screen-edge scrolling.
    if let Ok(win) = windows.single() {
        let (edge_right, edge_forward) = edge_pan(win, ctrl.as_deref(), &mouse_buttons);
        pan += right * edge_right + forward * edge_forward;
    }

    // Held on the minimap or a tactical map, the camera goes where the pointer is and nowhere
    // else: the keys, the screen edge and the middle-button drag each pulled it back.
    let map_pan = ctrl.as_deref().and_then(|c| c.map_pan);
    if let Some(to) = map_pan {
        cam.focus = follow_map_pan(cam.focus, to, dt);
    } else if pan.length_squared() > 0.0 {
        cam.focus += pan.normalize() * pan_speed * dt;
    }

    // Middle-mouse drag pans the map smoothly; Alt + Mouse rotates & tilts camera (retail CoH2!)
    let mut mouse_delta = Vec2::ZERO;
    for ev in motion_ev.read() {
        mouse_delta += ev.delta;
    }
    if mouse_delta != Vec2::ZERO {
        if alt_held {
            cam.yaw -= mouse_delta.x * 0.0055;
            cam.pitch = (cam.pitch + mouse_delta.y * 0.0045).clamp(CAMERA_PITCH_RANGE.0, CAMERA_PITCH_RANGE.1);
        } else if map_pan.is_none() && mouse_buttons.pressed(MouseButton::Middle) {
            let drag_scale = cam.distance * 0.0022;
            cam.focus -= right * mouse_delta.x * drag_scale;
            cam.focus += forward * mouse_delta.y * drag_scale;
        }
    }

    // Scroll wheel zoom (capped at authentic CoH2 tactical altitude!)
    let mut scroll = 0.0f32;
    for ev in wheel_ev.read() {
        scroll += ev.y;
    }
    if scroll != 0.0 && !ui_busy {
        let factor = (1.0 - scroll * 0.09).clamp(0.78, 1.22);
        cam.distance = (cam.distance * factor).clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
    }

    cam.focus = if let Some(sim) = sim.as_deref() {
        let map = sim.world.map();
        let sample = |x: f32, z: f32| map.heightfield.sample_world(x, z);
        settle_camera_focus(
            cam.focus,
            cam.distance,
            cam.yaw,
            cam.pitch,
            map.info.playable_width * 0.5,
            map.info.playable_height * 0.5,
            dt,
            Some(&sample),
        )
    } else {
        settle_camera_focus(
            cam.focus,
            cam.distance,
            cam.yaw,
            cam.pitch,
            cam.bounds_half_x,
            cam.bounds_half_z,
            dt,
            None,
        )
    };
    *transform = cam.compute_transform();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edge_of_the_window_scrolls_at_any_display_scale() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (w, h) = (2560.0 / scale, 1440.0 / scale);
            let size = Vec2::new(w, h);
            // The outermost pixel the pointer reaches, and the inner side of the band.
            let last = 1.0 / scale;
            for inset in [0.0, last, EDGE_PAN_PX - 1.0] {
                let far = |len: f32| len - last - inset;
                assert_eq!(edge_pan_axes(Vec2::new(inset, h / 2.0), size, false), (-1.0, 0.0));
                assert_eq!(edge_pan_axes(Vec2::new(far(w), h / 2.0), size, false), (1.0, 0.0));
                assert_eq!(edge_pan_axes(Vec2::new(w / 2.0, inset), size, false), (0.0, 1.0));
                assert_eq!(edge_pan_axes(Vec2::new(w / 2.0, far(h)), size, false), (0.0, -1.0));
                assert_eq!(edge_pan_axes(Vec2::new(inset, inset), size, false), (-1.0, 1.0));
                assert_eq!(edge_pan_axes(Vec2::new(far(w), far(h)), size, false), (1.0, -1.0));
            }
            assert_eq!(edge_pan_axes(size * 0.5, size, false), (0.0, 0.0));
            assert_eq!(edge_pan_axes(Vec2::new(EDGE_PAN_PX + 2.0, h / 2.0), size, false), (0.0, 0.0));
            // Over a HUD panel only the very edge.
            assert_eq!(edge_pan_axes(Vec2::new(w / 2.0, h - last), size, true), (0.0, -1.0));
            assert_eq!(edge_pan_axes(Vec2::new(w / 2.0, h - 10.0), size, true), (0.0, 0.0));
            assert_eq!(edge_pan_axes(Vec2::new(-1.0, h / 2.0), size, false), (0.0, 0.0), "outside");
        }
    }

    #[test]
    fn the_camera_follows_a_drag_on_a_map_without_ever_turning_back() {
        let mut focus = Vec3::new(-50.0, 3.0, 20.0);
        let mut last = focus.x;
        for frame in 0..120 {
            // The pointer moves one map pixel (1.7 m) every third frame, frames of uneven length.
            let to = -50.0 + 1.7 * (frame / 3) as f32;
            let dt = if frame % 7 == 0 { 0.05 } else { 1.0 / 60.0 };
            focus = follow_map_pan(focus, (to, 20.0), dt);
            assert!(focus.x >= last && focus.x <= to + 1e-3, "{last} {} {to}", focus.x);
            assert!(focus.x - last < 1.7 * 1.5, "no jolt: {}", focus.x - last);
            assert_eq!(focus.z, 20.0);
            last = focus.x;
        }
        for _ in 0..40 {
            focus = follow_map_pan(focus, (17.0, 20.0), 1.0 / 60.0);
        }
        assert!((focus.x - 17.0).abs() < 0.01);
    }

    /// Horizontal forward of a camera at `yaw`: the ground direction it looks along.
    fn camera_forward(yaw: f32) -> Vec2 {
        Vec2::new(-yaw.sin(), -yaw.cos())
    }

    fn inset_limit(half: f32, distance: f32) -> f32 {
        let inset = (distance * 0.28).clamp(8.0, 26.0);
        (half - inset).max(0.0)
    }

    #[test]
    fn focus_stays_inside_the_playable_inset_at_every_zoom() {
        let half = 176.0;
        for distance in [28.0, 48.0, 72.0, 92.0] {
            let focus = settle_camera_focus(
                Vec3::new(10_000.0, 4.0, -10_000.0),
                distance,
                0.3,
                0.85,
                half,
                half,
                0.016,
                None,
            );
            let lim = inset_limit(half, distance);
            assert!(
                (focus.x.abs() - lim).abs() < 1e-3,
                "x {} lim {lim} at {distance}",
                focus.x
            );
            assert!(
                (focus.z.abs() - lim).abs() < 1e-3,
                "z {} lim {lim} at {distance}",
                focus.z
            );
            assert!((focus.y - 4.0).abs() < 1e-4, "no heightfield, y stays put");
            assert!(
                lim < half - 7.0,
                "inset did not pull the view off the skirt"
            );
        }
        let stuck = settle_camera_focus(
            Vec3::new(40.0, 1.0, -40.0),
            92.0,
            0.0,
            0.85,
            4.0,
            4.0,
            0.016,
            None,
        );
        assert_eq!(stuck.x, 0.0);
        assert_eq!(stuck.z, 0.0);
    }

    #[test]
    fn focus_y_tracks_hills_and_valleys() {
        let sample = |x: f32, _z: f32| {
            if x > 10.0 {
                18.0
            } else if x < -10.0 {
                -6.0
            } else {
                1.0
            }
        };
        let mut focus = settle_camera_focus(
            Vec3::new(20.0, 0.0, 0.0),
            72.0,
            0.0,
            0.85,
            400.0,
            400.0,
            0.05,
            Some(&sample),
        );
        assert!(
            (focus.y - 7.2).abs() < 1e-3,
            "one frame should move 40% of the way to the hill, got {}",
            focus.y
        );
        for _ in 0..48 {
            focus = settle_camera_focus(focus, 72.0, 0.0, 0.85, 400.0, 400.0, 0.05, Some(&sample));
        }
        assert!(
            (focus.y - 18.0).abs() < 0.05,
            "hill focus stayed flat at {}",
            focus.y
        );

        let mut valley = Vec3::new(-20.0, 18.0, 0.0);
        for _ in 0..48 {
            valley =
                settle_camera_focus(valley, 72.0, 0.0, 0.85, 400.0, 400.0, 0.05, Some(&sample));
        }
        assert!(
            (valley.y - -6.0).abs() < 0.05,
            "valley focus stayed up at {}",
            valley.y
        );
        assert_eq!(home_focus_y(3.0, Some(1.25)), 1.25);
        assert_eq!(home_focus_y(3.0, None), 3.0);
    }

    #[test]
    fn eye_stays_above_a_ridge() {
        let sample = |x: f32, z: f32| {
            if z > 10.0 && x.abs() < 30.0 {
                40.0
            } else {
                0.0
            }
        };
        let distance = 28.0;
        let pitch = 0.85;
        let focus = settle_camera_focus(
            Vec3::ZERO,
            distance,
            0.0,
            pitch,
            200.0,
            200.0,
            0.0,
            Some(&sample),
        );
        let dir = view_direction(0.0, pitch);
        let eye_y = focus.y + dir.y * distance;
        let ground = sample(dir.x * distance, dir.z * distance);
        assert!(ground > 30.0, "the eye should be over the ridge");
        assert!(
            eye_y + 1e-3 >= ground + 12.0,
            "eye {eye_y} clipped the ridge at {ground}"
        );
        assert!(focus.y > 20.0, "focus.y was not lifted off the flat plane");
    }

    /// M86: a match opens framed as retail opens it, and the wheel still reaches the
    /// extended ceiling.
    #[test]
    fn m86_default_view_is_retails() {
        assert!((retail_vertical_fov_deg() - 46.0).abs() < 0.1, "{}", retail_vertical_fov_deg());
        let retail = retail_eye_distance(poz2_sim::RETAIL_CAMERA_DEFAULT_DIST_M);
        assert!((DEFAULT_CAMERA_DISTANCE - retail).abs() < 0.05, "retail frames from {retail} m");
        let declination = poz2_sim::RETAIL_CAMERA_DEFAULT_DECLINATION_DEG;
        assert!((DEFAULT_CAMERA_PITCH.to_degrees() - declination).abs() < 1e-3);
        assert!((CAMERA_PITCH_RANGE.0..=CAMERA_PITCH_RANGE.1).contains(&DEFAULT_CAMERA_PITCH));
        // Flat ground does not push the default or the closest view up off its focus.
        let flat = |_: f32, _: f32| 0.0;
        for distance in [DEFAULT_CAMERA_DISTANCE, MIN_CAMERA_DISTANCE] {
            let focus = settle_camera_focus(
                Vec3::ZERO, distance, 0.0, DEFAULT_CAMERA_PITCH, 200.0, 200.0, 0.016, Some(&flat),
            );
            assert_eq!(focus, Vec3::ZERO, "at {distance} m");
        }
        let mut distance = DEFAULT_CAMERA_DISTANCE;
        for _ in 0..40 {
            distance = (distance * 1.22).clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
        }
        assert_eq!(distance, MAX_CAMERA_DISTANCE);
    }

    #[test]
    fn m86_pan_slows_when_zoomed_in_and_is_unchanged_from_the_default_out() {
        assert!((camera_pan_speed(DEFAULT_CAMERA_DISTANCE) - 55.0).abs() < 1e-3);
        assert!((camera_pan_speed(MIN_CAMERA_DISTANCE) - 28.2).abs() < 0.1);
        assert!((camera_pan_speed(MAX_CAMERA_DISTANCE) - 87.4).abs() < 0.1);
    }

    fn forward_points_at_centre(hq_x: f32, hq_z: f32) {
        let yaw = starting_camera_yaw(hq_x, hq_z, true);
        let forward = camera_forward(yaw);
        let to_centre = Vec2::new(-hq_x, -hq_z).normalize();
        assert!(
            forward.dot(to_centre) > 0.9999,
            "HQ ({hq_x}, {hq_z}) yaw {yaw} looks along {forward:?}, not {to_centre:?}"
        );
        // The base is behind the camera: the eye sits on the HQ side of the focus.
        let cam = RtsCamera {
            focus: Vec3::new(hq_x, 0.0, hq_z),
            distance: DEFAULT_CAMERA_DISTANCE,
            yaw,
            pitch: DEFAULT_CAMERA_PITCH,
            bounds_half_x: 400.0,
            bounds_half_z: 400.0,
            base_elevation: 0.0,
        };
        let eye = cam.compute_transform().translation;
        let eye_offset = Vec2::new(eye.x - hq_x, eye.z - hq_z);
        assert!(
            eye_offset.dot(to_centre) < 0.0,
            "eye is not behind the base"
        );
        let look = cam.compute_transform().forward();
        assert!(Vec2::new(look.x, look.z).normalize().dot(to_centre) > 0.9999);
    }

    #[test]
    fn starting_yaw_faces_the_battlefield_or_fixed_north() {
        // Bases in each corner and on each edge all look at the map centre.
        for (x, z) in [
            (0.0, 150.0),
            (0.0, -150.0),
            (150.0, 0.0),
            (-150.0, 0.0),
            (120.0, 90.0),
            (-120.0, 90.0),
            (120.0, -90.0),
            (-120.0, -90.0),
        ] {
            forward_points_at_centre(x, z);
        }
        // A south base (+z) looks north: the same orientation as fixed north.
        assert!(starting_camera_yaw(0.0, 150.0, true).abs() < 1e-6);
        // A north base (-z) is turned all the way round.
        assert!((starting_camera_yaw(0.0, -150.0, true).abs() - std::f32::consts::PI).abs() < 1e-5);
        // Fixed north ignores the base.
        for (x, z) in [(0.0, -150.0), (120.0, 90.0), (-80.0, -10.0)] {
            assert_eq!(starting_camera_yaw(x, z, false), 0.0);
        }
        // No HQ (or one on the centre) and bad input fall back to north.
        assert_eq!(starting_camera_yaw(0.0, 0.0, true), 0.0);
        assert_eq!(starting_camera_yaw(f32::NAN, 10.0, true), 0.0);
        // Two opposing bases get opposite yaws, so each player sees the enemy ahead.
        let a = starting_camera_yaw(-100.0, -100.0, true);
        let b = starting_camera_yaw(100.0, 100.0, true);
        assert!((camera_forward(a) + camera_forward(b)).length() < 1e-5);
    }

    #[test]
    fn q_and_e_rotate_left_and_right() {
        let dt = 0.1;
        // Nothing selected: Q turns left (yaw grows) and E turns right at once.
        let left = camera_rotate_delta(1.0, dt, false, false, dt);
        let right = camera_rotate_delta(-1.0, dt, false, false, dt);
        assert!((left - CAMERA_ROTATE_SPEED * dt).abs() < 1e-6);
        assert!((right + CAMERA_ROTATE_SPEED * dt).abs() < 1e-6);
        assert!((CAMERA_ROTATE_SPEED - 1.6).abs() < 1e-6);
        // Rotate left turns the forward vector toward the old left-hand side.
        let before = camera_forward(0.0);
        let after = camera_forward(left);
        let left_side = Vec2::new(-1.0, 0.0);
        assert!(after.dot(left_side) > before.dot(left_side));

        // Selected squad: a quick tap is a command-card hotkey and does not turn.
        assert_eq!(camera_rotate_delta(1.0, 0.05, true, false, 0.05), 0.0);
        assert_eq!(camera_rotate_delta(-1.0, 0.11, true, false, 0.016), 0.0);
        // Past the hold threshold it turns smoothly.
        let held = camera_rotate_delta(1.0, CAMERA_ROTATE_HOLD_SECS, true, false, 0.016);
        assert!((held - CAMERA_ROTATE_SPEED * 0.016).abs() < 1e-6);
        // Alt turns at once even with a selection.
        assert!(camera_rotate_delta(-1.0, 0.016, true, true, 0.016) < 0.0);
        // Neither key, or a paused frame, never turns.
        assert_eq!(camera_rotate_delta(0.0, 1.0, false, false, 0.016), 0.0);
        assert_eq!(camera_rotate_delta(1.0, 1.0, false, false, 0.0), 0.0);

        // One second of Q at 60 fps turns 1.6 rad; the yaw stays wrapped.
        let mut yaw = 3.0;
        let mut held_secs = 0.0;
        for _ in 0..60 {
            held_secs += 1.0 / 60.0;
            yaw = wrap_yaw(yaw + camera_rotate_delta(1.0, held_secs, false, false, 1.0 / 60.0));
        }
        let expected = wrap_yaw(3.0 + 1.6);
        assert!(
            (yaw - expected).abs() < 1e-3,
            "yaw {yaw} expected {expected}"
        );
        assert!(yaw.abs() <= std::f32::consts::PI);
    }

    #[test]
    fn opening_shot_applies_once_per_match_and_on_restart() {
        let mut runtime = CameraRuntime::default();
        let key = (7u64, 0u8, "langres".to_string());
        assert!(match_changed(&runtime, &key, 0));
        runtime.match_key = Some(key.clone());
        runtime.last_tick = 500;
        assert!(
            !match_changed(&runtime, &key, 501),
            "same match keeps the player's camera"
        );
        assert!(
            match_changed(&runtime, &key, 3),
            "a restart reapplies the opening shot"
        );
        let other = (8u64, 0u8, "langres".to_string());
        assert!(match_changed(&runtime, &other, 600));
    }

    fn keys_held(codes: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut keys = ButtonInput::default();
        for code in codes {
            keys.press(*code);
        }
        keys
    }

    #[test]
    fn wasd_camera_preset_pans_with_w_a_s_d() {
        use crate::keybinds::{HotkeyPreset, KeybindConfig};
        let mut kb = KeybindConfig::default();
        kb.set_preset(HotkeyPreset::WasdCamera);
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyW]), false), (0.0, 1.0));
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyS]), false), (0.0, -1.0));
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyA]), false), (-1.0, 0.0));
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyD]), false), (1.0, 0.0));
        assert_eq!(
            keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyW, KeyCode::KeyD]), false),
            (1.0, 1.0)
        );
        // Arrows no longer pan in the WASD preset, and Ctrl+A (Ping Attack) does not pan.
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::ArrowUp]), false), (0.0, 0.0));
        assert_eq!(
            keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::ControlLeft, KeyCode::KeyA]), false),
            (0.0, 0.0)
        );
        // A replay scrubs with the arrows, but WASD panning keeps working.
        assert_eq!(keyboard_pan_axes(Some(&kb), &keys_held(&[KeyCode::KeyA]), true), (-1.0, 0.0));
    }

    #[test]
    fn grid_default_and_no_config_pan_with_the_arrows() {
        let kb = crate::keybinds::KeybindConfig::default();
        for cfg in [Some(&kb), None] {
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowUp]), false), (0.0, 1.0));
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowDown]), false), (0.0, -1.0));
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowLeft]), false), (-1.0, 0.0));
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowRight]), false), (1.0, 0.0));
            // W does not pan in Grid Default.
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::KeyW]), false), (0.0, 0.0));
            // During a replay Left / Right arrows scrub instead of panning.
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowLeft]), true), (0.0, 0.0));
            assert_eq!(keyboard_pan_axes(cfg, &keys_held(&[KeyCode::ArrowUp]), true), (0.0, 1.0));
        }
    }

    /// Milestone 26: the opening shot follows this client's own camera choice. Face
    /// Battlefield looks from the local HQ toward the enemy HQ; Classic is north.
    #[test]
    fn opening_camera_faces_the_enemy_hq_or_classic_north() {
        let world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let own = local_hq_position(&world, 0).expect("player 0 HQ");
        let enemy = enemy_hq_centroid(&world, 0).expect("enemy HQ");
        let yaw = opening_camera_yaw(&world, 0, true);
        let forward = Vec2::new(-yaw.sin(), -yaw.cos());
        let to_enemy = Vec2::new(enemy.0 - own.0, enemy.1 - own.1).normalize();
        assert!(forward.dot(to_enemy) > 0.999, "faces {to_enemy:?}, got {forward:?}");
        // The other side's client looks the other way from its own base.
        let yaw1 = opening_camera_yaw(&world, 1, true);
        let forward1 = Vec2::new(-yaw1.sin(), -yaw1.cos());
        assert!(forward1.dot(forward) < -0.999);
        assert_eq!(opening_camera_yaw(&world, 0, false), 0.0, "classic north");
        // The Options menu choice is this client's; no options -> Face Battlefield.
        let mut opts = crate::lobby::GameOptions::default();
        assert!(camera_faces_battlefield(Some(&opts), None));
        opts.face_battlefield_camera = false;
        assert!(!camera_faces_battlefield(Some(&opts), None));
        assert!(camera_faces_battlefield(None, None));
    }
}
