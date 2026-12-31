//! The callout log: a scrollable list of what happened in the battle, above the minimap.
//!
//! Squads lost, vehicles destroyed, sectors won and lost, off-map shells and planes on their way
//! to a friendly squad, and units and upgrades that are ready, each with the match time. A click on
//! an entry moves the camera there. It takes the place of the event feed, which shows its last
//! four entries for a few seconds only; `J` or the LOG button swaps the two. Which of them a match
//! begins with is the Battle Log option.
//!
//! The log knows no more than the viewer. An enemy squad's end is listed only if the viewer
//! saw that squad on the tick before, a sector the enemy takes only if it is in sight, and a
//! barrage is placed on the friendly squad it threatens, never on where the guns aim. Mortars
//! and field guns on the map are not announced at all: their shells are for the player to see
//! and hear. A call-in's red smoke stands on the ground for everyone.

use std::collections::{BTreeMap, VecDeque};

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_sim::{
    PlayerId, PointKind, SIM_TICK_HZ, SimEvent, SimEventKind, SimWorld, SquadId, TeamId, VoiceTriggerEvent,
};

use crate::accessibility::{self, Health};
use crate::audio::GameSfx;
use crate::camera::RtsCamera;
use crate::gui::EventFeedContainer;
use crate::hud_scale::FollowsMinimap;
use crate::input::{PlayerControlState, claim_ui_pointer};
use crate::lobby::{GOLD, GameOptions, LobbyState, MUTED, PAPER, ROW_BG, STEEL_EDGE, button_hover_style, set_display};
use crate::observer_hud::{ObserverHud, ViewerMode, bare_key, in_match, key_is_free};
use crate::ordnance_flight::falls_from_offmap;
use crate::postgame::{clip_chars, mmss_from_tick};
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{DarkGround, Face, HudWindow, OwnPaint, PaintedBox, Skin, ThemedButton};
use crate::{SimResource, handle_player_rts_input, pov_team};

const LOG_KEY: KeyCode = KeyCode::KeyJ;
/// Entries kept; the oldest go first.
const KEPT: usize = 200;
/// Entries on screen at once.
const ROWS: usize = 5;
const ROW_H: f32 = 18.0;
const HEADER_H: f32 = 20.0;
/// The event feed's place: from its foot up to where the under-attack cues begin.
const LEFT_PX: f32 = 4.0;
const BOTTOM_PX: f32 = 232.0;
const WIDTH_PX: f32 = 248.0;
const HEIGHT_PX: f32 = 120.0;
/// Characters of an entry that fit its row.
const TEXT_CHARS: usize = 33;

/// A longer step than this (ticks) between two looks was skipped, not watched.
const WATCHED_GAP_TICKS: u64 = 10 * SIM_TICK_HZ as u64;
/// Another warning for the same spot needs this long a pause (ticks) in the shelling.
const WARNING_PAUSE_TICKS: u64 = 10 * SIM_TICK_HZ as u64;
/// Warnings nearer than this (m) to each other are one.
const WARNING_SPOT_M: f32 = 30.0;
/// How near (m) a shell must land to a friendly squad to threaten it.
const SHELL_DANGER_M: f32 = 12.0;
/// The same beyond the reach of a strike.
const PLANE_DANGER_M: f32 = 8.0;
/// Shorter flights (s) are a gun's direct fire.
const SHELL_MIN_FLIGHT_SECS: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    SquadLost,
    VehicleLost,
    EnemyWiped,
    EnemyVehicleDestroyed,
    SectorCaptured,
    SectorLost,
    Artillery,
    AirStrike,
    UnitReady,
    Upgrade,
}

impl CalloutKind {
    fn color(self) -> Color {
        let side = |friendly: bool, retail| accessibility::side_color(friendly).unwrap_or(retail);
        match self {
            Self::SquadLost | Self::VehicleLost | Self::SectorLost => side(false, Color::srgb(0.98, 0.38, 0.32)),
            Self::EnemyWiped | Self::EnemyVehicleDestroyed | Self::SectorCaptured => {
                side(true, Color::srgb(0.45, 0.80, 1.0))
            }
            Self::Artillery | Self::AirStrike => Health::Hurt.color(Color::srgb(1.0, 0.84, 0.26)),
            Self::UnitReady | Self::Upgrade => Color::srgb(0.88, 0.90, 0.86),
        }
    }
}

/// One entry: what happened, when and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Callout {
    pub tick: u64,
    pub kind: CalloutKind,
    pub text: String,
    pub x: f32,
    pub z: f32,
}

/// Through whose eyes the log is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Viewer {
    /// `None` sees everything.
    team: Option<TeamId>,
    /// Whose upgrades are listed; everybody's for one who sees everything.
    player: PlayerId,
}

impl Viewer {
    fn of(sim: &SimResource, mode: ViewerMode) -> Self {
        let player = sim.local_player_id;
        let own = sim.world.players.get(usize::from(player)).map_or(0, |p| p.team);
        // A player sees with his own team's eyes whatever the fog is set to.
        let team = if mode == ViewerMode::Player { Some(own) } else { pov_team(sim.fog_pov) };
        Self { team, player }
    }
}

/// A squad as it was on the last look.
#[derive(Debug, Clone)]
struct Known {
    owner: PlayerId,
    team: TeamId,
    name: String,
    vehicle: bool,
    x: f32,
    z: f32,
    in_sight: bool,
}

/// What the last look found, to compare the next one with.
#[derive(Debug, Clone)]
struct Look {
    seed: u64,
    tick: u64,
    viewer: Viewer,
    squads: BTreeMap<SquadId, Known>,
    /// Squads each player has lost so far.
    lost: Vec<u32>,
}

impl Look {
    fn at(world: &SimWorld, viewer: Viewer) -> Self {
        let squads = world.squads.values().filter(|sq| sq.models > 0).map(|sq| {
            let in_sight = viewer.team.is_none_or(|t| sq.team == t || world.is_squad_visible_to_team(sq.id, t));
            let known = Known {
                owner: sq.owner,
                team: sq.team,
                name: sq.display_name.clone(),
                vehicle: sq.role.is_vehicle(),
                x: sq.x,
                z: sq.z,
                in_sight,
            };
            (sq.id, known)
        });
        let lost = world.match_stats.players.iter().map(|p| p.unit_stats.values().map(|u| u.lost).sum()).collect();
        Self { seed: world.seed, tick: world.tick, viewer, squads: squads.collect(), lost }
    }
}

/// Shells or planes over one spot, so that a long barrage is one entry.
#[derive(Debug, Clone, Copy)]
struct Warned {
    kind: CalloutKind,
    x: f32,
    z: f32,
    tick: u64,
}

#[derive(Resource, Debug, Default)]
pub struct CalloutLog {
    /// The list shows, and not the event feed's popups. [`follow_log_option`] sets it when a
    /// match begins, the player's own key and buttons from there on.
    pub open: bool,
    entries: VecDeque<Callout>,
    /// How many entries lie below the lowest one on screen.
    scroll: usize,
    look: Option<Look>,
    last_event: u32,
    warned: Vec<Warned>,
}

impl CalloutLog {
    fn clear(&mut self) {
        *self = Self { open: self.open, ..Self::default() };
    }

    fn push(&mut self, tick: u64, kind: CalloutKind, text: String, (x, z): (f32, f32)) {
        self.entries.push_back(Callout { tick, kind, text, x, z });
        // Somebody reading older entries keeps them in place.
        if self.scroll > 0 {
            self.scroll += 1;
        }
        while self.entries.len() > KEPT {
            self.entries.pop_front();
        }
        self.scroll = self.scroll.min(self.furthest());
    }

    /// One entry of every kind, for the tour of the screens.
    pub(crate) fn stage_demo(&mut self, now: u64) {
        let entries = [
            (CalloutKind::UnitReady, "Conscript Infantry Squad ready"),
            (CalloutKind::SectorCaptured, "Captured: Fuel Point"),
            (CalloutKind::Artillery, "Artillery on Combat Engineers"),
            (CalloutKind::SquadLost, "Squad lost: Combat Engineers"),
            (CalloutKind::EnemyVehicleDestroyed, "Enemy destroyed: Panzer IV Ausf. J"),
        ];
        for (kind, text) in entries {
            self.push(now, kind, text.to_string(), (0.0, 0.0));
        }
    }

    fn furthest(&self) -> usize {
        self.entries.len().saturating_sub(ROWS)
    }

    /// Scroll `rows` towards the older entries (negative: the newer).
    fn scroll_by(&mut self, rows: i32) {
        self.scroll = self.scroll.saturating_add_signed(rows as isize).min(self.furthest());
    }

    /// The entry in row `row`, 0 at the bottom.
    fn row(&self, row: usize) -> Option<&Callout> {
        self.entries.iter().rev().nth(self.scroll + row)
    }

    /// Write down what happened since the last look.
    fn update(&mut self, world: &SimWorld, viewer: Viewer) {
        let before = self.look.take();
        if before.as_ref().is_some_and(|b| b.tick == world.tick && b.seed == world.seed && b.viewer == viewer) {
            self.look = before;
            return;
        }
        // Another match, a rewound replay, or other eyes: what was written is not theirs.
        let same = before.as_ref().is_some_and(|b| b.seed == world.seed && b.tick <= world.tick && b.viewer == viewer);
        if !same {
            self.clear();
        }
        let now = Look::at(world, viewer);
        let watched = before.filter(|b| same && world.tick - b.tick <= WATCHED_GAP_TICKS);
        if let Some(before) = &watched {
            self.note_losses(before, &now);
            self.note_upgrades(world, viewer);
        }
        self.note_events(world, viewer, watched.map(|b| b.tick));
        self.note_incoming(world, viewer);
        self.look = Some(now);
    }

    fn note_losses(&mut self, before: &Look, now: &Look) {
        let mut left: Vec<u32> = now
            .lost
            .iter()
            .enumerate()
            .map(|(i, lost)| lost.saturating_sub(before.lost.get(i).copied().unwrap_or(0)))
            .collect();
        for squad in before.squads.iter().filter(|(id, _)| !now.squads.contains_key(id)).map(|(_, squad)| squad) {
            // One that merged, left the map or was handed over is gone too, but not lost.
            let Some(lost) = left.get_mut(usize::from(squad.owner)).filter(|lost| **lost > 0) else { continue };
            *lost -= 1;
            if !squad.in_sight {
                continue;
            }
            let name = &squad.name;
            let (kind, text) = match (now.viewer.team.map(|t| t == squad.team), squad.vehicle) {
                (Some(true), false) => (CalloutKind::SquadLost, format!("Squad lost: {name}")),
                (Some(true), true) => (CalloutKind::VehicleLost, format!("Vehicle lost: {name}")),
                (Some(false), false) => (CalloutKind::EnemyWiped, format!("Enemy wiped: {name}")),
                (Some(false), true) => (CalloutKind::EnemyVehicleDestroyed, format!("Enemy destroyed: {name}")),
                (None, false) => (CalloutKind::SquadLost, format!("Squad wiped: {name}")),
                (None, true) => (CalloutKind::VehicleLost, format!("Destroyed: {name}")),
            };
            self.push(now.tick, kind, text, (squad.x, squad.z));
        }
    }

    /// The sim tells of an upgrade on its own tick only, so at a fast replay speed, with
    /// several ticks to a frame, some are missed.
    fn note_upgrades(&mut self, world: &SimWorld, viewer: Viewer) {
        for event in &world.last_voice_events {
            let VoiceTriggerEvent::UpgradeComplete { owner, upgrade_name, x, z, .. } = event else { continue };
            if viewer.team.is_none() || *owner == viewer.player {
                self.push(world.tick, CalloutKind::Upgrade, format!("Upgrade complete: {upgrade_name}"), (*x, *z));
            }
        }
    }

    /// The sim's own list of events. The viewer's side of it reaches back to before the log
    /// was started; the enemy's is only listed while it can be checked against the fog.
    fn note_events(&mut self, world: &SimWorld, viewer: Viewer, watched_from: Option<u64>) {
        let seen = self.last_event;
        for event in world.events.iter().filter(|e| e.id > seen) {
            self.last_event = self.last_event.max(event.id);
            let at = (event.x, event.z);
            let own = viewer.team.is_none_or(|t| t == event.team);
            let (kind, text) = match event.kind {
                SimEventKind::PointCaptured if own => {
                    (CalloutKind::SectorCaptured, format!("{} captured", point_name(world, at)))
                }
                SimEventKind::PointCaptured => {
                    let live = watched_from.is_some_and(|from| event.tick >= from);
                    let in_sight = viewer.team.is_some_and(|t| world.is_point_visible_to_team(t, event.x, event.z));
                    // Losing it is an event of its own.
                    let was_ours = world.events.iter().any(|e| {
                        e.kind == SimEventKind::PointLost && e.tick == event.tick && (e.x, e.z) == at
                    });
                    if !live || !in_sight || was_ours {
                        continue;
                    }
                    (CalloutKind::SectorLost, format!("Enemy took {}", point_name(world, at).to_lowercase()))
                }
                // For one who sees everything the other side's capture says it already.
                SimEventKind::PointLost if own && viewer.team.is_some() => {
                    (CalloutKind::SectorLost, format!("{} lost", point_name(world, at)))
                }
                SimEventKind::SquadReady if own => (CalloutKind::UnitReady, event.label.clone()),
                SimEventKind::UnitReady | SimEventKind::BuildingComplete if own => {
                    let label = event.label.trim_end_matches('!');
                    match tech_researcher(world, event) {
                        Some(owner) => {
                            let text = tech_line(viewer, owner, event.team, label);
                            // A player reaches it once a match: the same words again are
                            // another ally's, moments later.
                            if self.entries.iter().any(|e| e.text == text) {
                                continue;
                            }
                            (CalloutKind::Upgrade, text)
                        }
                        None => (CalloutKind::Upgrade, label.to_string()),
                    }
                }
                _ => continue,
            };
            self.push(event.tick, kind, text, at);
        }
    }

    fn note_incoming(&mut self, world: &SimWorld, viewer: Viewer) {
        // The squad in danger that is nearest to the middle of it.
        let threatened = |shooter: TeamId, x: f32, z: f32, reach: f32| {
            world
                .squads
                .values()
                .filter(|sq| sq.models > 0 && sq.team != shooter && viewer.team.is_none_or(|t| t == sq.team))
                .map(|sq| (sq, (sq.x - x).hypot(sq.z - z)))
                .filter(|(_, d)| *d <= reach)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(sq, _)| (sq.display_name.clone(), sq.x, sq.z))
        };
        let shells = world
            .grenades
            .iter()
            .filter(|g| g.fuse_total >= SHELL_MIN_FLIGHT_SECS && falls_from_offmap(g))
            // #90: a mortar is not "artillery".
            .filter(|g| crate::munitions::is_heavy_barrage_round(world, g))
            .map(|g| (CalloutKind::Artillery, g.owner_team, g.target_x, g.target_z, SHELL_DANGER_M));
        let strikes = world
            .active_directional_strikes()
            .iter()
            .map(|s| (CalloutKind::AirStrike, s.team, s.x, s.z, s.corridor_len_m * 0.5 + PLANE_DANGER_M));
        let loiters = world.m57.loiters.iter().map(|l| {
            let radius = poz2_sim::commanders::loiter_strikes::ability_loiter_radius(&l.ability).unwrap_or(0.0);
            (CalloutKind::AirStrike, l.team, l.x, l.z, radius + PLANE_DANGER_M)
        });
        let hits: Vec<_> = shells
            .chain(strikes)
            .chain(loiters)
            .filter_map(|(kind, team, x, z, reach)| Some((kind, threatened(team, x, z, reach)?)))
            .collect();
        let now = world.tick;
        self.warned.retain(|w| now.saturating_sub(w.tick) <= WARNING_PAUSE_TICKS);
        for (kind, (name, x, z)) in hits {
            let known = self.warned.iter_mut().find(|w| w.kind == kind && (w.x - x).hypot(w.z - z) <= WARNING_SPOT_M);
            if let Some(known) = known {
                known.tick = now;
                continue;
            }
            self.warned.push(Warned { kind, x, z, tick: now });
            let what = if kind == CalloutKind::Artillery { "Artillery" } else { "Air strike" };
            self.push(now, kind, format!("{what} incoming: {name}"), (x, z));
        }
    }
}

/// Who finished the research `event` tells of (a Battle Phase, weapon racks, grenades), which
/// the sim places on their headquarters.
fn tech_researcher(world: &SimWorld, event: &SimEvent) -> Option<PlayerId> {
    let home = |p: &&poz2_sim::PlayerState| p.team == event.team && (p.hq_x, p.hq_z) == (event.x, event.z);
    (event.kind == SimEventKind::UnitReady).then(|| world.players.iter().find(home).map(|p| p.id))?
}

/// The line for research `label` that `owner` of `team` finished: an ally's says so.
fn tech_line(viewer: Viewer, owner: PlayerId, team: TeamId, label: &str) -> String {
    match viewer.team {
        None => format!("Team {}: {label}", team + 1),
        Some(_) if owner == viewer.player => label.to_string(),
        Some(_) => format!("Ally: {label}"),
    }
}

/// What stands at a captured point's place.
fn point_name(world: &SimWorld, (x, z): (f32, f32)) -> &'static str {
    let near = |p: &&poz2_sim::CapturePoint| (p.x - x).hypot(p.z - z);
    match world.points.iter().min_by(|a, b| near(a).total_cmp(&near(b))).map(|p| p.kind) {
        Some(PointKind::Victory) => "Victory point",
        Some(PointKind::Fuel) => "Fuel point",
        Some(PointKind::Munition) => "Munitions point",
        Some(PointKind::Strategic) | None => "Strategic point",
    }
}

// ---------------------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------------------

#[derive(Component)]
struct LogPanel;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum LogButton {
    /// Beside the event feed while the log is closed.
    Open,
    Close,
    Older,
    Newer,
    /// An entry, counted from the bottom.
    Entry(usize),
}

#[derive(Component, Debug, Clone, Copy)]
enum LogText {
    Time(usize),
    Line(usize),
}

const HEADER_BG: Color = Color::srgba(1.0, 1.0, 1.0, 0.05);
const HOVER_BG: Color = Color::srgba(1.0, 1.0, 1.0, 0.12);

fn spawn_label(parent: &mut ChildSpawnerCommands, text: &str, size: f32, color: Color, width: Option<f32>, role: impl Bundle) {
    // Only the times stand in a column, and those end under each other.
    let justify = if width.is_some() { Justify::Right } else { Justify::Left };
    let width = width.map_or(Val::Auto, Val::Px);
    parent.spawn((
        Text::new(text),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::new(justify, LineBreak::NoWrap),
        Node { width, flex_shrink: 0.0, ..default() },
        Face::Strong,
        FocusPolicy::Pass,
        Pickable::IGNORE,
        role,
    ));
}

fn spawn_small_button(parent: &mut ChildSpawnerCommands, button: LogButton, label: &str, width: f32) {
    parent
        .spawn((
            Button,
            button,
            ThemedButton::Tool,
            Node {
                width: Val::Px(width),
                height: Val::Px(18.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(ROW_BG),
        ))
        .with_children(|b| spawn_label(b, label, 13.0, PAPER, None, ()));
}

/// The caption of [`LogButton::Open`].
#[derive(Component)]
struct OpenLabel;

fn spawn_callout_log(mut commands: Commands) {
    commands
        .spawn((
            LogPanel,
            (HudWindow, DarkGround, Skin::Room),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(LEFT_PX),
                bottom: Val::Px(BOTTOM_PX),
                width: Val::Px(WIDTH_PX),
                height: Val::Px(HEIGHT_PX),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                // The steel frame lies over the foot.
                padding: UiRect { bottom: Val::Px(5.0), ..UiRect::all(Val::Px(1.0)) },
                overflow: Overflow::clip(),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            FollowsMinimap::StandsOn,
            Interaction::default(),
            FocusPolicy::Block,
        ))
        .with_children(|panel| {
            panel
                .spawn((
                    Node {
                        height: Val::Px(HEADER_H),
                        flex_shrink: 0.0,
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(0.0)),
                        column_gap: Val::Px(3.0),
                        ..default()
                    },
                    BackgroundColor(HEADER_BG),
                    crate::ui_chrome::NoChrome,
                ))
                .with_children(|header| {
                    spawn_label(header, "BATTLE LOG", 14.0, GOLD, None, ());
                    header.spawn(Node { flex_grow: 1.0, ..default() });
                    spawn_small_button(header, LogButton::Older, "OLDER", 46.0);
                    spawn_small_button(header, LogButton::Newer, "NEWER", 48.0);
                    spawn_small_button(header, LogButton::Close, "X", 20.0);
                });
            panel
                .spawn(Node { flex_grow: 1.0, flex_direction: FlexDirection::ColumnReverse, ..default() })
                .with_children(|list| {
                    for row in 0..ROWS {
                        list.spawn((
                            Button,
                            LogButton::Entry(row),
                            // The stripe down its left is the colour of the news.
                            OwnPaint,
                            crate::ui_chrome::NoChrome,
                            Node {
                                height: Val::Px(ROW_H),
                                flex_shrink: 0.0,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(5.0),
                                padding: UiRect::left(Val::Px(4.0)),
                                border: UiRect::left(Val::Px(3.0)),
                                overflow: Overflow::clip(),
                                display: Display::None,
                                ..default()
                            },
                            BackgroundColor(Color::NONE),
                            BorderColor::all(Color::NONE),
                        ))
                        .with_children(|entry| {
                            spawn_label(entry, "", 13.0, MUTED, Some(32.0), LogText::Time(row));
                            spawn_label(entry, "", 13.0, MUTED, None, LogText::Line(row));
                        });
                    }
                });
        });
    commands
        .spawn((
            Button,
            LogButton::Open,
            HudWindow,
            DarkGround,
            ThemedButton::Pill,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(LEFT_PX + WIDTH_PX + 4.0),
                bottom: Val::Px(BOTTOM_PX),
                width: Val::Px(56.0),
                height: Val::Px(22.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
            FollowsMinimap::StandsOn,
        ))
        .with_children(|b| spawn_label(b, "LOG", 13.0, PAPER, None, OpenLabel));
}

fn collect_callouts(
    sim: Res<SimResource>,
    hud: Option<Res<ObserverHud>>,
    lobby: Option<Res<LobbyState>>,
    mut log: ResMut<CalloutLog>,
) {
    if !in_match(lobby.as_deref()) {
        return;
    }
    let mode = hud.map_or(ViewerMode::Player, |hud| hud.mode);
    let viewer = Viewer::of(&sim, mode);
    log.bypass_change_detection().update(&sim.world, viewer);
}

/// Start every match with the list or the popups, whichever the Options say, and follow the
/// option when it is changed during one.
fn follow_log_option(
    sim: Res<SimResource>,
    lobby: Option<Res<LobbyState>>,
    options: Option<Res<GameOptions>>,
    mut log: ResMut<CalloutLog>,
    mut followed: Local<Option<(u64, bool)>>,
) {
    if !in_match(lobby.as_deref()) {
        *followed = None;
        return;
    }
    let opens = options.is_some_and(|o| o.battle_log_open);
    let now = Some((sim.world.seed, opens));
    if *followed != now {
        *followed = now;
        log.open = opens;
    }
}

/// The keys, the wheel and the buttons.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drive_callout_log(
    keys: Res<ButtonInput<KeyCode>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    lobby: Option<Res<LobbyState>>,
    mut wheel: MessageReader<MouseWheel>,
    mut log: ResMut<CalloutLog>,
    mut ctrl: ResMut<PlayerControlState>,
    mut camera: Query<&mut RtsCamera>,
    mut sfx: MessageWriter<GameSfx>,
    pressed: Query<(&LogButton, &Interaction), Changed<Interaction>>,
    hovered: Query<&Interaction, Or<(With<LogButton>, With<LogPanel>)>>,
) {
    let turned: f32 = wheel.read().map(|e| e.y).sum();
    if !in_match(lobby.as_deref()) {
        return;
    }
    let over = hovered.iter().any(|i| *i != Interaction::None);
    claim_ui_pointer(&mut ctrl, over);
    if bare_key(&keys, LOG_KEY, keybinds.as_deref(), chat.as_deref()) {
        log.open = !log.open;
    }
    if over && turned != 0.0 {
        log.scroll_by(turned.signum() as i32 * turned.abs().ceil() as i32);
    }
    for (button, _) in pressed.iter().filter(|(_, i)| **i == Interaction::Pressed) {
        sfx.write(GameSfx::UiClick);
        match *button {
            LogButton::Open => log.open = true,
            LogButton::Close => log.open = false,
            LogButton::Older => log.scroll_by(ROWS as i32),
            LogButton::Newer => log.scroll_by(-(ROWS as i32)),
            LogButton::Entry(row) => {
                if let (Some(entry), Ok(mut camera)) = (log.row(row), camera.single_mut()) {
                    jump_to(&mut camera, entry);
                }
            }
        }
    }
}

fn jump_to(camera: &mut RtsCamera, entry: &Callout) {
    let within = |v: f32, half: f32| if half > 0.0 { v.clamp(-half, half) } else { v };
    camera.focus.x = within(entry.x, camera.bounds_half_x);
    camera.focus.z = within(entry.z, camera.bounds_half_z);
}

#[allow(clippy::type_complexity)]
fn paint_callout_log(
    log: Res<CalloutLog>,
    lobby: Option<Res<LobbyState>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    mut label: Query<&mut Text, (With<OpenLabel>, Without<LogText>)>,
    mut panel: Query<&mut Node, (With<LogPanel>, Without<LogButton>, Without<EventFeedContainer>)>,
    mut feed: Query<&mut Node, (With<EventFeedContainer>, Without<LogButton>, Without<LogPanel>)>,
    mut buttons: Query<(&LogButton, &Interaction, &mut Node, &mut BackgroundColor, Option<&mut BorderColor>, Option<&PaintedBox>)>,
    mut texts: Query<(&LogText, &mut Text, &mut TextColor)>,
) {
    let shown = in_match(lobby.as_deref());
    let open = shown && log.open;
    for mut node in &mut panel {
        set_display(&mut node, open);
    }
    for mut node in &mut feed {
        set_display(&mut node, !log.open);
    }
    for (button, interaction, mut node, mut fill, edge, painted) in &mut buttons {
        let entry = if let LogButton::Entry(row) = *button { log.row(row) } else { None };
        let visible = match button {
            LogButton::Open => shown && !log.open,
            LogButton::Entry(_) => entry.is_some(),
            _ => true,
        };
        set_display(&mut node, visible);
        if let Some(painted) = painted {
            painted.give(&mut fill, button_hover_style(ROW_BG, STEEL_EDGE, *interaction).0);
        } else {
            fill.set_if_neq(BackgroundColor(if *interaction == Interaction::None { Color::NONE } else { HOVER_BG }));
        }
        if let (Some(entry), Some(mut edge)) = (entry, edge) {
            edge.set_if_neq(BorderColor::all(entry.kind.color()));
        }
    }
    if !open {
        // The key opens the log only while no order has it.
        let caption = if key_is_free(LOG_KEY, keybinds.as_deref()) { "LOG [J]" } else { "LOG" };
        for mut text in label.iter_mut().filter(|text| text.0 != caption) {
            text.0 = caption.to_string();
        }
        return;
    }
    for (role, mut text, mut color) in &mut texts {
        let (LogText::Time(row) | LogText::Line(row)) = *role;
        let Some(entry) = log.row(row) else { continue };
        let (want, tint) = match role {
            LogText::Time(_) => (mmss_from_tick(entry.tick), MUTED),
            LogText::Line(_) => (clip_chars(&entry.text, TEXT_CHARS), entry.kind.color()),
        };
        crate::observer_hud::set_text(&mut text, &mut color, want, tint);
    }
}

pub struct CalloutLogPlugin;

impl Plugin for CalloutLogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CalloutLog>().add_systems(Startup, spawn_callout_log).add_systems(
            Update,
            (collect_callouts, follow_log_option, drive_callout_log, paint_callout_log)
                .chain()
                .after(crate::gui::handle_command_gui_clicks)
                .before(handle_player_rts_input)
                .run_if(resource_exists::<SimResource>),
        );
    }
}

#[cfg(test)]
mod tests {
    use poz2_sim::{ActiveGrenade, ArmyStatsDb, Faction, GrenadePayload, MatchSetup, SquadRole, UnitTypeMatchStats};

    use super::*;
    use crate::FogPov;
    use crate::gui::m31_lane_c_hud_tests::sim_resource;
    use crate::ui_button::{Button, Interaction};
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, spawn_screen, ui_app, with};

    const PLAYER: Viewer = Viewer { team: Some(0), player: 0 };
    const EVERYTHING: Viewer = Viewer { team: None, player: 0 };
    /// Out of sight of everything the tests put on the map.
    const FAR: (f32, f32) = (0.0, 110.0);

    /// A 2v2 on flat ground, nobody but the headquarters there.
    fn battle() -> SimWorld {
        let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw];
        let players = (0..4u8).map(|i| (i % 2, armies[usize::from(i)])).collect();
        let map = crate::fog::tests::flat_map();
        let mut world = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &MatchSetup { seed: 5, players });
        world.squads.clear();
        world.events.clear();
        world
    }

    fn put(world: &mut SimWorld, player: PlayerId, role: SquadRole, (x, z): (f32, f32)) -> SquadId {
        let id = world.spawn_squad(player, role).expect("a squad");
        let squad = world.squads.get_mut(&id).unwrap();
        (squad.x, squad.z) = (x, z);
        squad.target_pos = None;
        squad.waypoints.clear();
        // "Ready", which is news of its own.
        world.events.clear();
        id
    }

    /// Take `id` off the map as the sim does with the dead.
    fn kill(world: &mut SimWorld, id: SquadId) {
        let squad = world.squads.remove(&id).unwrap();
        let stats = &mut world.match_stats.players[usize::from(squad.owner)].unit_stats;
        let row = UnitTypeMatchStats::new(&squad.display_name, squad.role, false);
        stats.entry(squad.display_name.clone()).or_insert(row).lost += 1;
    }

    fn event(world: &mut SimWorld, team: TeamId, kind: SimEventKind, label: &str, (x, z): (f32, f32)) {
        let id = world.events.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        world.events.push(SimEvent { id, tick: world.tick, team, kind, label: label.into(), x, z });
    }

    /// A round of an off-map artillery call-in.
    fn shell(team: TeamId, (x, z): (f32, f32)) -> ActiveGrenade {
        ActiveGrenade {
            // The sim launches them 20 m short, for no squad.
            start_x: x - 20.0,
            start_z: z,
            source_name: "Sector Artillery".into(),
            source_role: SquadRole::LineInfantry,
            ..mortar_shell(team, (x, z))
        }
    }

    fn mortar_shell(team: TeamId, (x, z): (f32, f32)) -> ActiveGrenade {
        ActiveGrenade {
            id: 1,
            owner_team: team,
            start_x: 90.0,
            start_z: 0.0,
            target_x: x,
            target_z: z,
            fuse_total: 3.0,
            fuse_remaining: 3.0,
            payload: GrenadePayload::Blast,
            source_player: team,
            source_name: "mortar".into(),
            source_role: SquadRole::Mortar,
            source_mortar: true,
            source_squad: None,
        }
    }

    fn watching(world: &SimWorld, viewer: Viewer) -> CalloutLog {
        let mut log = CalloutLog::default();
        log.update(world, viewer);
        log
    }

    fn next(log: &mut CalloutLog, world: &mut SimWorld, viewer: Viewer) {
        world.tick += 1;
        log.update(world, viewer);
    }

    fn kinds(log: &CalloutLog) -> Vec<CalloutKind> {
        log.entries.iter().map(|e| e.kind).collect()
    }

    #[test]
    fn losses_on_both_sides_are_listed_where_they_fell() {
        let mut world = battle();
        let mine = put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let ally = put(&mut world, 2, SquadRole::LightTank, (4.0, 3.0));
        let seen = put(&mut world, 1, SquadRole::LineInfantry, (12.0, 0.0));
        let tank = put(&mut world, 3, SquadRole::LightTank, (14.0, 5.0));
        assert!(world.is_squad_visible_to_team(seen, 0) && world.is_squad_visible_to_team(tank, 0));
        let mut log = watching(&world, PLAYER);
        assert!(log.entries.is_empty(), "standing there is no news");
        for id in [seen, tank, ally, mine] {
            kill(&mut world, id);
            next(&mut log, &mut world, PLAYER);
        }
        use CalloutKind::*;
        assert_eq!(kinds(&log), [EnemyWiped, EnemyVehicleDestroyed, VehicleLost, SquadLost]);
        let places: Vec<_> = log.entries.iter().map(|e| (e.x, e.z)).collect();
        assert_eq!(places, [(12.0, 0.0), (14.0, 5.0), (4.0, 3.0), (0.0, 0.0)]);
        assert_eq!(log.row(0).unwrap().kind, SquadLost, "the newest is at the bottom");
    }

    /// Fog of war: the end of a squad nobody saw is not told, in any way.
    #[test]
    fn an_unseen_enemy_dies_in_silence() {
        let mut world = battle();
        put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let hidden = put(&mut world, 1, SquadRole::LineInfantry, FAR);
        assert!(!world.is_squad_visible_to_team(hidden, 0));
        let mut log = watching(&world, PLAYER);
        let mut all = watching(&world, EVERYTHING);
        kill(&mut world, hidden);
        world.tick += 1;
        log.update(&world, PLAYER);
        all.update(&world, EVERYTHING);
        assert!(log.entries.is_empty(), "{:?}", log.entries);
        assert_eq!(kinds(&all), [CalloutKind::SquadLost], "a caster without fog is told");
    }

    /// Merged, retreated off the map or handed to an ally: gone, but nobody died.
    #[test]
    fn a_squad_that_leaves_is_not_lost() {
        let mut world = battle();
        let id = put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let mut log = watching(&world, PLAYER);
        world.squads.remove(&id);
        next(&mut log, &mut world, PLAYER);
        assert!(log.entries.is_empty());
    }

    #[test]
    fn the_sims_own_fighting_reaches_the_log() {
        let mut world = battle();
        for i in 0..5 {
            put(&mut world, 0, SquadRole::LineInfantry, (0.0, i as f32 * 5.0 - 10.0));
        }
        put(&mut world, 1, SquadRole::Pioneer, (14.0, 0.0));
        let mut log = watching(&world, PLAYER);
        for _ in 0..SIM_TICK_HZ * 90 {
            world.step();
            log.update(&world, PLAYER);
            if kinds(&log).contains(&CalloutKind::EnemyWiped) {
                break;
            }
        }
        let entry = log.entries.iter().find(|e| e.kind == CalloutKind::EnemyWiped).expect("they beat one squad");
        assert_eq!(entry.tick, world.tick);
    }

    #[test]
    fn sectors_change_hands_as_far_as_the_viewer_can_see() {
        let mut world = battle();
        put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let near = (5.0, 0.0);
        assert!(world.is_point_visible_to_team(0, near.0, near.1) && !world.is_point_visible_to_team(0, FAR.0, FAR.1));
        let mut log = watching(&world, PLAYER);
        world.tick += 1;
        event(&mut world, 0, SimEventKind::PointCaptured, "", near);
        event(&mut world, 1, SimEventKind::PointCaptured, "", near);
        event(&mut world, 1, SimEventKind::PointCaptured, "", FAR);
        event(&mut world, 1, SimEventKind::PointLost, "", FAR);
        log.update(&world, PLAYER);
        assert_eq!(kinds(&log), [CalloutKind::SectorCaptured, CalloutKind::SectorLost]);
        assert!(log.entries.iter().all(|e| (e.x, e.z) == near), "nothing from the dark");

        // Ours is taken: one entry, though the sim tells of both halves, and in the fog too.
        world.tick += 1;
        event(&mut world, 0, SimEventKind::PointLost, "", FAR);
        event(&mut world, 1, SimEventKind::PointCaptured, "", FAR);
        log.update(&world, PLAYER);
        assert_eq!(log.entries.len(), 3);
        assert!(log.entries[2].text.ends_with(" lost"));
    }

    #[test]
    fn only_friendly_units_and_upgrades_are_announced() {
        let mut world = battle();
        let mut log = watching(&world, PLAYER);
        world.tick += 1;
        event(&mut world, 0, SimEventKind::SquadReady, "Conscripts ready", (1.0, 1.0));
        event(&mut world, 1, SimEventKind::SquadReady, "Grenadiers ready", (2.0, 2.0));
        event(&mut world, 1, SimEventKind::BuildingComplete, "Bunker!", (2.0, 2.0));
        let upgrade = |owner: PlayerId, name: &str| VoiceTriggerEvent::UpgradeComplete {
            squad_id: 1,
            owner,
            team: owner % 2,
            upgrade_name: name.into(),
            x: 3.0,
            z: 4.0,
        };
        world.last_voice_events = vec![upgrade(1, "Panzerschreck"), upgrade(0, "PPSh")];
        log.update(&world, PLAYER);
        let lines: Vec<_> = log.entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(lines, ["Upgrade complete: PPSh", "Conscripts ready"]);
    }

    /// Where the enemy aims is not known until it lands: the warning names the squad in
    /// danger and stands on it, once for a whole barrage.
    #[test]
    fn a_barrage_is_one_warning_on_the_squad_in_danger() {
        let mut world = battle();
        put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let mut log = watching(&world, PLAYER);
        world.grenades = vec![shell(1, (9.0, 0.0)), shell(1, FAR), shell(0, (1.0, 0.0))];
        for _ in 0..40 {
            next(&mut log, &mut world, PLAYER);
        }
        assert_eq!(kinds(&log), [CalloutKind::Artillery]);
        assert_eq!((log.entries[0].x, log.entries[0].z), (0.0, 0.0), "not where the guns aim");

        // After a long pause it is news again. A tank gun's shell never is.
        world.grenades.clear();
        for _ in 0..=WARNING_PAUSE_TICKS + 1 {
            next(&mut log, &mut world, PLAYER);
        }
        world.grenades = vec![ActiveGrenade { fuse_total: 0.4, ..shell(1, (0.0, 0.0)) }];
        next(&mut log, &mut world, PLAYER);
        assert_eq!(log.entries.len(), 1);
        world.grenades = vec![shell(1, (0.0, 0.0))];
        next(&mut log, &mut world, PLAYER);
        assert_eq!(log.entries.len(), 2);
    }

    /// Mortars, infantry guns and howitzers on the map: the player sees their shells land.
    #[test]
    fn a_gun_on_the_map_is_never_announced() {
        let mut world = battle();
        put(&mut world, 0, SquadRole::LineInfantry, (0.0, 0.0));
        let mut log = watching(&world, PLAYER);
        let mut all = watching(&world, EVERYTHING);
        let gun = put(&mut world, 1, SquadRole::Mortar, (50.0, 0.0));
        let from = |role, name: &str, payload| ActiveGrenade {
            source_role: role,
            source_name: name.into(),
            source_squad: Some(gun),
            payload,
            ..mortar_shell(1, (0.0, 0.0))
        };
        let heavy = || GrenadePayload::Shell { radius_dm: 60, damage: 80 };
        world.grenades = vec![
            mortar_shell(1, (0.0, 0.0)),
            from(SquadRole::Mortar, "GrW 34 Mortar Team", GrenadePayload::Blast),
            from(SquadRole::Mortar, "GrW 34 Mortar Team", heavy()),
            from(SquadRole::AtGun, "le.IG 18 Infantry Support Gun", heavy()),
            from(SquadRole::RocketArtillery, "Panzerwerfer 42", heavy()),
        ];
        next(&mut log, &mut world, PLAYER);
        all.update(&world, EVERYTHING);
        assert!(log.entries.is_empty(), "{:?}", log.entries);
        assert!(all.entries.is_empty(), "{:?}", all.entries);

        // Fired for real, too: a mortar shells the squad its own infantry sees.
        world.grenades.clear();
        let mut fired = false;
        put(&mut world, 1, SquadRole::LineInfantry, (24.0, 0.0));
        for _ in 0..SIM_TICK_HZ * 60 {
            world.step();
            fired |= world.grenades.iter().any(|g| g.source_mortar);
            log.update(&world, PLAYER);
        }
        assert!(fired, "the mortar fired");
        assert!(!kinds(&log).contains(&CalloutKind::Artillery), "{:?}", log.entries);
    }

    /// Every player's Battle Phase is an event of the whole team: two of them a second apart
    /// were the same line twice.
    #[test]
    fn a_battle_phase_is_one_line_and_says_whose_it_is() {
        let mut world = battle();
        // Player 2 is the ally; give them two so that both reach it.
        let phase = "BATTLE PHASE 1 REACHED!";
        let home = |world: &SimWorld, p: usize| (world.players[p].hq_x, world.players[p].hq_z);
        assert_ne!(home(&world, 0), home(&world, 2));
        let mut log = watching(&world, PLAYER);
        let mut caster = watching(&world, EVERYTHING);
        for player in [0, 2, 0, 2, 1, 3] {
            let at = home(&world, player);
            for _ in 0..SIM_TICK_HZ {
                world.tick += 1;
                log.update(&world, PLAYER);
            }
            event(&mut world, (player % 2) as TeamId, SimEventKind::UnitReady, phase, at);
            log.update(&world, PLAYER);
            caster.update(&world, EVERYTHING);
        }
        let lines = |log: &CalloutLog| log.entries.iter().map(|e| e.text.clone()).collect::<Vec<_>>();
        assert_eq!(lines(&log), ["BATTLE PHASE 1 REACHED", "Ally: BATTLE PHASE 1 REACHED"]);
        assert_eq!(lines(&caster), ["Team 1: BATTLE PHASE 1 REACHED", "Team 2: BATTLE PHASE 1 REACHED"]);
        // The next phase is news.
        let at = home(&world, 0);
        world.tick += 1;
        event(&mut world, 0, SimEventKind::UnitReady, "BATTLE PHASE 2 REACHED!", at);
        log.update(&world, PLAYER);
        assert_eq!(lines(&log).last().unwrap(), "BATTLE PHASE 2 REACHED");
        assert!(lines(&log).iter().all(|l| l.chars().count() <= TEXT_CHARS));
    }

    /// Another match, a rewound replay or another point of view: what the log says must not
    /// outlive the eyes it was seen with.
    #[test]
    fn the_log_starts_over_with_other_eyes_or_another_match() {
        let filled = |world: &mut SimWorld| {
            let mut log = watching(world, EVERYTHING);
            let id = put(world, 1, SquadRole::LineInfantry, FAR);
            next(&mut log, world, EVERYTHING);
            kill(world, id);
            next(&mut log, world, EVERYTHING);
            assert_eq!(log.entries.len(), 1);
            log
        };
        let mut world = battle();
        let mut log = filled(&mut world);
        next(&mut log, &mut world, PLAYER);
        assert!(log.entries.is_empty(), "back under the fog");

        let mut log = filled(&mut world);
        world.tick -= 2;
        log.update(&world, EVERYTHING);
        assert!(log.entries.is_empty(), "rewound");

        let mut log = filled(&mut world);
        log.open = false;
        world.seed += 1;
        next(&mut log, &mut world, EVERYTHING);
        assert!(log.entries.is_empty() && !log.open, "a new match empties the list and leaves it as it was");
    }

    /// F7 lifts the fog in a live match. A player's log does not follow.
    #[test]
    fn a_players_log_stays_on_their_own_side() {
        let mut sim = sim_resource(battle());
        for pov in [FogPov::Team0Blue, FogPov::Team1Red, FogPov::ObserverAll] {
            sim.fog_pov = pov;
            assert_eq!(Viewer::of(&sim, ViewerMode::Player).team, Some(0));
        }
        assert_eq!(Viewer::of(&sim, ViewerMode::Replay).team, None);
        sim.fog_pov = FogPov::Team1Red;
        assert_eq!(Viewer::of(&sim, ViewerMode::Spectator).team, Some(1));
    }

    #[test]
    fn reading_older_entries_is_not_disturbed_by_new_ones() {
        let mut log = CalloutLog::default();
        let push = |log: &mut CalloutLog, n: u64| {
            log.push(n, CalloutKind::UnitReady, format!("{n}"), (0.0, 0.0));
        };
        (0..20).for_each(|n| push(&mut log, n));
        log.scroll_by(3);
        assert_eq!(log.row(0).unwrap().tick, 16);
        push(&mut log, 20);
        assert_eq!(log.row(0).unwrap().tick, 16);
        log.scroll_by(1000);
        assert_eq!(log.row(ROWS - 1).unwrap().tick, 0, "the first entry on top");
        log.scroll_by(-1000);
        assert_eq!(log.row(0).unwrap().tick, 20);
        (0..500).for_each(|n| push(&mut log, n));
        assert_eq!(log.entries.len(), KEPT);
    }

    // ----------------------------------------------------------------------- the panel

    fn hud(w: f32, h: f32, watching_a_replay: bool) -> App {
        let mut app = ui_app(w, h);
        let mut sim = crate::observer_hud::tests::four_v_four();
        sim.fog_pov = if watching_a_replay { FogPov::ObserverAll } else { FogPov::Team0Blue };
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = false;
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let minimap = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
        app.insert_resource(sim)
            .insert_resource(lobby)
            .insert_resource(crate::lobby::ReplayPlaybackState { active: watching_a_replay, ..default() })
            .init_resource::<PlayerControlState>()
            .insert_resource(GameOptions { battle_log_open: true, ..GameOptions::default() })
            .add_message::<GameSfx>()
            .add_plugins((CalloutLogPlugin, crate::observer_hud::ObserverHudPlugin));
        app.world_mut().spawn(RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 0.9,
            bounds_half_x: 100.0,
            bounds_half_z: 100.0,
            base_elevation: 0.0,
        });
        spawn_screen(&mut app, |commands, icons| {
            crate::spawn_hud(commands, icons);
            crate::minimap::spawn_minimap_and_tacmap(commands, &minimap, None, None);
            crate::gui::spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
        });
        app
    }

    fn frames(app: &mut App) {
        for _ in 0..4 {
            app.update();
        }
    }

    fn fill(app: &mut App) {
        // The first look is taken; the entries are the test's own from here.
        let mut log = app.world_mut().resource_mut::<CalloutLog>();
        for n in 0..12u32 {
            let text = "Enemy destroyed: Panzerkampfwagen VI Tiger Ausf. E".to_string();
            log.push(8 * 5000, CalloutKind::EnemyVehicleDestroyed, text, (n as f32 * 10.0, -(n as f32)));
        }
        frames(app);
    }

    fn panel(app: &mut App) -> Option<Rect> {
        let panel = with::<LogPanel>(app)[0];
        rect_of(app.world(), panel)
    }

    fn click(app: &mut App, want: LogButton) {
        let found = with::<LogButton>(app).into_iter().find(|e| app.world().get::<LogButton>(*e) == Some(&want)).unwrap();
        assert!(rect_of(app.world(), found).is_some(), "{want:?} is on screen");
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(found).insert(Interaction::None);
        frames(app);
    }

    fn under(world: &World, mut entity: Entity, root: Entity) -> bool {
        while entity != root {
            let Some(parent) = world.get::<ChildOf>(entity) else { return false };
            entity = parent.parent();
        }
        true
    }

    #[test]
    fn a_click_on_an_entry_takes_the_camera_there() {
        let mut app = hud(1920.0, 1080.0, false);
        fill(&mut app);
        click(&mut app, LogButton::Entry(2));
        let focus = |app: &mut App| app.world_mut().query::<&RtsCamera>().single(app.world()).unwrap().focus;
        assert_eq!((focus(&mut app).x, focus(&mut app).z), (90.0, -9.0));
        click(&mut app, LogButton::Entry(0));
        assert_eq!(focus(&mut app).x, 100.0, "no further than the camera may go");
        click(&mut app, LogButton::Older);
        click(&mut app, LogButton::Entry(0));
        assert_eq!((focus(&mut app).x, focus(&mut app).z), (60.0, -6.0));
    }

    #[test]
    fn the_log_and_the_event_feed_take_turns() {
        let mut app = hud(1920.0, 1080.0, false);
        let feed = |app: &mut App| {
            app.world_mut().query_filtered::<&Node, With<EventFeedContainer>>().single(app.world()).unwrap().display != Display::None
        };
        assert!(panel(&mut app).is_some() && !feed(&mut app));
        crate::observer_hud::tests::press(&mut app, &[LOG_KEY]);
        frames(&mut app);
        assert!(panel(&mut app).is_none() && feed(&mut app));
        click(&mut app, LogButton::Open);
        assert!(panel(&mut app).is_some() && !feed(&mut app));
        click(&mut app, LogButton::Close);
        assert!(panel(&mut app).is_none());

        click(&mut app, LogButton::Open);
        app.world_mut().resource_mut::<LobbyState>().open = true;
        frames(&mut app);
        assert!(panel(&mut app).is_none(), "not over the menu");
    }

    /// #126: the button names J only where J opens the log. In WASD Camera it is a grid key.
    #[test]
    fn the_button_names_its_key_only_while_the_key_opens_the_log() {
        use crate::keybinds::{HotkeyPreset, KeyAction, KeyChord, KeybindConfig, preset_bindings};
        let mut app = hud(1920.0, 1080.0, false);
        let caption = |app: &mut App| {
            frames(app);
            let label = with::<OpenLabel>(app)[0];
            assert!(rect_of(app.world(), label).is_some(), "the button shows");
            app.world().get::<Text>(label).unwrap().0.clone()
        };
        let config = |preset| KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() };
        let mut taken = config(HotkeyPreset::Classic);
        let j = KeyChord { key: "KeyJ".into(), ctrl: false, shift: false, alt: false };
        taken.bindings.insert(KeyAction::Stop, j);
        for (config, opens) in [
            (config(HotkeyPreset::GridDefault), true),
            (config(HotkeyPreset::Classic), true),
            (config(HotkeyPreset::WasdCamera), false),
            (taken, false),
        ] {
            let preset = config.preset;
            app.insert_resource(config);
            app.world_mut().resource_mut::<CalloutLog>().open = false;
            assert_eq!(caption(&mut app), if opens { "LOG [J]" } else { "LOG" }, "{preset:?}");
            crate::observer_hud::tests::press(&mut app, &[LOG_KEY]);
            frames(&mut app);
            assert_eq!(panel(&mut app).is_some(), opens, "{preset:?}");
        }
    }

    /// Nor does the row in the Options, which holds for every layout.
    #[test]
    fn the_options_row_of_the_log_names_no_key() {
        let mut app = ui_app(1920.0, 1080.0);
        spawn_screen(&mut app, |commands, _| crate::gui::spawn_options_modal(commands, &GameOptions::default()));
        let rows = with::<Text>(&mut app).into_iter().map(|e| app.world().get::<Text>(e).unwrap().0.clone());
        let rows: Vec<String> = rows.filter(|t| t.starts_with("Battle Log")).collect();
        assert_eq!(rows, ["Battle Log Mode"]);
    }

    /// The Battle Log option says what a match begins with. The key swaps the two either way,
    /// and what it did lasts until the next match or the next change of the option.
    #[test]
    fn the_option_says_what_a_match_begins_with() {
        assert!(!GameOptions::default().battle_log_open, "popups, until the player asks for the list");
        let feed = |app: &mut App| {
            app.world_mut().query_filtered::<&Node, With<EventFeedContainer>>().single(app.world()).unwrap().display != Display::None
        };
        // The list, and not the popups.
        let shown = |app: &mut App| {
            frames(app);
            let log = panel(app).is_some();
            assert_ne!(log, feed(app), "one of the two, never both or neither");
            log
        };
        for listed in [false, true] {
            let mut app = hud(1920.0, 1080.0, false);
            app.insert_resource(GameOptions { battle_log_open: listed, ..GameOptions::default() });
            assert_eq!(shown(&mut app), listed);
            crate::observer_hud::tests::press(&mut app, &[LOG_KEY]);
            assert_eq!(shown(&mut app), !listed, "J swaps them");
            assert_eq!(shown(&mut app), !listed, "and they stay swapped");
            crate::observer_hud::tests::press(&mut app, &[LOG_KEY]);
            assert_eq!(shown(&mut app), listed);

            app.world_mut().resource_mut::<GameOptions>().battle_log_open = !listed;
            assert_eq!(shown(&mut app), !listed, "changed in the pause menu");
            crate::observer_hud::tests::press(&mut app, &[LOG_KEY]);
            assert_eq!(shown(&mut app), listed);
            app.world_mut().resource_mut::<SimResource>().world.seed += 1;
            assert_eq!(shown(&mut app), !listed, "the next match begins as the option says");
        }
    }

    /// Clear of the minimap, the command card, the caster's columns and every other caption
    /// and button, for a player and for the audience.
    #[test]
    fn the_panel_covers_nothing_at_any_size() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            for audience in [false, true] {
                let what = format!("{w}x{h} audience: {audience}");
                let mut app = hud(w, h, audience);
                fill(&mut app);
                let k = app.world().resource::<UiScale>().0;
                let own = with::<LogPanel>(&mut app)[0];
                let log = panel(&mut app).expect("the log shows");
                assert!(log.min.x >= 0.0 && log.min.y >= 0.0 && log.max.x <= w / k && log.max.y <= h / k, "{what}: {log:?}");
                let rows = with::<LogButton>(&mut app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
                assert_eq!(rows.count(), 3 + ROWS, "{what}");

                let map = with::<crate::minimap::MinimapInteractive>(&mut app)
                    .into_iter()
                    .find_map(|e| rect_of(app.world(), e))
                    .expect("the minimap shows");
                assert!(!overlap(log, map), "{what}: {log:?} on the minimap {map:?}");
                let mode = app.world().resource::<ObserverHud>().mode;
                assert_eq!(mode == ViewerMode::Player, !audience, "{what}");
                let mut others = with::<Text>(&mut app);
                others.extend(with::<Button>(&mut app));
                for e in others {
                    let empty = app.world().get::<Text>(e).is_some_and(|t| t.0.trim().is_empty());
                    let Some(rect) = rect_of(app.world(), e).filter(|_| !empty && !under(app.world(), e, own)) else {
                        continue;
                    };
                    let name = crate::ui_chrome_tests::describe(app.world(), e);
                    assert!(!overlap(log, rect), "{what}: {log:?} on {name} {rect:?}");
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
                assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
            }
        }
    }
}
