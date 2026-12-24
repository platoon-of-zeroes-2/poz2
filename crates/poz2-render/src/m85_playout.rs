//! M85: the ticks of a match over the network, played at an even pace.
//!
//! JD: "I still noticed some movement issues with infantry". A player in a networked match
//! steps the world on the host's sealed ticks. Each was stepped the moment it was read, and
//! the clock that carries everything on screen from one tick to the next began again with it.
//! But ticks never come evenly: the line delivers one a little early and the next a little
//! late, and they are read once a frame. An early tick made everything on the map hop
//! forward, a late one made it stand still for a moment, eight times a second: at 60 frames a
//! second even on a perfect line, since a tick is seven and a half frames long. The walkers
//! (`m85_walk`) smooth some of that over for soldiers; tanks, planes and shells had nothing.
//!
//! Now a tick that has come waits for its moment ([`Playout`]): the match runs on its own
//! even clock, which keeps just far enough behind the line that the least lucky of the last
//! ticks is still in time, a frame's length or two as a rule. When the line gets worse or
//! better the clock runs a few parts in a hundred slower or faster until it fits again. The
//! world steps the same ticks in the same order as before, and whatever needs the world as the
//! host last knew it (a snapshot, a resync, a pause, another host) gets every waiting tick
//! first ([`Playout::hurry`]).

use std::collections::VecDeque;

use poz2_sim::SIM_DT;

const TICK: f64 = SIM_DT as f64;
/// The ticks the clock goes by when it settles how far behind the line to stay: four seconds.
const REMEMBERED: usize = 32;
/// How long before its moment (s) the least lucky of them should have come.
const MARGIN: f64 = 0.005;
/// The clock makes good what it is off within about this long (s) ...
const SETTLE_SECS: f64 = 1.0;
/// ... and never runs more than this much slower or faster for it.
const SLOWER: f64 = 0.05;
const FASTER: f64 = 0.25;
/// Ticks that may wait. After a stall the line delivers all it owes at once; what is over this
/// is stepped at once too, as every tick used to be.
const WAITING_AT_MOST: usize = 2;

/// The ticks that have come and wait for their moment, and the clock that says when it is.
/// The clock's hand is the caller's `accumulator`: the seconds since the world's last step.
#[derive(Debug)]
pub(crate) struct Playout<T> {
    waiting: VecDeque<T>,
    /// How long before its moment (s) each of the last ticks came, had the clock run evenly
    /// all along.
    early: VecDeque<f64>,
    /// How far (s) the clock has got ahead of one that runs evenly.
    ahead: f64,
}

impl<T> Default for Playout<T> {
    fn default() -> Self {
        Self { waiting: VecDeque::new(), early: VecDeque::new(), ahead: 0.0 }
    }
}

impl<T> Playout<T> {
    /// Forget every waiting tick and how the line was: another match.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forget how the line was: the host has stopped its clock and will start it again.
    pub fn settle_anew(&mut self) {
        self.early.clear();
        self.ahead = 0.0;
    }

    /// A frame of `wall` seconds has passed.
    pub fn pass(&mut self, wall: f32, accumulator: &mut f32) {
        let wall = f64::from(wall.max(0.0));
        let step = wall * self.pace();
        self.ahead += step - wall;
        *accumulator += step as f32;
    }

    /// How fast the clock runs now against the one on the wall.
    fn pace(&self) -> f64 {
        let Some(least) = self.early.iter().copied().reduce(f64::min) else {
            return 1.0;
        };
        1.0 + ((least - self.ahead - MARGIN) / SETTLE_SECS).clamp(-SLOWER, FASTER)
    }

    /// `tick` has come.
    pub fn arrive(&mut self, tick: T, accumulator: f32) {
        self.waiting.push_back(tick);
        let moment = self.waiting.len() as f64 * TICK - f64::from(accumulator);
        if self.early.len() == REMEMBERED {
            self.early.pop_front();
        }
        self.early.push_back(moment + self.ahead);
    }

    /// The next tick to step the world with, if its moment has come. If the tick whose moment
    /// it is has not come, the clock stands and waits for it.
    pub fn due(&mut self, accumulator: &mut f32) -> Option<T> {
        if self.waiting.len() > WAITING_AT_MOST {
            return self.hurry(accumulator);
        }
        if *accumulator < SIM_DT {
            return None;
        }
        let tick = self.waiting.pop_front();
        if tick.is_some() {
            *accumulator -= SIM_DT;
        } else {
            self.ahead -= f64::from(*accumulator - SIM_DT);
            *accumulator = SIM_DT;
        }
        tick
    }

    /// The next waiting tick, whether its moment has come or not. How the line was until then
    /// is forgotten: after a leap everything before it would seem to have come late.
    pub fn hurry(&mut self, accumulator: &mut f32) -> Option<T> {
        let tick = self.waiting.pop_front()?;
        self.ahead += TICK - f64::from(*accumulator);
        *accumulator = 0.0;
        self.early.drain(..self.early.len().saturating_sub(self.waiting.len()));
        Some(tick)
    }
}

/// The ticks of a match over the local network ([`crate::NetMode::Client`]) and the tick of the
/// world they are for.
#[derive(Debug, Default)]
pub(crate) struct LanTicks {
    pub ticks: Playout<poz2_net::TickBundle>,
    at: Option<u64>,
}

impl LanTicks {
    /// The world stands at `tick`. If that is not where these ticks left it, another match has
    /// begun, and they are not for it.
    pub fn go_on_from(&mut self, tick: u64) {
        if self.at.is_some_and(|at| at != tick) {
            self.ticks.clear();
        }
        self.at = Some(tick);
    }

    /// They have brought the world to `tick`.
    pub fn left_at(&mut self, tick: u64) {
        self.at = Some(tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small, repeatable source of numbers from 0 to 1.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// When each tick reaches the computer: every eighth of a second, each held up on the way
    /// by up to `spread` seconds, and one in `one_in` by `held_up` more. A line keeps order.
    fn line(ticks: usize, spread: f64, one_in: usize, held_up: f64) -> Vec<f64> {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let mut last = 0.0f64;
        (1..=ticks)
            .map(|k| {
                let late = if one_in > 0 && k.is_multiple_of(one_in) { held_up } else { 0.0 };
                last = last.max(k as f64 * TICK + 0.03 + dice.roll() * spread + late);
                last
            })
            .collect()
    }

    /// What a player sees of a match whose ticks come at `line`, at `fps` frames a second.
    struct Shown {
        /// The moment of the match on screen at each frame (s), and the frame's own time.
        frames: Vec<(f64, f64)>,
        /// The ticks stepped, in order, and when.
        stepped: Vec<(usize, f64)>,
    }

    /// The match as it is drawn: by the playout, or stepped on arrival as it was before.
    fn watch(line: &[f64], fps: f64, evenly: bool) -> Shown {
        let mut playout = Playout::default();
        let (mut accumulator, mut world, mut next) = (0.0f32, 0usize, 0usize);
        let mut shown = Shown { frames: Vec::new(), stepped: Vec::new() };
        let mut now = 0.0;
        while next < line.len() {
            now += 1.0 / fps;
            if evenly {
                playout.pass((1.0 / fps) as f32, &mut accumulator);
            }
            let mut stepped = false;
            while line.get(next).is_some_and(|&at| at <= now) {
                next += 1;
                if evenly {
                    playout.arrive(next, accumulator);
                } else {
                    (world, stepped) = (next, true);
                    shown.stepped.push((next, now));
                }
            }
            if evenly {
                while let Some(tick) = playout.due(&mut accumulator) {
                    world = tick;
                    shown.stepped.push((tick, now));
                }
            } else if stepped {
                accumulator = 0.0;
            } else {
                accumulator = (accumulator + (1.0 / fps) as f32).min(SIM_DT);
            }
            shown.frames.push(((world as f64) * TICK + f64::from(accumulator), now));
        }
        shown
    }

    impl Shown {
        /// How fast the match ran from frame to frame against the wall, after `from` seconds:
        /// the slowest, the fastest, and the share of frames more than a tenth off.
        fn pace(&self, from: f64) -> (f64, f64, f64) {
            let runs: Vec<f64> = self
                .frames
                .windows(2)
                .filter(|w| w[0].1 >= from)
                .map(|w| (w[1].0 - w[0].0) / (w[1].1 - w[0].1))
                .collect();
            let off = runs.iter().filter(|r| (*r - 1.0).abs() > 0.1).count();
            (
                runs.iter().copied().fold(f64::INFINITY, f64::min),
                runs.iter().copied().fold(0.0, f64::max),
                off as f64 / runs.len() as f64,
            )
        }

        /// How long (s) the ticks of the seconds `when` waited after they had come: on average
        /// and at most.
        fn waited(&self, line: &[f64], when: std::ops::Range<f64>) -> (f64, f64) {
            let waits: Vec<f64> =
                self.stepped.iter().filter(|(_, at)| when.contains(at)).map(|(k, at)| at - line[k - 1]).collect();
            (waits.iter().sum::<f64>() / waits.len() as f64, waits.iter().copied().fold(0.0, f64::max))
        }
    }

    /// The match runs evenly on screen whatever the frame rate and however the ticks come, and
    /// is not much further behind the line for it.
    #[test]
    fn m85_a_networked_match_runs_at_an_even_pace() {
        // A perfect line, a wire across the country, a poor wireless link.
        for (what, spread) in [("even", 0.0), ("a wire", 0.008), ("wireless", 0.04)] {
            for fps in [30.0, 60.0, 144.0, 165.0] {
                let line = line(480, spread, 0, 0.0);
                let shown = watch(&line, fps, true);
                let before = watch(&line, fps, false);
                let ((slow, fast, off), (_, _, off_before)) = (shown.pace(8.0), before.pace(8.0));
                let ((mean, most), (mean_before, _)) = (shown.waited(&line, 8.0..60.0), before.waited(&line, 8.0..60.0));
                println!(
                    "{what:9} {fps:>4} fps: pace {slow:.3}..{fast:.3}, {:.1} % of frames off (before {:.1} %); \
                     waited {:.1} ms, at most {:.1} (before {:.1})",
                    off * 100.0,
                    off_before * 100.0,
                    mean * 1000.0,
                    most * 1000.0,
                    mean_before * 1000.0
                );
                let order: Vec<usize> = shown.stepped.iter().map(|(k, _)| *k).collect();
                assert!(order.iter().copied().eq(1..=order.len()), "{what} {fps}: every tick, once, in order");
                assert!(slow > 0.9 && fast < 1.1, "{what} at {fps} fps: the match runs at {slow:.3} to {fast:.3}");
                // Eighteen frames of 144 a second are a tick: only there was an even line enough.
                assert!(off_before > 0.02 || (spread, fps) == (0.0, 144.0), "{what} at {fps} fps: {off_before} before");
                assert!(most < spread + 2.0 / fps + 0.015, "{what} at {fps} fps: a tick waited {:.0} ms", most * 1000.0);
                assert!(mean < mean_before + spread + 1.0 / fps + 0.01, "{what} at {fps} fps: {mean} s behind");
            }
        }
    }

    /// Now and then a tick is held up: the match stands for that long at most, and by and by
    /// it is as close to the line again as it was.
    #[test]
    fn m85_a_late_tick_costs_only_its_own_lateness() {
        let line = line(480, 0.004, 80, 0.06);
        let shown = watch(&line, 60.0, true);
        let stood: f64 = shown
            .frames
            .windows(2)
            .filter(|w| w[0].1 > 8.0)
            .map(|w| (w[1].1 - w[0].1) - (w[1].0 - w[0].0))
            .filter(|lost| *lost > 0.1 / 60.0)
            .sum();
        let (mean, most) = shown.waited(&line, 8.0..60.0);
        println!("six ticks 60 ms late: the match stood {stood:.3} s in all; ticks waited {mean:.3} s, at most {most:.3}");
        assert!(stood < 6.0 * 0.062, "the match stood for {stood} s in all");
        assert!(mean < 0.06, "the ticks wait {mean} s on average");
    }

    /// The line stalls for a second and then delivers what it owes: the match does not run on a
    /// second behind the others.
    #[test]
    fn m85_a_stall_is_made_good_at_once() {
        let mut line = line(240, 0.004, 0, 0.0);
        for at in &mut line {
            if (12.0..13.0).contains(at) {
                *at = 13.0;
            }
        }
        let shown = watch(&line, 60.0, true);
        let world_at = |now: f64| shown.stepped.iter().filter(|(_, at)| *at <= now).count();
        let come_by = |now: f64| line.iter().filter(|at| **at <= now).count();
        assert_eq!(world_at(12.9), come_by(12.9), "it stands at the last tick that came");
        let owed = come_by(13.05) - world_at(13.05);
        assert!(owed <= WAITING_AT_MOST, "{owed} ticks still wait after the stall");
        let waits = |from: f64, to: f64| shown.waited(&line, from..to).0;
        println!("before the stall ticks waited {:.3} s, after it {:.3}", waits(6.0, 12.0), waits(17.0, 30.0));
        assert!(waits(17.0, 30.0) < waits(6.0, 12.0) + 0.01, "four seconds on it is as close to the line as before");
        let order: Vec<usize> = shown.stepped.iter().map(|(k, _)| *k).collect();
        assert!(order.iter().copied().eq(1..=order.len()));
    }

    /// Whoever needs the newest world gets all that has come, and the clock goes on from there.
    #[test]
    fn m85_waiting_ticks_can_be_hurried() {
        let mut playout = Playout::default();
        let mut accumulator = 0.05f32;
        playout.arrive('a', accumulator);
        playout.arrive('b', accumulator);
        assert_eq!(playout.due(&mut accumulator), None, "their moment has not come");
        assert_eq!(playout.hurry(&mut accumulator), Some('a'));
        assert_eq!(playout.hurry(&mut accumulator), Some('b'));
        assert_eq!((playout.hurry(&mut accumulator), accumulator), (None, 0.0));
        // Nothing has come: the clock stands at the end of the tick.
        playout.pass(0.5, &mut accumulator);
        assert_eq!(playout.due(&mut accumulator), None);
        assert_eq!(accumulator, SIM_DT);
        playout.arrive('c', accumulator);
        assert_eq!(playout.due(&mut accumulator), Some('c'));
    }

    #[test]
    fn m85_ticks_are_only_for_the_match_they_came_in() {
        let tick = |tick| poz2_net::TickBundle { tick, player_commands: Vec::new(), host_state_hash: None };
        let mut lan = LanTicks::default();
        lan.go_on_from(0);
        lan.ticks.arrive(tick(0), 0.0);
        lan.go_on_from(0);
        assert_eq!(lan.ticks.due(&mut 0.125).map(|t| t.tick), Some(0));
        lan.left_at(1);
        lan.ticks.arrive(tick(1), 0.0);
        lan.go_on_from(0);
        assert_eq!(lan.ticks.due(&mut 0.125), None, "a new match begins without the last one's ticks");
    }
}
