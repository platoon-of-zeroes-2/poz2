//! The seconds between a host's Start and the match, in which every player may still say no.
//!
//! [`crate::NetHost`] and [`crate::SessionCore`] both run one when two or more people sit in the
//! lobby. This is what they share: the clock, and what else calls the start off (a player who
//! leaves or changes teams, another map, armies or builds that no longer go together). It knows
//! no sockets and reads no clock of its own.

/// How long the players have to call a start off.
pub const START_COUNTDOWN_MS: u32 = 5_000;

/// Fewer people than this in the lobby have nobody to wait for.
pub(crate) const MIN_PLAYERS: usize = 2;

/// Somebody who is there while the countdown runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attendee {
    pub seat: u8,
    pub name: String,
    pub team: u8,
}

#[derive(Debug)]
pub(crate) struct StartCountdown {
    until_ms: u64,
    length_ms: u32,
    map: String,
    players: Vec<Attendee>,
}

impl StartCountdown {
    pub fn new(now_ms: u64, length_ms: u32, map: &str, players: Vec<Attendee>) -> Self {
        Self { until_ms: now_ms + u64::from(length_ms), length_ms, map: map.to_string(), players }
    }

    /// What is left, in whole seconds rounded up: 5000 down to 1000, and `0` when the match is
    /// due.
    pub fn left_ms(&self, now_ms: u64) -> u32 {
        let left = self.until_ms.saturating_sub(now_ms).min(u64::from(self.length_ms)) as u32;
        (left.div_ceil(1000) * 1000).min(self.length_ms)
    }

    /// What the lobby as it is now does to the start: the words that call it off, or `None`
    /// when it stands. Somebody who comes in late plays along and counts from then on.
    pub fn broken_by(&mut self, map: &str, players: Vec<Attendee>, conflict: Option<String>) -> Option<String> {
        for before in &self.players {
            match players.iter().find(|now| now.seat == before.seat) {
                None => return Some(format!("Start cancelled: {} left", before.name)),
                Some(now) if now.team != before.team => {
                    return Some(format!("Start cancelled: {} switched teams", before.name));
                }
                Some(_) => {}
            }
        }
        if self.map != map {
            return Some("Start cancelled: the map was changed".to_string());
        }
        if let Some(why) = conflict {
            return Some(format!("Start cancelled: {why}"));
        }
        self.players = players;
        None
    }
}

/// What everybody reads when a player calls the start off.
pub(crate) fn cancelled_by(name: &str) -> String {
    format!("Start cancelled by {name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attendee(seat: u8, team: u8) -> Attendee {
        Attendee { seat, name: format!("Player {seat}"), team }
    }

    fn countdown() -> StartCountdown {
        StartCountdown::new(10_000, START_COUNTDOWN_MS, "2p_test", vec![attendee(1, 0), attendee(2, 1)])
    }

    #[test]
    fn the_seconds_count_down_to_nothing() {
        let countdown = countdown();
        let shown: Vec<u32> = (0..=5).map(|s| countdown.left_ms(10_000 + s * 1000)).collect();
        assert_eq!(shown, [5000, 4000, 3000, 2000, 1000, 0]);
        assert_eq!(countdown.left_ms(14_999), 1000, "the last second is shown to its end");
        assert_eq!(countdown.left_ms(0), 5000, "a clock that ran backwards adds nothing");
        assert_eq!(StartCountdown::new(0, 300, "", Vec::new()).left_ms(100), 300);
    }

    #[test]
    fn what_changes_the_match_calls_the_start_off() {
        let both = || vec![attendee(1, 0), attendee(2, 1)];
        assert_eq!(countdown().broken_by("2p_test", both(), None), None);
        let words = |map: &str, players: Vec<Attendee>, conflict: Option<&str>| {
            countdown().broken_by(map, players, conflict.map(str::to_string)).expect("called off")
        };
        assert_eq!(words("2p_test", vec![attendee(1, 0)], None), "Start cancelled: Player 2 left");
        assert_eq!(
            words("2p_test", vec![attendee(1, 0), attendee(2, 0)], None),
            "Start cancelled: Player 2 switched teams"
        );
        assert_eq!(words("2p_other", both(), None), "Start cancelled: the map was changed");
        assert_eq!(words("2p_test", both(), Some("two builds")), "Start cancelled: two builds");
    }

    #[test]
    fn a_late_player_is_welcome_and_then_counts() {
        let mut countdown = countdown();
        let three = vec![attendee(1, 0), attendee(2, 1), attendee(3, 0)];
        assert_eq!(countdown.broken_by("2p_test", three, None), None);
        let gone = countdown.broken_by("2p_test", vec![attendee(1, 0), attendee(2, 1)], None);
        assert_eq!(gone.as_deref(), Some("Start cancelled: Player 3 left"));
    }
}
