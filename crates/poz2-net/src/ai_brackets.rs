//! Issue #116: which levels of the AI a player would take, as four brackets to tick.
//!
//! A search names the brackets ([`crate::SearchOptions::ai_brackets`]); the matchmaker draws the
//! level when the match is made, every level of the ticked brackets being as likely as the next.
//! Clients and servers from before v0.99.2 know a single level only. Next to the brackets there is
//! always one for them ([`AiBrackets::stand_in`]).

use std::ops::RangeInclusive;

use poz2_sim::AiLevel;
use serde::{Deserialize, Serialize};

use crate::draft::splitmix64;

/// How many brackets there are.
pub const AI_BRACKETS: usize = 4;

/// Levels in each of them.
const PER_BRACKET: u8 = AiLevel::MAX / AI_BRACKETS as u8;

const ALL: u8 = (1 << AI_BRACKETS) - 1;

/// A set of brackets: 1–5, 6–10, 11–15 and 16–20. On the wire it is a number, with a bit for each
/// bracket, the lowest first. `0` says nothing: the one level named elsewhere counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub struct AiBrackets(u8);

impl From<u8> for AiBrackets {
    /// Bits nobody knows are dropped.
    fn from(bits: u8) -> Self {
        Self(bits & ALL)
    }
}

impl From<AiBrackets> for u8 {
    fn from(set: AiBrackets) -> u8 {
        set.0
    }
}

impl AiBrackets {
    pub const NONE: Self = Self(0);

    /// The bracket that `level` is in.
    pub fn of_level(level: u8) -> Self {
        Self(1 << ((AiLevel::new(level).get() - 1) / PER_BRACKET))
    }

    /// The levels of bracket `at`, `0` being the weakest.
    pub fn range(at: usize) -> RangeInclusive<u8> {
        let low = at as u8 * PER_BRACKET + 1;
        low..=low + PER_BRACKET - 1
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn has(self, at: usize) -> bool {
        at < AI_BRACKETS && self.0 & (1 << at) != 0
    }

    /// With bracket `at` ticked or not ticked any more. The last one stays.
    pub fn toggled(self, at: usize) -> Self {
        if at >= AI_BRACKETS {
            return self;
        }
        let set = Self(self.0 ^ (1 << at));
        if set.is_empty() { self } else { set }
    }

    /// Every level in the set, the lowest first.
    pub fn levels(self) -> Vec<u8> {
        (0..AI_BRACKETS).filter(|at| self.has(*at)).flat_map(Self::range).collect()
    }

    /// The level that speaks for the set to whoever knows a single one: a middle one of its levels.
    pub fn stand_in(self) -> u8 {
        let levels = self.levels();
        levels.get(levels.len().saturating_sub(1) / 2).copied().unwrap_or(AiLevel::DEFAULT)
    }

    /// `11–20`, or `1–5, 11–15` where there is a gap.
    pub fn label(self) -> String {
        let mut runs: Vec<(u8, u8)> = Vec::new();
        for range in (0..AI_BRACKETS).filter(|at| self.has(*at)).map(Self::range) {
            match runs.last_mut() {
                Some((_, high)) if *high + 1 == *range.start() => *high = *range.end(),
                _ => runs.push((*range.start(), *range.end())),
            }
        }
        let runs: Vec<String> = runs.into_iter().map(|(low, high)| format!("{low}\u{2013}{high}")).collect();
        runs.join(", ")
    }

    /// The levels as the queue compares them, or `level` alone when the set is empty.
    pub(crate) fn mask_or(self, level: u8) -> u32 {
        if self.is_empty() {
            return level_bit(level);
        }
        self.levels().into_iter().map(level_bit).sum()
    }
}

fn level_bit(level: u8) -> u32 {
    1 << (AiLevel::new(level).get() - 1)
}

/// One of the levels in `mask`, drawn with `seed`.
pub(crate) fn draw_level(mask: u32, seed: u64) -> Option<u8> {
    let levels: Vec<u8> = (AiLevel::MIN..=AiLevel::MAX).filter(|level| mask & level_bit(*level) != 0).collect();
    let at = splitmix64(seed ^ 0xA1_1E7E1) % levels.len().max(1) as u64;
    levels.get(at as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brackets_cover_every_level_once() {
        let all = AiBrackets::from(0xff);
        assert_eq!(all.levels(), (AiLevel::MIN..=AiLevel::MAX).collect::<Vec<u8>>());
        for level in AiLevel::MIN..=AiLevel::MAX {
            let own = AiBrackets::of_level(level);
            assert!(own.levels().contains(&level) && own.levels().len() == 5, "{level}");
            assert!(own.levels().contains(&own.stand_in()), "{level}");
        }
        assert_eq!(AiBrackets::of_level(0), AiBrackets::of_level(1));
        assert_eq!(AiBrackets::of_level(200), AiBrackets::of_level(20));
    }

    #[test]
    fn one_bracket_always_stays_ticked() {
        let set = AiBrackets::of_level(AiLevel::DEFAULT);
        assert_eq!(set.toggled(1), set);
        assert_eq!(set.toggled(9), set);
        let two = set.toggled(3);
        assert!(two.has(1) && two.has(3) && !two.has(0));
        assert_eq!(two.toggled(1), AiBrackets::of_level(20));
    }

    #[test]
    fn neighbours_read_as_one_range() {
        let set = |bits: u8| AiBrackets::from(bits).label();
        assert_eq!(set(0b0010), "6\u{2013}10");
        assert_eq!(set(0b1100), "11\u{2013}20");
        assert_eq!(set(0b0101), "1\u{2013}5, 11\u{2013}15");
        assert_eq!(set(0b1111), "1\u{2013}20");
        assert_eq!(set(0), "");
    }

    #[test]
    fn every_level_is_as_likely_as_the_next() {
        let mask = AiBrackets::from(0b1010).mask_or(1);
        let mut drawn = [0u32; 21];
        for seed in 0..10_000u64 {
            drawn[usize::from(draw_level(mask, splitmix64(seed)).unwrap())] += 1;
        }
        for (level, n) in drawn.iter().enumerate() {
            let wanted = (6..=10).contains(&level) || (16..=20).contains(&level);
            assert!(if wanted { (850..1150).contains(n) } else { *n == 0 }, "level {level}: {n}");
        }
        assert_eq!(draw_level(AiBrackets::NONE.mask_or(7), 3), Some(7));
        assert_eq!(draw_level(0, 3), None);
    }

    #[test]
    fn it_travels_as_a_number() {
        let set = AiBrackets::from(0b0110);
        assert_eq!(serde_json::to_string(&set).unwrap(), "6");
        assert_eq!(serde_json::from_str::<AiBrackets>("246").unwrap(), set);
    }
}
