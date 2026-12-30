//! What every host does to a chat line before anybody reads it: clean it, and hold back a
//! connection that sends too many.

use std::collections::VecDeque;

/// Longest chat line, in characters.
pub const MAX_CHAT_CHARS: usize = 240;
/// Lines one connection may send within [`CHAT_WINDOW_MS`].
pub const CHAT_BURST: usize = 5;
pub const CHAT_WINDOW_MS: u64 = 5_000;

/// What a sender over the limit is told. Nobody is ever kicked for it.
pub(crate) const CHAT_TOO_FAST: &str = "You are sending messages too fast. Please wait a few seconds.";

/// A line as the others may see it: no control characters, trimmed, at most
/// [`MAX_CHAT_CHARS`] long. `None` when nothing is left.
pub(crate) fn clean_chat(text: &str) -> Option<String> {
    let printable: String = text.chars().filter(|c| !c.is_control()).collect();
    let line: String = printable.trim().chars().take(MAX_CHAT_CHARS).collect();
    let line = line.trim_end();
    (!line.is_empty()).then(|| line.to_string())
}

/// When one connection's latest lines went out.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChatLimiter {
    sent: VecDeque<u64>,
}

impl ChatLimiter {
    /// Whether another line may go out at `now_ms`. A refused one does not count, so whoever
    /// waits the window out can always talk again.
    pub(crate) fn allow(&mut self, now_ms: u64) -> bool {
        self.allow_within(now_ms, CHAT_BURST, CHAT_WINDOW_MS)
    }

    /// [`Self::allow`] with limits of its own: at most `burst` lines within `window_ms`.
    pub(crate) fn allow_within(&mut self, now_ms: u64, burst: usize, window_ms: u64) -> bool {
        let ok = self.count_within(now_ms, window_ms) < burst;
        if ok {
            self.sent.push_back(now_ms);
        }
        ok
    }

    /// How many lines went out within the last `window_ms`.
    pub(crate) fn count_within(&mut self, now_ms: u64, window_ms: u64) -> usize {
        while self.sent.front().is_some_and(|&at| now_ms.saturating_sub(at) >= window_ms) {
            self.sent.pop_front();
        }
        self.sent.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_cleaned_and_capped() {
        assert_eq!(clean_chat("  hold\u{7} the\r\n bridge\t "), Some("hold the bridge".into()));
        assert_eq!(clean_chat(" \n\t\u{0} "), None);
        assert_eq!(clean_chat(&"ü".repeat(900)).unwrap().chars().count(), MAX_CHAT_CHARS);
    }

    #[test]
    fn the_window_slides() {
        let mut limiter = ChatLimiter::default();
        for at in [0, 100, 200, 300, 400] {
            assert!(limiter.allow(at));
        }
        assert!(!limiter.allow(500));
        assert!(!limiter.allow(4_999));
        assert!(limiter.allow(5_000), "the first line is out of the window");
        assert!(!limiter.allow(5_050), "the second is not");
        assert!(limiter.allow(5_100));
    }
}
