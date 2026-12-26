//! Moving through a recorded match in both directions.
//!
//! The sim only runs forwards, so going back restarts from a saved checkpoint and replays the
//! commands after it. Whatever route leads there, [`Scrubber::seek`] shows the state at the
//! start of the tick asked for: every earlier command applied, none of that tick's own. The
//! end of the replay is the exception: it includes the orders of the last tick, such as the
//! surrender that ended the match.

use poz2_sim::{SIM_TICK_HZ, SimCommand, SimWorld};

use crate::oc2rec::{Oc2RecError, RecordedCommand, check_commands};

/// Ticks between checkpoints: 15 s of game time.
pub const DEFAULT_CHECKPOINT_TICKS: u64 = SIM_TICK_HZ as u64 * 15;
/// Checkpoints kept at once. Past this, every second one goes and the spacing doubles.
pub const MAX_CHECKPOINTS: usize = 64;

/// A live match continuing from a point in a replay.
#[derive(Debug, Clone)]
pub struct ResumePoint {
    /// The match as [`Scrubber::seek`] shows it at `tick`, ready for new commands.
    pub world: SimWorld,
    pub tick: u64,
    /// The commands already in `world`, so the continued match can be saved whole.
    pub played: Vec<RecordedCommand>,
    /// Recorded commands from `tick` on, which will not happen in the new match.
    pub discarded: usize,
}

/// Playback position in a recorded match.
#[derive(Debug, Clone)]
pub struct Scrubber {
    world: SimWorld,
    /// `world` already holds its own tick's commands: it stands at the end of the match.
    at_end: bool,
    commands: Vec<RecordedCommand>,
    total_ticks: u64,
    /// In tick order; the first is the start of the replay and is never dropped.
    checkpoints: Vec<SimWorld>,
    interval: u64,
    max_checkpoints: usize,
}

impl Scrubber {
    /// `start` is the world before the first command, loadouts included.
    pub fn new(
        start: SimWorld,
        commands: Vec<RecordedCommand>,
        total_ticks: u64,
    ) -> Result<Self, Oc2RecError> {
        Self::with_checkpoints(
            start,
            commands,
            total_ticks,
            DEFAULT_CHECKPOINT_TICKS,
            MAX_CHECKPOINTS,
        )
    }

    /// As [`Self::new`], with a checkpoint every `interval` ticks and at most `max` of them.
    pub fn with_checkpoints(
        start: SimWorld,
        commands: Vec<RecordedCommand>,
        total_ticks: u64,
        interval: u64,
        max: usize,
    ) -> Result<Self, Oc2RecError> {
        check_commands(&commands, start.players.len(), total_ticks)
            .map_err(Oc2RecError::Invalid)?;
        Ok(Self {
            checkpoints: vec![start.clone()],
            world: start,
            at_end: false,
            commands,
            total_ticks,
            interval: interval.max(1),
            max_checkpoints: max.max(2),
        })
    }

    pub fn world(&self) -> &SimWorld {
        &self.world
    }

    pub fn tick(&self) -> u64 {
        self.world.tick
    }

    pub fn total_ticks(&self) -> u64 {
        self.total_ticks
    }

    /// The ticks that can be returned to without replaying.
    pub fn checkpoint_ticks(&self) -> impl Iterator<Item = u64> + '_ {
        self.checkpoints.iter().map(|w| w.tick)
    }

    /// Go to the start of `target` and return the tick reached: `target`, held inside the
    /// replay, or the tick the match was won if that came first.
    pub fn seek(&mut self, target: u64) -> u64 {
        let first = self.checkpoints[0].tick;
        let end = self.total_ticks.max(first);
        let target = target.clamp(first, end);
        let after = self.checkpoints.partition_point(|w| w.tick <= target);
        let nearest = &self.checkpoints[after.saturating_sub(1)];
        let here = self.world.tick;
        let past = here > target || (self.at_end && here == target && target < end);
        if past || nearest.tick > here {
            self.world = nearest.clone();
            self.at_end = false;
        }
        while !self.at_end && self.world.tick < target {
            self.advance();
        }
        if !self.at_end && target == end {
            self.apply_tick_commands();
            self.at_end = true;
        }
        self.world.tick
    }

    /// Play one tick: its commands, then its step.
    fn advance(&mut self) {
        let tick = self.world.tick;
        self.apply_tick_commands();
        self.world.step();
        if self.world.tick > tick {
            self.save_checkpoint();
        } else {
            // The match is won, and a won match no longer moves.
            self.at_end = true;
        }
    }

    fn apply_tick_commands(&mut self) {
        if self.world.winner_team.is_some() && !self.world.continue_after_victory {
            return;
        }
        give_tick_commands(&mut self.world, &self.commands);
    }

    fn save_checkpoint(&mut self) {
        let tick = self.world.tick;
        if !tick.is_multiple_of(self.interval) {
            return;
        }
        let at = self.checkpoints.partition_point(|w| w.tick < tick);
        if self.checkpoints.get(at).is_some_and(|w| w.tick == tick) {
            return;
        }
        self.checkpoints.insert(at, self.world.clone());
        while self.checkpoints.len() > self.max_checkpoints {
            self.interval = self.interval.saturating_mul(2);
            let (first, interval) = (self.checkpoints[0].tick, self.interval);
            self.checkpoints
                .retain(|w| w.tick == first || w.tick.is_multiple_of(interval));
        }
    }

    /// Leave the replay at `tick` and play on from there.
    pub fn resume_at(&mut self, tick: u64) -> ResumePoint {
        let tick = self.seek(tick);
        let at_end = self.at_end;
        let cut = self
            .commands
            .partition_point(|c| c.0 < tick || (at_end && c.0 == tick));
        ResumePoint {
            world: self.world.clone(),
            tick,
            played: self.commands[..cut].to_vec(),
            discarded: self.commands.len() - cut,
        }
    }
}

/// Give `world` the recorded commands of the tick it stands at. The caller steps it.
pub(crate) fn give_tick_commands(world: &mut SimWorld, commands: &[RecordedCommand]) {
    let tick = world.tick;
    let from = commands.partition_point(|c| c.0 < tick);
    let to = commands.partition_point(|c| c.0 <= tick);
    // One call per run of a player's commands, as they were given.
    for run in commands[from..to].chunk_by(|a, b| a.1 == b.1) {
        let batch: Vec<SimCommand> = run.iter().map(|c| c.2.clone()).collect();
        world.apply_commands(run[0].1, &batch);
    }
}
