//! What a saved replay holds, and playing on from any moment of it.
//!
//! The right side of the Replays sheet: the map, the two teams, who won, and whether this build
//! can be trusted to play it back as it happened. *Resume / Take Over* turns the same card into
//! a few choices (a moment, a seat, how good the computer is that plays everybody else) and
//! starts a live match there: the recording is played into a fresh world up to that tick
//! ([`poz2_replay::scrub`]) behind the loading screen, and the seat goes to the player. A match
//! that was left early is resumed the same way, at the moment it stopped.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use bevy::ui::{FocusPolicy, RelativeCursorPosition};
use poz2_net::{faction_is_allied, faction_label};
use poz2_replay::scrub::{ResumePoint, Scrubber};
use poz2_sim::{AiLevel, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, TeamId};

use crate::lobby::war_room::segment;
use crate::lobby::widgets::{button, row, set_color, set_text, text};
use crate::lobby::{
    BRASS, FIELD_BG, GO, GO_EDGE, LOADING_SECS, LobbyButton, LobbyState, MILITARY_BRASS, MUTED, PAPER, ROW_BG, ROW_ON, STEEL_EDGE,
    SavedReplayEntry, ai_level_tier, button_hover_style, scenario_minimap, selected_replay, unix_now,
};
use crate::party_and_ladder::{ago, clock};
use crate::postgame::clip_chars;
use crate::ui_button::Interaction;
use crate::ui_chrome::{Chrome, NoChrome, Plate};
use crate::ui_theme::{Ink, Skin, SteelBox, ThemedButton};

const PANE_W: f32 = 430.0;
const THUMB: f32 = 128.0;
/// A match that was won is taken over this long before its end: there is nothing to play after.
const BEFORE_THE_END: u64 = 30 * SIM_TICK_HZ as u64;
/// The time a frame may spend playing the recording forward, so the window stays alive.
const FRAME_BUDGET: Duration = Duration::from_millis(40);

const GOOD: Color = Color::srgb(0.42, 0.82, 0.46);
const WARN: Color = Color::srgb(1.0, 0.72, 0.22);

/// Where and as whom a live match goes on from a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Takeover {
    pub tick: u64,
    pub seat: PlayerId,
    /// How well the computer plays every other seat.
    pub ai_level: u8,
}

impl Takeover {
    /// The first offer for a replay: the player's own seat, as late as there is a match left.
    pub fn of(entry: &SavedReplayEntry) -> Self {
        let seats = entry.players.len() as PlayerId;
        let own = if entry.local_player_id < seats { entry.local_player_id } else { 0 };
        let seat = if may_take(entry, own) { own } else { (0..seats).find(|s| may_take(entry, *s)).unwrap_or(own) };
        Self { tick: latest(entry), seat, ai_level: AiLevel::DEFAULT }
    }
}

/// Whether a person can play on in `seat`. The side the waves of a co-op match come from only
/// lends them its army; with a person in it the match would take that side for the defenders.
fn may_take(entry: &SavedReplayEntry, seat: PlayerId) -> bool {
    if entry.rules.coop_survival.is_none() {
        return true;
    }
    let team_of = |seat: usize| entry.players.get(seat).map(|(team, _)| *team);
    let person_on = |team: TeamId| {
        (0..entry.players.len()).any(|s| team_of(s) == Some(team) && !entry.computer_players.contains(&(s as PlayerId)))
    };
    team_of(usize::from(seat)) == Some(TeamId::from(!person_on(0) && person_on(1)))
}

/// The last tick a live match can go on from.
fn latest(entry: &SavedReplayEntry) -> u64 {
    if entry.winner.is_some() { entry.total_ticks.saturating_sub(BEFORE_THE_END) } else { entry.total_ticks }
}

fn moment(ticks: u64) -> String {
    let secs = ticks / u64::from(SIM_TICK_HZ);
    if secs >= 3_600 {
        return format!("{}:{:02}:{:02}", secs / 3_600, secs / 60 % 60, secs % 60);
    }
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// `26 Dec 2026`, in universal time.
fn date(unix: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Counted from 1 March of the year 0, so that a leap day is the last of its year.
    let days = unix / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 2 } else { month - 10 };
    let year = era * 400 + year + u64::from(month < 2);
    format!("{day} {} {year}", MONTHS[month as usize])
}

/// `Allies`, `Axis`, or `Team 1` when the armies of a side do not agree on it.
fn side_name(entry: &SavedReplayEntry, team: TeamId) -> String {
    let mut sides = entry.players.iter().filter(|(t, _)| *t == team).map(|(_, army)| faction_is_allied(army.code()));
    match sides.next().flatten() {
        Some(first) if sides.all(|side| side == Some(first)) => if first { "Allies" } else { "Axis" }.into(),
        _ => format!("Team {}", team + 1),
    }
}

fn seat_name(entry: &SavedReplayEntry, seat: usize) -> String {
    match entry.player_names.get(seat).map(|name| name.trim()).filter(|name| !name.is_empty()) {
        Some("CPU") => "Computer".into(),
        Some(name) => crate::player_names::clip_name(name, 17),
        None if entry.computer_players.contains(&(seat as PlayerId)) => "Computer".into(),
        None => format!("Player {}", seat + 1),
    }
}

/// Whether the replay will play out as it did: only the build that recorded it is sure to.
fn build_badge(recorded: &str, here: &str) -> (String, Color) {
    if poz2_version::builds_match(recorded, here) {
        ("Same build".into(), GOOD)
    } else {
        (format!("Recorded on {} \u{2014} older sim may diverge", poz2_version::display_wire(recorded)), WARN)
    }
}

fn outcome(entry: &SavedReplayEntry) -> (String, Color) {
    match entry.winner {
        Some(team) => (format!("{} won", side_name(entry, team)), GO_EDGE),
        None if entry.build.is_empty() => ("Result not recorded".into(), MUTED),
        None => ("Not finished".into(), WARN),
    }
}

// ---------------------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------------------

/// The right side of the Replays sheet, and what is in it.
#[derive(Component)]
pub(crate) struct ReplayDetails;
#[derive(Component)]
pub(crate) struct DetailsBody;

/// The picture of the replay's map.
#[derive(Component)]
pub(crate) struct ReplayThumb;

/// The time line of a takeover. A click or drag on it picks the moment.
#[derive(Component)]
pub(crate) struct TakeoverTrack;
#[derive(Component)]
pub(crate) struct TakeoverFill;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TakeoverButton {
    /// Choose where to take over the replay.
    Open,
    Back,
    /// This many seconds later, or earlier.
    Step(i64),
    Seat(PlayerId),
    AiDown,
    AiUp,
    Start,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TakeoverText {
    Moment,
    AiLevel,
}

pub(crate) fn spawn_replay_details(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            ReplayDetails,
            Node {
                width: Val::Px(PANE_W),
                flex_shrink: 0.0,
                padding: UiRect::all(Val::Px(12.0)),
                overflow: Overflow::clip(),
                ..column(0.0)
            },
            SteelBox::plated(Chrome::Plate(Plate::SteelPanel)),
            BackgroundColor(FIELD_BG),
            BorderColor::all(STEEL_EDGE),
        ))
        .with_children(|pane| {
            pane.spawn((DetailsBody, Node { width: Val::Percent(100.0), flex_grow: 1.0, ..column(8.0) }));
        });
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), ..default() }
}

fn spawn_head(body: &mut ChildSpawnerCommands, entry: &SavedReplayEntry, thumb: Handle<Image>) {
    body.spawn(Node { align_items: AlignItems::FlexStart, ..row(12.0) }).with_children(|head| {
        head.spawn((
            Node {
                width: Val::Px(THUMB + 6.0),
                height: Val::Px(THUMB + 6.0),
                padding: UiRect::all(Val::Px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                flex_shrink: 0.0,
                ..default()
            },
            Skin::Map,
            BackgroundColor(FIELD_BG),
        ))
        .with_children(|frame| {
            frame.spawn((
                ReplayThumb,
                ImageNode { image: thumb, image_mode: NodeImageMode::Stretch, ..default() },
                Node { width: Val::Px(THUMB), height: Val::Px(THUMB), ..default() },
                BackgroundColor(Color::srgb(0.05, 0.07, 0.05)),
                FocusPolicy::Pass,
            ));
        });
        head.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(4.0) }).with_children(|facts| {
            text(facts, &clip_chars(&entry.map_name, 40), 18.0, BRASS, None, ());
            let (pill, tint) = match (entry.damaged, entry.is_autosave) {
                (true, _) => ("Damaged file, plays to where it broke", WARN),
                (_, true) => ("Unsaved autosave", MILITARY_BRASS),
                (_, false) => ("Saved", GOOD),
            };
            text(facts, pill, 13.0, tint, None, ());
            text(facts, &format!("{}  \u{b7}  {}", entry.mode(), moment(entry.total_ticks)), 14.0, PAPER, None, ());
            let when = format!("{}  \u{b7}  {}", date(entry.timestamp_unix), ago(entry.timestamp_unix, unix_now()));
            text(facts, &when, 13.0, MUTED, None, ());
            let (line, tint) = outcome(entry);
            text(facts, &line, 14.0, tint, None, ());
        });
    });
    let (badge, tint) = build_badge(&entry.build, &poz2_version::wire_version());
    body.spawn(row(7.0)).with_children(|line| {
        line.spawn((
            Node { width: Val::Px(9.0), height: Val::Px(9.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
            BackgroundColor(tint),
            NoChrome,
        ));
        text(line, &badge, 13.0, tint, None, BuildBadge);
    });
}

/// The line that says which build recorded the replay.
#[derive(Component)]
pub(crate) struct BuildBadge;

/// Both teams side by side; with `pick`, every seat a person can play in is a button that takes it.
fn spawn_teams(body: &mut ChildSpawnerCommands, entry: &SavedReplayEntry, pick: bool) {
    body.spawn(Node { align_items: AlignItems::FlexStart, ..row(10.0) }).with_children(|teams| {
        for team in [0, 1] {
            teams.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(4.0) }).with_children(|side| {
                let title = format!("TEAM {}  \u{b7}  {}", team + 1, side_name(entry, team).to_uppercase());
                text(side, &title, 12.0, if entry.winner == Some(team) { GO_EDGE } else { MUTED }, None, ());
                for (seat, (_, army)) in entry.players.iter().enumerate().filter(|(_, (t, _))| *t == team) {
                    let (name, army) = (seat_name(entry, seat), faction_label(army.code()));
                    if pick && may_take(entry, seat as PlayerId) {
                        let label = format!("{name}  \u{b7}  {army}");
                        let kind = TakeoverButton::Seat(seat as PlayerId);
                        segment(side, kind, &label, Val::Percent(100.0), 30.0, 16.0);
                        continue;
                    }
                    side.spawn(row(6.0)).with_children(|line| {
                        text(line, &name, 13.0, PAPER, Some(118.0), ());
                        text(line, army, 13.0, MUTED, Some(72.0), ());
                    });
                }
            });
        }
    });
}

fn spawn_card(body: &mut ChildSpawnerCommands, entry: &SavedReplayEntry) {
    text(body, &entry.rules_line(), 13.0, PAPER, None, ());
    spawn_teams(body, entry, false);
    body.spawn(Node { flex_grow: 1.0, ..default() });
    let hint = if entry.winner.is_none() {
        "Resume carries on right where this match stopped. Or take over any seat, at any moment."
    } else {
        "Take Over lets you play on from any moment of this match, in any seat, against the computer."
    };
    text(body, hint, 12.0, MUTED, None, ());
    body.spawn(row(8.0)).with_children(|actions| {
        let half = Val::Percent(48.5);
        button(actions, (LobbyButton::ReplayWatch, ThemedButton::Cta), "WATCH REPLAY", (), half, 44.0, 20.0, GO, GO_EDGE);
        button(actions, TakeoverButton::Open, "RESUME / TAKE OVER\u{2026}", (), half, 44.0, 17.0, ROW_BG, BRASS);
    });
}

fn spawn_takeover(body: &mut ChildSpawnerCommands, entry: &SavedReplayEntry) {
    text(body, "TAKE OVER AT", 13.0, BRASS, None, ());
    text(body, "", 20.0, PAPER, None, TakeoverText::Moment);
    body.spawn((
        TakeoverTrack,
        Interaction::default(),
        RelativeCursorPosition::default(),
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(16.0),
            flex_shrink: 0.0,
            padding: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        Skin::Track,
        BackgroundColor(FIELD_BG),
        FocusPolicy::Block,
    ))
    .with_children(|track| {
        track.spawn((
            TakeoverFill,
            Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
            Skin::Bar(Ink::Accent),
            BackgroundColor(MILITARY_BRASS),
            FocusPolicy::Pass,
        ));
    });
    body.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(6.0) }).with_children(|steps| {
        for (secs, label) in [(-60, "-1m"), (-30, "-30s"), (30, "+30s"), (60, "+1m")] {
            button(steps, (TakeoverButton::Step(secs), ThemedButton::Tool), label, (), Val::Percent(23.5), 28.0, 16.0, ROW_BG, STEEL_EDGE);
        }
    });
    text(body, "YOUR SEAT", 13.0, BRASS, None, ());
    spawn_teams(body, entry, true);
    body.spawn(row(8.0)).with_children(|line| {
        text(line, "Everybody else", 13.0, BRASS, Some(104.0), ());
        button(line, (TakeoverButton::AiDown, ThemedButton::Tool), "-", (), Val::Px(30.0), 28.0, 16.0, ROW_BG, STEEL_EDGE);
        text(line, "", 13.0, PAPER, Some(176.0), TakeoverText::AiLevel);
        button(line, (TakeoverButton::AiUp, ThemedButton::Tool), "+", (), Val::Px(30.0), 28.0, 16.0, ROW_BG, STEEL_EDGE);
    });
    body.spawn(Node { flex_grow: 1.0, ..default() });
    body.spawn(row(8.0)).with_children(|actions| {
        button(actions, (TakeoverButton::Start, ThemedButton::Cta), "START PLAYING", (), Val::Percent(66.0), 44.0, 20.0, GO, GO_EDGE);
        button(actions, (TakeoverButton::Back, ThemedButton::Tool), "BACK", (), Val::Percent(31.0), 44.0, 17.0, ROW_BG, STEEL_EDGE);
    });
}

pub(crate) fn press_takeover_buttons(
    mut lobby: ResMut<LobbyState>,
    pressed: Query<(&TakeoverButton, &Interaction), Changed<Interaction>>,
    tracks: Query<(&Interaction, &RelativeCursorPosition), With<TakeoverTrack>>,
) {
    if !lobby.open || !lobby.replays_modal_open {
        return;
    }
    let Some(entry) = selected_replay(&lobby).cloned() else { return };
    let last = latest(&entry);
    if let Some(at) = tracks.iter().find(|(i, _)| **i == Interaction::Pressed).and_then(|(_, at)| crate::engine_helpers::cursor_share(at))
        && let Some(plan) = &lobby.takeover
        && at.x.is_finite()
    {
        // Whole seconds, except for the very end.
        let hz = u64::from(SIM_TICK_HZ);
        let tick = (f64::from(at.x.clamp(0.0, 1.0)) * last as f64).round() as u64;
        let tick = if tick == last { last } else { tick / hz * hz };
        let want = Takeover { tick, ..*plan };
        if lobby.takeover != Some(want) {
            lobby.takeover = Some(want);
        }
    }
    let Some((kind, _)) = pressed.iter().find(|(_, i)| **i == Interaction::Pressed) else { return };
    let mut plan = lobby.takeover.unwrap_or_else(|| Takeover::of(&entry));
    match *kind {
        TakeoverButton::Open => {}
        TakeoverButton::Back => return lobby.takeover = None,
        TakeoverButton::Step(secs) => {
            plan.tick = plan.tick.saturating_add_signed(secs * i64::from(SIM_TICK_HZ)).min(last);
        }
        TakeoverButton::Seat(seat) if may_take(&entry, seat) => plan.seat = seat,
        TakeoverButton::Seat(_) => {}
        TakeoverButton::AiDown => plan.ai_level = plan.ai_level.saturating_sub(1).max(AiLevel::MIN),
        TakeoverButton::AiUp => plan.ai_level = (plan.ai_level + 1).min(AiLevel::MAX),
        TakeoverButton::Start => return crate::lobby::take_over_selected_replay(&mut lobby, plan),
    }
    lobby.takeover = Some(plan);
}

/// What the card was built from.
#[derive(PartialEq)]
pub(crate) enum Shown {
    /// No replay is chosen; what it says instead.
    Nothing(&'static str),
    Replay { entry: Box<SavedReplayEntry>, choosing: bool },
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn show_replay_details(
    mut commands: Commands,
    lobby: Res<LobbyState>,
    vfs: Option<Res<crate::VfsResource>>,
    mut images: ResMut<Assets<Image>>,
    bodies: Query<Entity, With<DetailsBody>>,
    mut buttons: Query<(&TakeoverButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&TakeoverText, &mut Text, &mut TextColor)>,
    mut fills: Query<&mut Node, With<TakeoverFill>>,
    mut thumb: Local<(String, Handle<Image>)>,
    mut shown: Local<Option<Shown>>,
) {
    if !lobby.open || !lobby.replays_modal_open {
        return;
    }
    let Some(entry) = selected_replay(&lobby) else {
        // The pane keeps its place beside the list, which would get wider and narrower otherwise.
        let line = if lobby.replay_entries.is_empty() { "" } else { "Pick a replay to see who played, and to watch it." };
        if shown.as_ref() != Some(&Shown::Nothing(line)) {
            for body in &bodies {
                commands.entity(body).despawn_children().with_children(|body| text(body, line, 14.0, MUTED, None, ()));
            }
            *shown = Some(Shown::Nothing(line));
        }
        return;
    };
    let choosing = lobby.takeover.is_some();
    let same = matches!(&*shown, Some(Shown::Replay { entry: old, choosing: was }) if **old == *entry && *was == choosing);
    if !same {
        if thumb.0 != entry.map_path {
            let picture = vfs.as_deref().and_then(|vfs| scenario_minimap(&lobby, vfs, &mut images, &entry.map_path));
            *thumb = (entry.map_path.clone(), picture.unwrap_or_default());
        }
        for body in &bodies {
            commands.entity(body).despawn_children().with_children(|body| {
                spawn_head(body, entry, thumb.1.clone());
                if choosing { spawn_takeover(body, entry) } else { spawn_card(body, entry) }
            });
        }
        *shown = Some(Shown::Replay { entry: Box::new(entry.clone()), choosing });
        return;
    }
    let plan = lobby.takeover.unwrap_or_else(|| Takeover::of(entry));
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let (fill, border) = match kind {
            TakeoverButton::Seat(seat) if *seat == plan.seat => (ROW_ON, GO_EDGE),
            TakeoverButton::Open => (ROW_BG, BRASS),
            TakeoverButton::Start => (GO, GO_EDGE),
            _ => (ROW_BG, STEEL_EDGE),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (part, mut label, mut tint) in &mut texts {
        match part {
            TakeoverText::Moment => {
                let end = if plan.tick == entry.total_ticks { "  (where it stopped)" } else { "" };
                set_text(&mut label, format!("{}  of  {}{end}", moment(plan.tick), moment(entry.total_ticks)));
            }
            TakeoverText::AiLevel => {
                set_text(&mut label, format!("Computer, level {} ({})", plan.ai_level, ai_level_tier(plan.ai_level)));
            }
        }
        set_color(&mut tint, PAPER);
    }
    let share = plan.tick as f32 / latest(entry).max(1) as f32 * 100.0;
    for mut fill in &mut fills {
        let want = Val::Percent(share.clamp(0.0, 100.0));
        if fill.width != want {
            fill.width = want;
        }
    }
}

// ---------------------------------------------------------------------------------------
// The way there
// ---------------------------------------------------------------------------------------

/// A replay on its way to the moment it is taken over at.
#[derive(Resource)]
pub(crate) struct TakeoverRun {
    pub plan: Takeover,
    scrub: Scrubber,
}

impl TakeoverRun {
    /// Play `commands` into `start`, the match before its first order, until `plan` begins.
    pub fn new(
        plan: Takeover,
        start: SimWorld,
        commands: Vec<(u64, PlayerId, SimCommand)>,
        total_ticks: u64,
    ) -> Result<Self, String> {
        let plan = Takeover {
            tick: plan.tick.min(total_ticks),
            seat: plan.seat.min(start.players.len().saturating_sub(1) as PlayerId),
            ..plan
        };
        let scrub = Scrubber::new(start, commands, total_ticks).map_err(|e| e.to_string())?;
        Ok(Self { plan, scrub })
    }

    /// Play on for one frame. The live match, once it is reached.
    pub fn advance(&mut self) -> Option<ResumePoint> {
        self.advance_for(FRAME_BUDGET)
    }

    fn advance_for(&mut self, budget: Duration) -> Option<ResumePoint> {
        let start = Instant::now();
        loop {
            let here = self.scrub.tick();
            let reached = self.scrub.seek(self.plan.tick.min(here + 4));
            // A match that was won no longer moves, whatever comes after on the recording.
            if reached >= self.plan.tick || reached == here {
                break;
            }
            if start.elapsed() >= budget {
                return None;
            }
        }
        // Somebody has won already: go back to where there was still something to play for.
        let mut tick = self.scrub.tick();
        while self.scrub.world().winner_team.is_some() && tick > 0 {
            tick = self.scrub.seek(tick.saturating_sub(BEFORE_THE_END));
        }
        Some(self.scrub.resume_at(tick))
    }

    /// How far along it is, for the loading screen's clock.
    pub fn loading_secs(&self) -> f32 {
        let share = self.scrub.tick() as f32 / self.plan.tick.max(1) as f32;
        share.clamp(0.0, 1.0) * LOADING_SECS * 0.85
    }

    pub fn loading_title(&self, map: &str) -> String {
        format!("{map}, from {}  (Esc: back)", moment(self.plan.tick))
    }
}

/// `12:30` for the line that says where a match goes on.
pub(crate) fn tick_clock(tick: u64) -> String {
    clock((tick / u64::from(SIM_TICK_HZ)) as u32)
}

#[cfg(test)]
#[path = "replay_takeover_tests.rs"]
mod tests;
