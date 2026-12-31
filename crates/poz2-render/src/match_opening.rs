//! The first seconds of a match: the battlefield stands grey under a dark rim while 3, 2, 1
//! count down in its middle, then the colours come in under "BATTLE COMMENCING".
//!
//! Who holds the world still meanwhile depends on who makes its ticks ([`Clock`]). This machine
//! does in a match of its own and as a LAN or P2P host: it just makes the first tick later, and
//! a guest's world only ever moves on the ticks its host sends, so everybody starts together.
//! A session server waits until every player's battlefield stands ([`NetMsg::WorldReady`]) and
//! then tells them all when its first tick comes ([`NetMsg::OpeningCount`]); until it does, this
//! machine shows whom it waits for. One from before v0.96.2 does not wait: there the opening is
//! only shown, and orders go out as ever. The simulation knows nothing of any of this.
//!
//! The count runs on the wall clock and ends by itself, so nothing can leave a match standing.
//! Replays, players coming back into a match, and captures have no opening.
//!
//! [`NetMsg::WorldReady`]: poz2_net::NetMsg::WorldReady
//! [`NetMsg::OpeningCount`]: poz2_net::NetMsg::OpeningCount

use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::render::view::ColorGrading;
use poz2_sim::SIM_TICK_HZ;

use crate::audio::GameSfx;
use crate::gui::HUD_GOLD_BRIGHT;
use crate::hud_panels::HudTitle;
use crate::lobby::{GameOptions, LobbyState, ScreenShake};
use crate::sky_ibl::{MapSkyIbl, battlefield_grade};
use crate::ui_chrome::{NoChrome, Vignette};
use crate::{MapAtmosphere, NetMode, RtsCamera, SessionPeerBridge, SimResource};

/// The count, one number a second.
const COUNT_SECS: f32 = 3.0;
/// How long the colours take to come back after it.
const FADE_SECS: f32 = 1.0;
/// How long "BATTLE COMMENCING" stands, its own fade included.
const COMMENCE_SECS: f32 = 1.6;
const END_SECS: f32 = COUNT_SECS + COMMENCE_SECS;
/// A frame that took longer counts as this much, so a hitch does not swallow a number.
const SLOWEST_FRAME: Duration = Duration::from_millis(250);
/// However slow the frames are, the opening is over this long after it began.
const AT_MOST: Duration = Duration::from_secs(8);
/// The same while a server has yet to say when it begins, which it does after
/// [`poz2_net::OPENING_WAIT_MS`] at the latest.
const WAIT_AT_MOST: Duration = Duration::from_millis(poz2_net::OPENING_WAIT_MS + 5_000);
/// The wait is not mentioned before it has lasted this long.
const WAIT_SHOWS_AFTER_SECS: f32 = 0.5;
/// A match this far along when this machine has read it needs no opening any more.
const LATE_TICKS: u64 = 10 * SIM_TICK_HZ as u64;

const NUMBER_PX: f32 = 150.0;
const COMMENCE_PX: f32 = 52.0;
const COMMENCE_LINE: &str = "BATTLE COMMENCING";
const WAIT_LINE: &str = "WAITING FOR PLAYERS";
/// Over the panels of the match, under the pause menu and every window.
const LINE_Z: i32 = 120;
/// Under the panels, over the battlefield.
const RIM_Z: i32 = -2;

/// Who makes the ticks of a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clock {
    /// This machine, for itself or for its LAN guests.
    Own,
    /// The LAN or P2P host this machine is a guest of.
    LanHost,
    /// A session server, which waits for everybody's battlefield and for the count.
    Session,
    /// A session server on another build, as far as this machine knows: it waits for nobody.
    HastySession,
}

impl Clock {
    /// `session_waits`: the match is a session server's, and whether that waits.
    pub(crate) fn of(net: &NetMode, session_waits: Option<bool>) -> Self {
        match net {
            _ if session_waits == Some(true) => Self::Session,
            _ if session_waits.is_some() => Self::HastySession,
            NetMode::Client { .. } => Self::LanHost,
            NetMode::Offline | NetMode::Host(_) => Self::Own,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Run {
    clock: Clock,
    /// `None` while the loading screen is still up.
    began: Option<Instant>,
    /// How long the server has kept this machine waiting for the count (s).
    waited: Option<f32>,
    secs: f32,
    /// Sounds played so far: three ticks, then the start.
    heard: u8,
}

impl Run {
    fn counts(&self) -> bool {
        self.secs < COUNT_SECS
    }

    /// 1 while the battlefield is grey, 0 when it has its colours back.
    fn grey(&self) -> f32 {
        let left = 1.0 - ((self.secs - COUNT_SECS) / FADE_SECS).clamp(0.0, 1.0);
        left * left * (3.0 - 2.0 * left)
    }

    fn line(&self) -> &'static str {
        match self.secs {
            _ if self.waited.is_some() => WAIT_LINE,
            s if s < 1.0 => "3",
            s if s < 2.0 => "2",
            s if s < COUNT_SECS => "1",
            _ => COMMENCE_LINE,
        }
    }

    /// How strongly the line shows: each number fades a little before the next, the last line
    /// goes out.
    fn line_alpha(&self) -> f32 {
        if let Some(waited) = self.waited {
            ((waited - WAIT_SHOWS_AFTER_SECS) / 0.5).clamp(0.0, 1.0)
        } else if self.counts() {
            1.0 - 0.55 * self.secs.fract().powi(2)
        } else {
            ((END_SECS - self.secs) / 0.5).clamp(0.0, 1.0)
        }
    }

    /// Each line lands a little too large.
    fn line_scale(&self) -> f32 {
        if self.waited.is_some() {
            return 1.0;
        }
        let since = if self.counts() { self.secs.fract() } else { self.secs - COUNT_SECS };
        1.0 + 0.30 * (1.0 - since / 0.18).clamp(0.0, 1.0)
    }
}

/// The opening under way, if there is one.
#[derive(Resource, Default)]
pub(crate) struct MatchOpening(Option<Run>);

impl MatchOpening {
    /// A fresh match was launched: count down as soon as its loading screen is gone.
    pub(crate) fn arm(&mut self, clock: Clock) {
        self.0 = Some(Run { clock, began: None, waited: None, secs: 0.0, heard: 0 });
        // From this frame on: nothing gets in between the launch and the count.
        lock::set(clock == Clock::Own);
    }

    /// The match launched has none, whatever the one before it had.
    pub(crate) fn skip(&mut self) {
        self.0 = None;
        lock::set(false);
    }

    /// Whether this machine makes no ticks yet.
    pub(crate) fn holds_the_world(&self) -> bool {
        self.0.is_some_and(|run| run.clock == Clock::Own && run.counts())
    }
}

/// Whether hand orders are dropped because the match has not begun. [`SimResource`] asks here,
/// where every hand order passes. Tests run side by side in one process, so there each thread
/// has its own.
mod lock {
    #[cfg(not(test))]
    static LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    #[cfg(test)]
    thread_local! {
        static LOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[cfg(not(test))]
    pub fn get() -> bool {
        LOCKED.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(test))]
    pub fn set(locked: bool) {
        LOCKED.store(locked, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(test)]
    pub fn get() -> bool {
        LOCKED.get()
    }
    #[cfg(test)]
    pub fn set(locked: bool) {
        LOCKED.set(locked);
    }
}

/// Whether the opening keeps the player's orders back.
pub(crate) fn orders_are_locked() -> bool {
    lock::get()
}

/// Count on, play what is due, and say whether orders wait.
pub(crate) fn run_opening(
    time: Res<Time<Real>>,
    lobby: Res<LobbyState>,
    sim: Res<SimResource>,
    bridge: Option<Res<SessionPeerBridge>>,
    mut opening: ResMut<MatchOpening>,
    mut sfx: MessageWriter<GameSfx>,
) {
    let Some(mut run) = opening.0 else { return };
    // Back to the menu, or on to the next match.
    if lobby.hides_the_battlefield() {
        opening.skip();
        return;
    }
    if !lobby.loading_visible {
        match run.began {
            None if run.clock != Clock::Own && sim.world.tick > LATE_TICKS => {
                opening.skip();
                return;
            }
            None => {
                run.began = Some(Instant::now());
                run.waited = (run.clock == Clock::Session).then_some(0.0);
            }
            Some(began) if began.elapsed() > if run.waited.is_some() { WAIT_AT_MOST } else { AT_MOST } => {
                (run.waited, run.secs) = (None, END_SECS);
            }
            Some(_) => {
                let frame = time.delta().min(SLOWEST_FRAME).as_secs_f32();
                *run.waited.as_mut().unwrap_or(&mut run.secs) += frame;
            }
        }
        if run.clock == Clock::Session && run.counts() {
            if sim.world.tick > 0 {
                // The match runs: this machine was slow, or never heard the count.
                (run.waited, run.secs) = (None, COUNT_SECS);
            } else if run.waited.is_some()
                && let Some(first_tick) = bridge.as_ref().and_then(|bridge| bridge.first_tick_due)
            {
                let now = Instant::now();
                let left = first_tick.saturating_duration_since(now).as_secs_f32();
                (run.began, run.waited, run.secs) = (Some(now), None, (COUNT_SECS - left).max(0.0));
            }
        }
        let due = run.secs.min(COUNT_SECS) as u8 + 1;
        // Of two that fall in one slow frame only the later is heard.
        if run.waited.is_none() && due > run.heard && run.secs < END_SECS {
            run.heard = due;
            let left = (COUNT_SECS as u8 + 1).saturating_sub(due);
            sfx.write(if run.counts() { GameSfx::CountdownTick(left) } else { GameSfx::BattleCommences });
        }
    }
    let waits = match run.clock {
        Clock::Own => true,
        // Until the host's first tick: a guest that read the map late loses no order.
        Clock::LanHost | Clock::Session => sim.world.tick == 0,
        Clock::HastySession => false,
    };
    lock::set(waits && run.counts());
    opening.0 = (run.secs < END_SECS).then_some(run);
}

#[derive(Component)]
pub(crate) struct OpeningRim;

#[derive(Component)]
pub(crate) struct OpeningLine;

type RimOnly = (With<OpeningRim>, Without<OpeningLine>);

/// The dark rim and the line in the middle, there only while the opening runs.
#[allow(clippy::type_complexity)]
fn draw_opening(
    mut commands: Commands,
    opening: Res<MatchOpening>,
    options: Option<Res<GameOptions>>,
    screens: Query<Entity, Or<(With<OpeningRim>, With<OpeningLineBox>)>>,
    mut rims: Query<(&mut BackgroundColor, Option<&mut ImageNode>), RimOnly>,
    mut lines: Query<(&mut Text, &mut TextFont, &mut TextColor, &mut UiTransform), With<OpeningLine>>,
) {
    let Some(run) = opening.0.filter(|run| run.began.is_some()) else {
        for screen in &screens {
            commands.entity(screen).despawn();
        }
        return;
    };
    if screens.is_empty() {
        spawn_opening(&mut commands, &run);
        return;
    }
    for (mut fill, picture) in &mut rims {
        match picture {
            // The soft rim replaces the flat wash as soon as its picture is there.
            Some(mut picture) => picture.color = Color::WHITE.with_alpha(run.grey()),
            None => fill.0 = flat_rim(&run),
        }
    }
    // Who switched the shaking off gets lines that stand still.
    let still = options.is_some_and(|o| o.screen_shake == ScreenShake::Off);
    for (mut text, mut font, mut color, mut transform) in &mut lines {
        if text.0 != run.line() {
            text.0 = run.line().into();
            font.font_size = FontSize::Px(line_px(&run));
        }
        color.0 = HUD_GOLD_BRIGHT.with_alpha(run.line_alpha());
        transform.scale = Vec2::splat(if still { 1.0 } else { run.line_scale() });
    }
}

#[derive(Component)]
pub(crate) struct OpeningLineBox;

fn flat_rim(run: &Run) -> Color {
    Color::srgba(0.01, 0.02, 0.03, 0.45 * run.grey())
}

fn line_px(run: &Run) -> f32 {
    if run.counts() && run.waited.is_none() { NUMBER_PX } else { COMMENCE_PX }
}

fn spawn_opening(commands: &mut Commands, run: &Run) {
    let whole_screen = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    };
    commands.spawn((
        OpeningRim,
        Vignette,
        NoChrome,
        whole_screen.clone(),
        BackgroundColor(flat_rim(run)),
        GlobalZIndex(RIM_Z),
        Pickable::IGNORE,
    ));
    commands
        .spawn((OpeningLineBox, NoChrome, whole_screen, GlobalZIndex(LINE_Z), Pickable::IGNORE))
        .with_children(|screen| {
            screen.spawn((
                OpeningLine,
                HudTitle,
                Text::new(run.line()),
                TextFont { font_size: FontSize::Px(line_px(run)), ..default() },
                TextColor(HUD_GOLD_BRIGHT),
                TextLayout::justify(Justify::Center),
                Pickable::IGNORE,
            ));
        });
}

/// Take the colours out of the battlefield while the opening runs, and give its camera the very
/// grade back that the map and the player's picture sliders make.
fn grade_opening(
    opening: Res<MatchOpening>,
    sky: Option<Res<MapSkyIbl>>,
    atmosphere: Option<Res<MapAtmosphere>>,
    options: Option<Res<GameOptions>>,
    mut cameras: Query<&mut ColorGrading, (With<RtsCamera>, With<Camera3d>)>,
    mut touched: Local<bool>,
) {
    let grey = opening.0.map(|run| run.grey());
    let Some(sky) = sky.filter(|_| grey.is_some() || *touched) else { return };
    *touched = grey.is_some();
    let mut grade = battlefield_grade(&sky, atmosphere.as_deref(), options.as_deref());
    if let Some(grey) = grey {
        grade.global.post_saturation *= 1.0 - grey;
    }
    for mut camera in &mut cameras {
        *camera = grade.clone();
    }
}

pub(crate) struct MatchOpeningPlugin;

impl Plugin for MatchOpeningPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchOpening>()
            .add_systems(
                Update,
                (
                    run_opening.after(crate::sync_lobby_launch_and_chat).before(crate::step_simulation),
                    draw_opening.after(run_opening),
                ),
            )
            // After everything in `Update` that grades the camera for a map or a slider.
            .add_systems(PostUpdate, grade_opening);
    }
}

#[cfg(test)]
#[path = "match_opening_tests.rs"]
mod tests;
