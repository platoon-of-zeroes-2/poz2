//! The window of the second-monitor tactical map: when it opens and closes, where it stands,
//! and what it shows while no match runs.
//!
//! - It opens and closes with `[F9]`, the `2ND` button of the minimap and its own title bar.
//!   With Options → Auto-Open 2nd-Monitor TacMap it also opens by itself, once for each outing:
//!   when a search for a match starts, or a match that nobody searched for loads. The game
//!   never closes it; between matches it says what is going on. Closed by hand it stays closed
//!   until the next outing.
//! - It comes back where the player left it ([`MapWindowPlace`], in `options.json`), as long as
//!   that monitor is still there. Otherwise it takes a monitor the game does not stand on.
//! - On the monitor that a full-screen game covers it stays on top of the game, and a game in
//!   exclusive full screen goes borderless, since nothing can be shown over that.
//!
//! Wayland tells a program neither where its windows are nor lets it place them, so there only
//! the size is kept.

use bevy::app::AppExit;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::camera::RenderTarget;
use bevy::window::{Monitor, PrimaryMonitor, PrimaryWindow, WindowLevel, WindowMode, WindowRef, WindowResolution};
use bevy::winit::WinitWindows;
use serde::{Deserialize, Serialize};

use crate::gui::UiIconBank;
use crate::lobby::online::OnlineState;
use crate::lobby::{GameOptions, LobbyState};
use crate::minimap::{
    MinimapState, SecondMonitorTacMapBtn, SecondMonitorTacMapCamera, SecondMonitorTacMapRoot, SecondMonitorTacMapWindow,
};
use crate::second_monitor_hud::{spawn_second_monitor_hint, spawn_second_monitor_hud, spawn_second_monitor_map};
use crate::ui_button::Interaction;
use crate::set_neq;

/// The window as it opens the first time, in logical pixels.
const FIRST_SIZE: Vec2 = Vec2::new(820.0, 860.0);
/// No smaller than this does it come back, whatever the file says.
const LEAST_SIZE: Vec2 = Vec2::new(240.0, 240.0);
/// What a window's frame and title bar may add to its size, in logical pixels.
const FRAME: Vec2 = Vec2::new(16.0, 40.0);
/// The window rests this long before its new place is written down.
const REST_SECS: f32 = 1.0;
/// Until then a new window is still being put in its place by the system: only what changes
/// later is the player's doing, and only that is kept.
const SETTLE_SECS: f32 = 1.0;
/// So long without a search, a load or a match is the end of an outing. Between a found match
/// and its loading screen there are moments with none of them.
const OUTING_GAP_SECS: f32 = 5.0;

const GROUND: Color = Color::srgb(0.04, 0.05, 0.07);
/// The title says what the mouse does, and that there is nothing to do yet.
const LIVE_TITLE: &str =
    "POZ2 — Tactical Map (Move to 2nd Monitor | LMB Look or Select | RMB Order | Alt+Drag Draw | F9 Close)";
const STANDBY_TITLE: &str = "POZ2 — Tactical Map (Waiting for a match | Move to 2nd Monitor | F9 Close)";

/// Where the player left the window, as `options.json` keeps it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapWindowPlace {
    /// The monitor it stood on, by name and by where that monitor was. Neither where the
    /// system does not say.
    pub monitor: Option<String>,
    pub monitor_at: Option<(i32, i32)>,
    /// The corner of the window's frame on the desktop, in physical pixels.
    pub corner: Option<(i32, i32)>,
    /// In logical pixels, not maximised.
    pub size: (f32, f32),
    pub maximized: bool,
}

/// A monitor, in physical pixels of the desktop.
#[derive(Debug, Clone, PartialEq)]
struct Screen {
    name: Option<String>,
    at: IVec2,
    size: IVec2,
    scale: f32,
    primary: bool,
}

impl Screen {
    fn holds(&self, p: IVec2) -> bool {
        p.cmpge(self.at).all() && p.cmplt(self.at + self.size).all()
    }

    fn known_as(&self, place: &MapWindowPlace) -> bool {
        self.name.is_some() && self.name == place.monitor
    }
}

/// The game's own window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Game {
    /// A point on the monitor it stands on, where the system says.
    on: Option<IVec2>,
    /// It is full screen, so it covers that monitor.
    covers: bool,
}

/// Where the window opens.
#[derive(Debug, Clone, PartialEq)]
struct Opening {
    /// The corner of its frame; `None` leaves the place to the system.
    corner: Option<IVec2>,
    /// In logical pixels.
    size: Vec2,
    maximized: bool,
    /// Its index in the list of monitors.
    screen: Option<usize>,
}

/// The monitor the game stands on: the primary one when the system does not say.
fn game_screen(screens: &[Screen], game: Game) -> Option<usize> {
    let under = game.on.and_then(|p| screens.iter().position(|s| s.holds(p)));
    under.or_else(|| screens.iter().position(|s| s.primary)).or_else(|| (!screens.is_empty()).then_some(0))
}

/// Where to open: where the player left it if that is still on a monitor, else in the middle of
/// the first monitor without the game, else over the game. `placeable`: the system lets a
/// program place its windows.
fn opening(screens: &[Screen], game: Game, saved: Option<&MapWindowPlace>, placeable: bool) -> Opening {
    let sane = |v: f32, least: f32, first: f32| if v.is_finite() && v >= least { v } else { first };
    let size = saved.map_or(FIRST_SIZE, |p| {
        Vec2::new(sane(p.size.0, LEAST_SIZE.x, FIRST_SIZE.x), sane(p.size.1, LEAST_SIZE.y, FIRST_SIZE.y))
    });
    let maximized = saved.is_some_and(|p| p.maximized);
    let under_game = game_screen(screens, game);
    if !placeable {
        return Opening { corner: None, size, maximized, screen: (screens.len() == 1).then_some(0) };
    }
    let left_on = saved.and_then(|place| {
        // Two monitors may go by one name; of those it is the one that has not moved.
        let was_at = |s: &Screen| place.monitor_at == Some((s.at.x, s.at.y));
        let named = screens.iter().position(|s| s.known_as(place) && was_at(s));
        let named = named.or_else(|| screens.iter().position(|s| s.known_as(place)));
        let nameless = |s: &Screen| place.monitor.is_none() && was_at(s);
        let screen = named.or_else(|| screens.iter().position(nameless))?;
        // Left on the monitor that a full-screen game covers now, it would hide the game.
        if game.covers && under_game == Some(screen) && screens.len() > 1 {
            return None;
        }
        let on_it = IVec2::from(place.corner?) - IVec2::from(place.monitor_at?);
        Some((screen, Some(on_it)))
    });
    let free = || (0..screens.len()).find(|i| Some(*i) != under_game).or(under_game).map(|i| (i, None));
    let Some((index, on_it)) = left_on.or_else(free) else {
        return Opening { corner: None, size, maximized, screen: None };
    };
    let screen = &screens[index];
    // It keeps its logical size, so it covers more pixels of a finer monitor.
    let size = size.min(screen.size.as_vec2() / screen.scale - FRAME).max(LEAST_SIZE);
    let outer = ((size + FRAME) * screen.scale).as_ivec2();
    let room = (screen.size - outer).max(IVec2::ZERO);
    let on_it = on_it.unwrap_or(room / 2).clamp(IVec2::ZERO, room);
    Opening { corner: Some(screen.at + on_it), size, maximized, screen: Some(index) }
}

/// Whether the map stands on the monitor the game covers. With one monitor it does, wherever
/// the system says the windows are.
fn over_the_game(screens: &[Screen], game: Game, map: Option<IVec2>) -> bool {
    let map = map.and_then(|p| screens.iter().position(|s| s.holds(p)));
    game.covers && (screens.len() == 1 || (map.is_some() && map == game_screen(screens, game)))
}

/// The window as it stands now.
#[derive(Debug, Clone, Copy)]
struct Seen {
    corner: Option<IVec2>,
    /// In logical pixels.
    size: Vec2,
    scale: f32,
    maximized: bool,
}

/// What to remember of `seen`, after `before`. A minimised window is far off every monitor and
/// changes nothing, and a maximised one keeps the size and the place it goes back to.
fn noted(screens: &[Screen], before: Option<&MapWindowPlace>, seen: Seen) -> Option<MapWindowPlace> {
    let kept = || before.cloned();
    if seen.size.cmplt(LEAST_SIZE).any() {
        return kept();
    }
    let size = |of: Option<&MapWindowPlace>| of.map_or((FIRST_SIZE.x, FIRST_SIZE.y), |p| p.size);
    let Some(corner) = seen.corner else {
        let size = if seen.maximized { size(before) } else { seen.size.into() };
        return Some(MapWindowPlace { size, maximized: seen.maximized, ..default() });
    };
    let middle = corner + (seen.size * seen.scale * 0.5).as_ivec2();
    let Some(screen) = screens.iter().find(|s| s.holds(middle)) else {
        return kept();
    };
    let monitor_at = Some((screen.at.x, screen.at.y));
    let here = MapWindowPlace {
        monitor: screen.name.clone(),
        monitor_at,
        corner: Some(corner.into()),
        size: seen.size.into(),
        maximized: seen.maximized,
    };
    if !seen.maximized {
        return Some(here);
    }
    let same = before.filter(|p| p.monitor == here.monitor && p.monitor_at == monitor_at && p.corner.is_some());
    Some(match same {
        Some(before) => MapWindowPlace { maximized: true, ..before.clone() },
        None => MapWindowPlace { corner: monitor_at, size: size(before), ..here },
    })
}

/// From the start of a search, or of a loading screen, to the end of the match.
#[derive(Debug, Default)]
struct Outing {
    on: bool,
    idle_secs: f32,
    was_in_match: bool,
}

impl Outing {
    /// Whether one starts now. `busy`: there is a search, a load or a match.
    fn starts(&mut self, busy: bool, in_match: bool, secs: f32) -> bool {
        let over = std::mem::replace(&mut self.was_in_match, in_match) && !in_match;
        self.idle_secs = if busy { 0.0 } else { self.idle_secs + secs };
        if over || self.idle_secs >= OUTING_GAP_SECS {
            self.on = false;
        }
        let starts = busy && !self.on;
        self.on |= busy;
        starts
    }
}

/// The open window, as far as it is looked after.
struct Tended {
    window: Entity,
    place: Option<MapWindowPlace>,
    /// How long it is open, and how long it has stood there.
    age_secs: f32,
    rested_secs: f32,
    /// The player moved it since `options.json` was written.
    moved: bool,
    /// Who gets the keyboard once the window is up: a new window takes it.
    focus: Option<Entity>,
}

#[derive(Resource, Default)]
pub(crate) struct SecondMap {
    /// The window is open and a match is on: the map is drawn and takes orders.
    pub live: bool,
    outing: Outing,
    tended: Option<Tended>,
}

/// The monitors and where the windows stand on them.
#[derive(SystemParam)]
pub(crate) struct Desk<'w, 's> {
    monitors: Query<'w, 's, (&'static Monitor, Has<PrimaryMonitor>)>,
    system: Option<NonSend<'w, WinitWindows>>,
}

impl Desk<'_, '_> {
    /// The primary monitor first, then from left to right.
    fn screens(&self) -> Vec<Screen> {
        let mut screens: Vec<Screen> = self
            .monitors
            .iter()
            .filter(|(m, _)| m.physical_width > 0 && m.physical_height > 0)
            .map(|(m, primary)| Screen {
                name: m.name.clone(),
                at: m.physical_position,
                size: m.physical_size().as_ivec2(),
                scale: (m.scale_factor as f32).max(0.5),
                primary,
            })
            .collect();
        screens.sort_by_key(|s| (!s.primary, s.at.x, s.at.y));
        screens
    }

    /// A point on the monitor that the window stands on.
    fn point_under(&self, id: Entity, window: &Window) -> Option<IVec2> {
        let real = self.system.as_ref().and_then(|s| s.get_window(id));
        if let Some(monitor) = real.and_then(|w| w.current_monitor()) {
            let (at, size) = (monitor.position(), monitor.size());
            return Some(IVec2::new(at.x + size.width as i32 / 2, at.y + size.height as i32 / 2));
        }
        let WindowPosition::At(corner) = window.position else { return None };
        Some(corner + window.resolution.physical_size().as_ivec2() / 2)
    }

    /// Whether the system says where its windows are, and so lets them be placed.
    fn placeable(&self, game: Entity) -> bool {
        let real = self.system.as_ref().and_then(|s| s.get_window(game));
        real.is_none_or(|w| w.outer_position().is_ok())
    }

    fn see(&self, id: Entity, window: &Window) -> Seen {
        let real = self.system.as_ref().and_then(|s| s.get_window(id));
        let corner = match (real, window.position) {
            (Some(w), _) => w.outer_position().ok().map(|p| IVec2::new(p.x, p.y)),
            (None, WindowPosition::At(corner)) => Some(corner),
            _ => None,
        };
        Seen {
            corner,
            size: window.size(),
            scale: window.scale_factor(),
            maximized: real.is_some_and(|w| w.is_maximized()),
        }
    }

    fn game(&self, id: Entity, window: &Window) -> Game {
        Game { on: self.point_under(id, window), covers: window.mode != WindowMode::Windowed }
    }
}

/// What goes on in the menu and on the field.
#[derive(SystemParam)]
pub(crate) struct Doings<'w> {
    lobby: Option<Res<'w, LobbyState>>,
    online: Option<Res<'w, OnlineState>>,
}

impl Doings<'_> {
    fn in_match(&self) -> bool {
        self.lobby.as_ref().is_some_and(|l| !l.open && !l.loading_visible)
    }

    fn loading(&self) -> bool {
        self.lobby.as_ref().is_some_and(|l| l.loading_visible)
    }

    fn searching(&self) -> bool {
        self.online.as_ref().is_some_and(|o| o.searching())
    }

    fn joining(&self) -> bool {
        self.online.as_ref().is_some_and(|o| o.joining_found_match())
    }

    /// What the window says until there is a map to show.
    fn standby_line(&self) -> &'static str {
        if self.loading() {
            "Loading the match"
        } else if self.joining() {
            "Match found"
        } else if self.searching() {
            "Searching for a match"
        } else {
            "Waiting for the next match"
        }
    }
}

/// What lies over the map while no match is on.
#[derive(Component)]
pub(crate) struct StandbyPanel;

#[derive(Component)]
pub(crate) struct StandbyLine;

/// Opens, closes, places and looks after the window. What the mouse does on its map is in
/// [`crate::minimap::handle_second_monitor_tacmap`].
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn run_second_monitor_window(
    mut commands: Commands,
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    button: Query<&Interaction, (Changed<Interaction>, With<SecondMonitorTacMapBtn>)>,
    mm: Res<MinimapState>,
    icons: Option<Res<UiIconBank>>,
    doings: Doings,
    desk: Desk,
    mut options: Option<ResMut<GameOptions>>,
    mut state: ResMut<SecondMap>,
    mut games: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    mut maps: Query<(Entity, &mut Window), (With<SecondMonitorTacMapWindow>, Without<PrimaryWindow>)>,
    views: Query<Entity, Or<(With<SecondMonitorTacMapCamera>, With<SecondMonitorTacMapRoot>)>>,
    mut standby: (Query<&mut Node, With<StandbyPanel>>, Query<&mut Text, With<StandbyLine>>),
) {
    let state = &mut *state;
    let secs = time.delta_secs();
    let in_match = doings.in_match();
    let busy = in_match || doings.loading() || doings.searching() || doings.joining();
    let started = state.outing.starts(busy, in_match, secs);
    let by_hand = keys.just_pressed(KeyCode::F9) || button.iter().any(|i| *i == Interaction::Pressed);
    let by_itself = started && options.as_ref().is_some_and(|o| o.auto_second_map);
    let open = maps.single_mut().ok();
    state.live = open.is_some() && in_match;

    // Closed with its title bar since the last frame.
    if open.is_none()
        && let Some(mut gone) = state.tended.take()
    {
        gone.write(options.as_mut());
    }
    let Some((id, mut window)) = open else {
        if by_hand || by_itself {
            let game = games.single().ok();
            let (screens, saved) = (desk.screens(), options.as_ref().and_then(|o| o.second_map_place.clone()));
            let around = game.map_or(Game { on: None, covers: false }, |(id, window)| desk.game(id, window));
            let placeable = game.is_none_or(|(id, _)| desk.placeable(id));
            let place = opening(&screens, around, saved.as_ref(), placeable);
            // The one who asked for it over the game wants to use it; beside the game, or
            // come by itself, it leaves the keyboard where it was.
            let over = place.screen.is_none() || place.screen == game_screen(&screens, around);
            let id = open_window(&mut commands, &place, mm.tactical_image(), icons.as_deref(), in_match);
            let focus = if by_hand && over { Some(id) } else { game.filter(|(_, w)| w.focused).map(|(id, _)| id) };
            state.tended = Some(Tended { place: saved, focus, ..Tended::new(id) });
        }
        return;
    };
    if by_hand {
        if let Some(mut tended) = state.tended.take() {
            tended.write(options.as_mut());
        }
        commands.entity(id).despawn();
        views.iter().for_each(|view| commands.entity(view).despawn());
        state.live = false;
        return;
    }

    let screens = desk.screens();
    let seen = desk.see(id, &window);
    let tended = state.tended.get_or_insert_with(|| Tended::new(id));
    tended.age_secs += secs;
    let place = noted(&screens, tended.place.as_ref(), seen);
    if place == tended.place {
        tended.rested_secs += secs;
        if tended.rested_secs >= REST_SECS {
            tended.write(options.as_mut());
        }
    } else {
        (tended.place, tended.rested_secs) = (place, 0.0);
        tended.moved |= tended.age_secs > SETTLE_SECS;
    }
    if let Some(system) = &desk.system
        && system.get_window(tended.window).is_some()
        && let Some(target) = tended.focus.take().and_then(|id| system.get_window(id))
    {
        target.focus_window();
    }

    if let Ok((game_id, mut game)) = games.single_mut() {
        let over = over_the_game(&screens, desk.game(game_id, &game), desk.point_under(id, &window));
        let level = if over { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
        if window.window_level != level {
            window.window_level = level;
        }
        if over && matches!(game.mode, WindowMode::Fullscreen(..)) {
            warn!("the tactical map shares its monitor with the game: exclusive full screen goes borderless");
            game.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
        }
    }
    let title = if in_match { LIVE_TITLE } else { STANDBY_TITLE };
    if window.title != title {
        window.title = title.to_string();
    }
    for mut panel in &mut standby.0 {
        set_neq!(panel.display, if in_match { Display::None } else { Display::Flex });
    }
    for mut line in &mut standby.1 {
        if line.0 != doings.standby_line() {
            line.0 = doings.standby_line().to_string();
        }
    }
}

impl Tended {
    fn new(window: Entity) -> Self {
        Self { window, place: None, age_secs: 0.0, rested_secs: 0.0, moved: false, focus: None }
    }

    /// Keep the place if the player chose it. Nothing else has to act on such a change of the
    /// options.
    fn write(&mut self, options: Option<&mut ResMut<GameOptions>>) {
        let Some(options) = options.filter(|_| std::mem::take(&mut self.moved)) else { return };
        let options = options.bypass_change_detection();
        if options.second_map_place != self.place {
            options.second_map_place = self.place.clone();
            options.save();
        }
    }
}

/// The game quits with the window open.
pub(crate) fn keep_place_on_exit(
    mut exits: MessageReader<AppExit>,
    mut state: ResMut<SecondMap>,
    mut options: Option<ResMut<GameOptions>>,
) {
    if exits.read().last().is_some()
        && let Some(tended) = &mut state.tended
    {
        tended.write(options.as_mut());
    }
}

fn open_window(
    commands: &mut Commands,
    place: &Opening,
    map: Handle<Image>,
    icons: Option<&UiIconBank>,
    in_match: bool,
) -> Entity {
    let mut window = Window {
        title: if in_match { LIVE_TITLE } else { STANDBY_TITLE }.to_string(),
        resolution: WindowResolution::new(place.size.x as u32, place.size.y as u32),
        position: place.corner.map_or(WindowPosition::Automatic, WindowPosition::At),
        resizable: true,
        ..default()
    };
    if place.maximized {
        window.set_maximized(true);
    }
    let id = commands.spawn((window, SecondMonitorTacMapWindow)).id();
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                clear_color: ClearColorConfig::Custom(GROUND),
                ..default()
            },
            RenderTarget::Window(WindowRef::Entity(id)),
            // Pictures and boxes have no edges to smooth, and four samples a pixel of a whole
            // screen are a lot of a small card.
            Msaa::Off,
            SecondMonitorTacMapCamera,
        ))
        .id();
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(GROUND),
            UiTargetCamera(camera),
            SecondMonitorTacMapRoot,
        ))
        .with_children(|root| {
            spawn_second_monitor_hud(root, icons.unwrap_or(&UiIconBank::default()));
            spawn_second_monitor_map(root, map);
            spawn_second_monitor_hint(root);
            spawn_standby(root, in_match);
        });
    id
}

/// Covers the map, the score and the stock: between matches they are the last match's.
fn spawn_standby(root: &mut ChildSpawnerCommands, in_match: bool) {
    root.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(10.0),
            padding: UiRect::all(Val::Px(12.0)),
            display: if in_match { Display::None } else { Display::Flex },
            ..default()
        },
        BackgroundColor(GROUND),
        StandbyPanel,
    ))
    .with_children(|panel| {
        let line = |text: &str, size: f32, color: Color| {
            (
                Text::new(text),
                TextFont { font_size: FontSize::Px(size), ..default() },
                TextColor(color),
                TextLayout::justify(Justify::Center),
            )
        };
        panel.spawn(line("TACTICAL MAP", 24.0, Color::srgb(0.90, 0.87, 0.74)));
        panel.spawn((line("Waiting for the next match", 16.0, Color::srgb(0.78, 0.76, 0.66)), StandbyLine));
        panel.spawn(line(
            "Drag this window to your second monitor. It stays open and shows the map as soon as a match begins.",
            14.0,
            Color::srgb(0.70, 0.72, 0.74),
        ));
    });
}

#[cfg(test)]
#[path = "second_monitor_window_tests.rs"]
pub(crate) mod tests;
