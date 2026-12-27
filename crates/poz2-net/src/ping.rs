//! Milestone 72: round-trip time to the host, measured with the `Ping` / `Pong` frames both
//! lobby protocols already carry.
//!
//! The reader thread stamps the answer the moment it arrives, so a slow frame or a map load
//! on the game thread does not count as lag.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often a connection is measured.
const PING_EVERY: Duration = Duration::from_secs(1);
/// An answer missing this long is given up on and asked for again.
const PING_LOST: Duration = Duration::from_secs(5);
/// The reader thread answers for the game this long while the game itself is busy: loading a
/// map, or replaying a long match after a rejoin. A game that hangs longer goes quiet, and the
/// host may give its seat away.
const BUSY_LIMIT: Duration = Duration::from_secs(180);
/// The meter's own sequence numbers start here; a caller's pings stay below it.
const METER_SEQ: u32 = 0x8000_0000;
/// Weight of the newest sample in the running average.
const NEWEST: f32 = 0.3;

#[derive(Debug, Default)]
struct Samples {
    next: u32,
    /// The unanswered ping, if one is out.
    waiting: Option<(u32, Instant)>,
    last_sent: Option<Instant>,
    avg_ms: Option<f32>,
    /// When the game last looked at the connection.
    polled: Option<Instant>,
}

/// Ping meter of one connection, shared by its game side and its reader thread. The reader
/// thread sends the pings, so they go on while the game is busy: a host takes a player it hears
/// nothing from for gone.
#[derive(Debug, Default)]
pub(crate) struct PingMeter(Mutex<Samples>);

impl PingMeter {
    fn samples(&self) -> std::sync::MutexGuard<'_, Samples> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The game looked at the connection.
    pub(crate) fn polled(&self, now: Instant) {
        self.samples().polled = Some(now);
    }

    /// The sequence number to send now, or `None` while no ping is due.
    pub(crate) fn due(&self, now: Instant) -> Option<u32> {
        let mut s = self.samples();
        if now.saturating_duration_since(*s.polled.get_or_insert(now)) >= BUSY_LIMIT {
            return None;
        }
        let wait = if s.waiting.is_some() { PING_LOST } else { PING_EVERY };
        if s.last_sent.is_some_and(|at| now.saturating_duration_since(at) < wait) {
            return None;
        }
        let seq = METER_SEQ | s.next;
        s.next = (s.next + 1) & !METER_SEQ;
        s.waiting = Some((seq, now));
        s.last_sent = Some(now);
        Some(seq)
    }

    /// Take the answer to `seq`. `true` when it was the meter's own ping.
    pub(crate) fn pong(&self, seq: u32, now: Instant) -> bool {
        if seq & METER_SEQ == 0 {
            return false;
        }
        let mut s = self.samples();
        if let Some((_, sent)) = s.waiting.take_if(|(waiting, _)| *waiting == seq) {
            let ms = now.saturating_duration_since(sent).as_secs_f32() * 1000.0;
            s.avg_ms = Some(s.avg_ms.map_or(ms, |avg| avg + (ms - avg) * NEWEST));
        }
        true
    }

    /// Round trip in whole milliseconds: the running average, or the age of an unanswered
    /// ping once that is worse, so a stalled link reads as lag at once. `None` before the
    /// first answer.
    pub(crate) fn ms(&self, now: Instant) -> Option<u32> {
        let s = self.samples();
        let avg = s.avg_ms?;
        let overdue = s.waiting.map_or(0.0, |(_, sent)| now.saturating_duration_since(sent).as_secs_f32() * 1000.0);
        Some(avg.max(overdue).round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_averages_and_shows_a_stalled_link() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let meter = PingMeter::default();
        let first = meter.due(at(0)).expect("the first ping goes out at once");
        assert_eq!(meter.ms(at(10)), None, "nothing measured yet");
        assert!(meter.pong(first, at(40)));
        assert_eq!(meter.ms(at(40)), Some(40));
        assert_eq!(meter.due(at(900)), None);
        let second = meter.due(at(1000)).expect("one a second");
        assert_ne!(first, second);
        assert!(meter.pong(first, at(1010)), "a late answer is swallowed");
        assert_eq!(meter.ms(at(1010)), Some(40), "and measures nothing");
        assert!(meter.pong(second, at(1140)));
        assert_eq!(meter.ms(at(1140)), Some(70), "40 + 0.3 * (140 - 40)");
        meter.due(at(2000)).unwrap();
        assert_eq!(meter.ms(at(2060)), Some(70));
        assert_eq!(meter.ms(at(4500)), Some(2500), "no answer for 2.5 s");
        assert_eq!(meter.due(at(4500)), None, "still waiting");
        assert!(meter.due(at(7000)).is_some(), "lost: ask again");
        assert!(!meter.pong(7, at(7001)), "a caller's own ping is passed on");
    }

    #[test]
    fn a_busy_game_is_answered_for_but_not_forever() {
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let meter = PingMeter::default();
        for secs in 0..180 {
            let seq = meter.due(at(secs)).unwrap_or_else(|| panic!("no ping after {secs} s of loading"));
            assert!(meter.pong(seq, at(secs)));
        }
        assert_eq!(meter.due(at(180)), None, "it hangs");
        meter.polled(at(200));
        assert!(meter.due(at(200)).is_some(), "it is back");
    }
}
