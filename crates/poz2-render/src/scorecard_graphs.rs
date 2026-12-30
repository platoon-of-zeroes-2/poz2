//! Post-match timelines: what the scorecard's Graphs tab draws beyond the sim's own charts.
//!
//! The sim already samples army value, float and team Victory Points every 15 s
//! (`MatchStats::graph_samples`). [`MatchGraphHistory`] adds what it does not keep: every
//! player's income and their damage dealt and taken so far. It is filled by *reading* the
//! world after it has stepped, so it changes nothing in the match and nothing in the
//! lockstep hash.
//!
//! [`Curve`] names the extra charts and [`Timeline`] is one chart's data: values at uneven
//! ticks, which can be put on an even grid for the raster and read back at any moment for
//! the legend under the mouse.

use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;
use poz2_sim::{Faction, SIM_TICK_HZ, SimWorld, TeamId};

use crate::SimResource;
use crate::observer_hud::player_income_per_min;
use crate::postgame::{PostgameState, efficiency_pct, handle_postgame_ui};

/// Sim ticks between two samples: 15 s, the pace of the sim's own samples.
pub const SAMPLE_EVERY_TICKS: u64 = 15 * SIM_TICK_HZ as u64;
/// Points of an even grid per sampling interval, so a resampled line keeps its corners.
const GRID_PER_SAMPLE: u64 = 4;
/// Most points one line is resampled to (the raster is 1760 px wide).
const MAX_GRID: u64 = 880;
/// The Efficiency axis stops here; one lucky opening trade would flatten the chart.
const EFFICIENCY_AXIS_CAP: f32 = 400.0;

/// One reading of the match, a value per player.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchSample {
    pub tick: u64,
    pub mp_income: Vec<f32>,
    pub fuel_income: Vec<f32>,
    /// Damage since the match began.
    pub damage_dealt: Vec<f32>,
    pub damage_taken: Vec<f32>,
}

impl MatchSample {
    fn read(world: &SimWorld) -> Self {
        let per_player = |f: &dyn Fn(usize) -> f32| (0..world.players.len()).map(f).collect::<Vec<f32>>();
        let income = |i: usize| player_income_per_min(world, world.players[i].id);
        let stats = |i: usize| world.match_stats.players.get(i);
        Self {
            tick: world.tick,
            mp_income: per_player(&|i| income(i)[0]),
            fuel_income: per_player(&|i| income(i)[2]),
            damage_dealt: per_player(&|i| stats(i).map_or(0.0, |s| s.damage_dealt)),
            damage_taken: per_player(&|i| stats(i).map_or(0.0, |s| s.damage_taken)),
        }
    }
}

/// What makes two worlds the same match.
type MatchKey = (u64, String, Vec<(TeamId, Faction)>);

/// The match so far, one [`MatchSample`] every [`SAMPLE_EVERY_TICKS`].
#[derive(Resource, Debug, Default)]
pub struct MatchGraphHistory {
    key: Option<MatchKey>,
    samples: Vec<MatchSample>,
    /// The final reading was taken at this tick.
    ended_at: Option<u64>,
}

impl MatchGraphHistory {
    pub fn samples(&self) -> &[MatchSample] {
        &self.samples
    }

    /// Take a reading when one is due. Call it every frame.
    ///
    /// A different match starts over. A world that went back in time (a replay rewind, a
    /// rematch on the same seed) drops the readings of the future it left.
    pub fn record(&mut self, world: &SimWorld) {
        if world.players.is_empty() {
            return;
        }
        let same = self.key.as_ref().is_some_and(|(seed, map, seats)| {
            *seed == world.seed
                && *map == world.map_name
                && seats.len() == world.players.len()
                && seats.iter().zip(&world.players).all(|(seat, p)| *seat == (p.team, p.faction))
        });
        if !same {
            let seats = world.players.iter().map(|p| (p.team, p.faction)).collect();
            *self = Self { key: Some((world.seed, world.map_name.clone(), seats)), ..Self::default() };
        }
        let now = world.tick;
        if self.samples.last().is_some_and(|s| s.tick > now) {
            self.samples.retain(|s| s.tick <= now);
        }
        self.ended_at = self.ended_at.filter(|end| *end <= now && world.winner_team.is_some());
        let due = self
            .samples
            .last()
            .is_none_or(|s| now / SAMPLE_EVERY_TICKS > s.tick / SAMPLE_EVERY_TICKS);
        let last_word = world.winner_team.is_some() && self.ended_at.is_none();
        if last_word {
            self.ended_at = Some(now);
        }
        if due || (last_word && self.samples.last().is_some_and(|s| s.tick < now)) {
            self.samples.push(MatchSample::read(world));
        }
    }
}

/// A chart the Graphs tab adds to the sim's own four.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Curve {
    VictoryPoints,
    DamageDealt,
    Efficiency,
    ManpowerIncome,
    FuelIncome,
}

impl Curve {
    pub const ALL: [Curve; 5] =
        [Curve::VictoryPoints, Curve::DamageDealt, Curve::Efficiency, Curve::ManpowerIncome, Curve::FuelIncome];

    /// One line per team rather than per player.
    pub fn per_team(self) -> bool {
        self == Curve::VictoryPoints
    }

    /// The chart's data. Victory Points come from the sim's samples, which survive a rejoin
    /// and a replay seek; the rest from `history`.
    pub fn timeline(self, world: &SimWorld, history: &MatchGraphHistory) -> Timeline {
        let players = world.players.len();
        if self == Curve::VictoryPoints {
            let samples = world.match_stats.graph_samples.iter().filter(|s| s.tick < world.tick);
            let mut points: Vec<(u64, [f32; 2])> = samples
                .map(|s| (s.tick, [0, 1].map(|t| s.team_vp.get(t).copied().unwrap_or(0) as f32)))
                .collect();
            points.push((world.tick, world.team_vp.map(|vp| vp as f32)));
            return Timeline {
                ticks: points.iter().map(|p| p.0).collect(),
                lines: (0..2).map(|t| points.iter().map(|p| p.1[t]).collect()).collect(),
            };
        }
        let samples = history.samples();
        let read = |s: &MatchSample, p: usize| {
            let at = |v: &Vec<f32>| v.get(p).copied().unwrap_or(0.0);
            match self {
                Curve::DamageDealt => at(&s.damage_dealt),
                Curve::Efficiency => efficiency_pct(at(&s.damage_dealt), at(&s.damage_taken)) as f32,
                Curve::ManpowerIncome => at(&s.mp_income),
                Curve::FuelIncome | Curve::VictoryPoints => at(&s.fuel_income),
            }
        };
        Timeline {
            ticks: samples.iter().map(|s| s.tick).collect(),
            lines: (0..players).map(|p| samples.iter().map(|s| read(s, p)).collect()).collect(),
        }
    }

    /// Top of the Y axis for a highest value of `max`: a floor so a quiet match is not
    /// blown up, then whole steps, so the four labels stay round.
    pub fn axis_max(self, max: f32) -> f32 {
        let (floor, step) = match self {
            Curve::VictoryPoints => (500.0, 100.0),
            Curve::DamageDealt => (2000.0, 1000.0),
            Curve::Efficiency => (200.0, 100.0),
            Curve::ManpowerIncome => (400.0, 100.0),
            Curve::FuelIncome => (40.0, 20.0),
        };
        let max = if max.is_finite() { max } else { 0.0 };
        let top = ((max / step).ceil() * step).max(floor);
        if self == Curve::Efficiency { top.min(EFFICIENCY_AXIS_CAP) } else { top }
    }

    /// One value as the legend shows it.
    pub fn format(self, value: f32) -> String {
        match self {
            Curve::Efficiency => format!("{value:.0}%"),
            Curve::ManpowerIncome | Curve::FuelIncome => format!("+{value:.0}"),
            Curve::VictoryPoints | Curve::DamageDealt => format!("{value:.0}"),
        }
    }
}

/// One chart: `lines[line][i]` is a line's value at `ticks[i]`. Ticks ascend.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    pub ticks: Vec<u64>,
    pub lines: Vec<Vec<f32>>,
}

impl Timeline {
    /// First and last tick, `(0, 0)` when empty.
    pub fn span(&self) -> (u64, u64) {
        (self.ticks.first().copied().unwrap_or(0), self.ticks.last().copied().unwrap_or(0))
    }

    /// The tick `fraction` (`0..=1`) of the way along the X axis.
    pub fn tick_at(&self, fraction: f32) -> u64 {
        let (first, last) = self.span();
        first + ((last - first) as f64 * f64::from(fraction.clamp(0.0, 1.0))).round() as u64
    }

    /// A line's value at `tick`, straight between the samples around it.
    pub fn value_at(&self, line: usize, tick: u64) -> Option<f32> {
        let values = self.lines.get(line)?;
        let after = self.ticks.partition_point(|t| *t <= tick);
        if after == 0 {
            return values.first().copied();
        }
        let (Some(&b), Some(&vb)) = (self.ticks.get(after), values.get(after)) else {
            return values.last().copied();
        };
        let (a, va) = (self.ticks[after - 1], values[after - 1]);
        let t = (tick - a) as f32 / (b - a).max(1) as f32;
        Some(va + (vb - va) * t)
    }

    /// Every line on an even tick grid, as the raster spaces its points. Samples that are
    /// even already come back unchanged.
    pub fn on_even_grid(&self) -> Vec<Vec<f32>> {
        let step = |w: &[u64]| w[1] - w[0];
        let mut steps = self.ticks.windows(2).map(step);
        let first_step = steps.next();
        if steps.all(|s| Some(s) == first_step) {
            return self.lines.clone();
        }
        let (first, last) = self.span();
        let cells = ((last - first) * GRID_PER_SAMPLE).div_ceil(SAMPLE_EVERY_TICKS).clamp(1, MAX_GRID);
        let grid: Vec<u64> = (0..=cells).map(|i| first + (last - first) * i / cells).collect();
        (0..self.lines.len())
            .map(|line| grid.iter().filter_map(|tick| self.value_at(line, *tick)).collect())
            .collect()
    }
}

/// The chart, for the mouse. Carries a [`RelativeCursorPosition`].
#[derive(Component)]
#[require(RelativeCursorPosition)]
pub struct GraphHoverArea;

/// Where the mouse points on the chart, as a fraction of its width.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct GraphHover(pub Option<f32>);

/// Follow the mouse over the open chart.
pub fn track_graph_hover(
    state: Res<PostgameState>,
    area_q: Query<&RelativeCursorPosition, With<GraphHoverArea>>,
    mut hover: ResMut<GraphHover>,
) {
    let on_show = state.stats_open && state.active_tab == crate::postgame::GRAPHS_TAB;
    let at = area_q.iter().find(|c| on_show && c.cursor_over()).and_then(crate::engine_helpers::cursor_share).map(|p| p.x);
    hover.set_if_neq(GraphHover(at));
}

fn record_match_history(sim: Res<SimResource>, mut history: ResMut<MatchGraphHistory>) {
    history.record(&sim.world);
}

pub struct ScorecardGraphsPlugin;

impl Plugin for ScorecardGraphsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MatchGraphHistory>().init_resource::<GraphHover>().add_systems(
            Update,
            (
                track_graph_hover.before(handle_postgame_ui),
                record_match_history.after(crate::drive_session_peer).after(crate::step_simulation),
            ),
        );
    }
}

#[cfg(test)]
#[path = "scorecard_graphs_tests.rs"]
mod tests;
