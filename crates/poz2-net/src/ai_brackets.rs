//! Issue #116: which levels of the AI a player would take: any of the twenty, picked one by one, as
//! a range, or a bracket of five at a time.
//!
//! A search names them as a set ([`AiLevels`], [`crate::SearchOptions::ai_level_mask`]); the
//! matchmaker draws the level when the match is made, every level of the set being as likely as the
//! next.
//!
//! Two older ways to say it travel along. A server of v0.99.2 knows whole brackets
//! ([`AiBrackets`]), and goes by the one level named elsewhere when there are none; one from before
//! that knows the single level only ([`AiLevels::stand_in`]). Neither is ever told a level the
//! player did not pick, so a single rank is that rank on every server.

use std::ops::RangeInclusive;

use poz2_sim::AiLevel;
use serde::{Deserialize, Serialize};

use crate::draft::splitmix64;

/// How many brackets there are: 1–5, 6–10, 11–15 and 16–20.
pub const AI_BRACKETS: usize = 4;

/// Levels in each of them.
const PER_BRACKET: u8 = AiLevel::MAX / AI_BRACKETS as u8;

/// The levels of bracket `at`, `0` being the weakest.
pub fn ai_bracket(at: usize) -> RangeInclusive<u8> {
    let low = at as u8 * PER_BRACKET + 1;
    low..=low + PER_BRACKET - 1
}

/// A set of levels. On the wire it is a number, with a bit for each level, the lowest first. `0`
/// says nothing: what the older fields say counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub struct AiLevels(u32);

impl From<u32> for AiLevels {
    /// Bits nobody knows are dropped.
    fn from(bits: u32) -> Self {
        Self(bits & ((1 << AiLevel::MAX) - 1))
    }
}

impl From<AiLevels> for u32 {
    fn from(set: AiLevels) -> u32 {
        set.0
    }
}

impl From<AiBrackets> for AiLevels {
    fn from(set: AiBrackets) -> Self {
        (0..AI_BRACKETS).filter(|at| set.0 & (1 << at) != 0).map(Self::bracket).fold(Self::NONE, Self::with)
    }
}

/// The levels named, those there are not left out.
impl FromIterator<u8> for AiLevels {
    fn from_iter<T: IntoIterator<Item = u8>>(levels: T) -> Self {
        let known = levels.into_iter().filter(|level| (AiLevel::MIN..=AiLevel::MAX).contains(level));
        known.map(Self::only).fold(Self::NONE, Self::with)
    }
}

impl AiLevels {
    pub const NONE: Self = Self(0);

    /// This level alone.
    pub fn only(level: u8) -> Self {
        Self(1 << (AiLevel::new(level).get() - 1))
    }

    /// Every level from one to the other, whichever is the higher.
    pub fn span(one: u8, other: u8) -> Self {
        (one.min(other)..=one.max(other)).collect()
    }

    /// Every level of bracket `at`; none where there is no such bracket.
    pub fn bracket(at: usize) -> Self {
        if at < AI_BRACKETS { ai_bracket(at).collect() } else { Self::NONE }
    }

    /// The bracket that `level` is in.
    pub fn bracket_of(level: u8) -> Self {
        Self::bracket(usize::from((AiLevel::new(level).get() - 1) / PER_BRACKET))
    }

    pub fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The levels in both.
    pub fn common(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn has(self, level: u8) -> bool {
        (AiLevel::MIN..=AiLevel::MAX).contains(&level) && !self.common(Self::only(level)).is_empty()
    }

    /// Whether all of bracket `at` is in the set.
    pub fn has_bracket(self, at: usize) -> bool {
        let bracket = Self::bracket(at);
        !bracket.is_empty() && self.common(bracket) == bracket
    }

    /// Every level in the set, the lowest first.
    pub fn levels(self) -> Vec<u8> {
        (AiLevel::MIN..=AiLevel::MAX).filter(|level| self.has(*level)).collect()
    }

    /// The level, when there is just one.
    pub fn single(self) -> Option<u8> {
        (self.0.count_ones() == 1).then(|| self.0.trailing_zeros() as u8 + AiLevel::MIN)
    }

    /// With all of bracket `at` in the set, or none of it where all of it was. The last levels stay.
    pub fn toggled_bracket(self, at: usize) -> Self {
        let bracket = Self::bracket(at);
        if !self.has_bracket(at) {
            return self.with(bracket);
        }
        let rest = Self(self.0 & !bracket.0);
        if rest.is_empty() { self } else { rest }
    }

    /// What picking `level` by itself makes of the set: that level alone, and with one level there
    /// already, every level from that one to this.
    pub fn picked(self, level: u8) -> Self {
        match self.single() {
            Some(one) => Self::span(one, AiLevel::new(level).get()),
            None => Self::only(level),
        }
    }

    /// The level that speaks for the set to whoever knows a single one: a middle one of its levels.
    pub fn stand_in(self) -> u8 {
        let levels = self.levels();
        levels.get(levels.len().saturating_sub(1) / 2).copied().unwrap_or(AiLevel::DEFAULT)
    }

    /// The set for a server or client of v0.99.2: the brackets that are in it from end to end.
    pub fn whole_brackets(self) -> AiBrackets {
        AiBrackets((0..AI_BRACKETS).filter(|at| self.has_bracket(*at)).map(|at| 1 << at).sum())
    }

    /// `Rank 20`, `Ranks 18–20`, or `Ranks 1–5, 18–20` where there is a gap. Nothing for an empty
    /// set.
    pub fn label(self) -> String {
        let mut runs: Vec<(u8, u8)> = Vec::new();
        for level in self.levels() {
            match runs.last_mut() {
                Some((_, high)) if *high + 1 == level => *high = level,
                _ => runs.push((level, level)),
            }
        }
        let name = |(low, high): (u8, u8)| if low == high { low.to_string() } else { format!("{low}\u{2013}{high}") };
        let runs: Vec<String> = runs.into_iter().map(name).collect();
        match self.levels().len() {
            0 => String::new(),
            1 => format!("Rank {}", runs[0]),
            _ => format!("Ranks {}", runs.join(", ")),
        }
    }

    /// One of the levels, drawn with `seed`.
    pub(crate) fn draw(self, seed: u64) -> Option<u8> {
        let levels = self.levels();
        let at = splitmix64(seed ^ 0xA1_1E7E1) % levels.len().max(1) as u64;
        levels.get(at as usize).copied()
    }
}

/// The brackets as v0.99.2 sends and reads them: a number, with a bit for each, the lowest first.
/// `0` says nothing: the one level named elsewhere counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub struct AiBrackets(u8);

impl From<u8> for AiBrackets {
    /// Bits nobody knows are dropped.
    fn from(bits: u8) -> Self {
        Self(bits & ((1 << AI_BRACKETS) - 1))
    }
}

impl From<AiBrackets> for u8 {
    fn from(set: AiBrackets) -> u8 {
        set.0
    }
}

impl AiBrackets {
    pub const NONE: Self = Self(0);

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(levels: &[u8]) -> AiLevels {
        levels.iter().copied().collect()
    }

    #[test]
    fn the_brackets_cover_every_level_once() {
        let all = AiLevels::from(AiBrackets::from(0xff));
        assert_eq!(all.levels(), (AiLevel::MIN..=AiLevel::MAX).collect::<Vec<u8>>());
        for level in AiLevel::MIN..=AiLevel::MAX {
            let own = AiLevels::bracket_of(level);
            assert!(own.has(level) && own.levels().len() == 5 && own.has(own.stand_in()), "{level}");
            assert_eq!((0..AI_BRACKETS).filter(|at| own.has_bracket(*at)).count(), 1, "{level}");
        }
        assert_eq!(AiLevels::bracket_of(0), AiLevels::bracket_of(1));
        assert_eq!(AiLevels::bracket_of(200), AiLevels::bracket_of(20));
        assert!(AiLevels::bracket(AI_BRACKETS).is_empty() && !all.has_bracket(AI_BRACKETS));
    }

    #[test]
    fn something_always_stays_ticked() {
        let set = AiLevels::bracket_of(AiLevel::DEFAULT);
        assert_eq!(set.toggled_bracket(1), set);
        assert_eq!(set.toggled_bracket(9), set);
        let two = set.toggled_bracket(3);
        assert!(two.has_bracket(1) && two.has_bracket(3) && !two.has_bracket(0));
        assert_eq!(two.toggled_bracket(1), AiLevels::bracket_of(20));
    }

    #[test]
    fn a_bracket_that_is_there_in_part_is_filled_first() {
        let top = AiLevels::only(20);
        assert!(!top.has_bracket(3));
        assert_eq!(top.toggled_bracket(3), AiLevels::bracket(3));
        // Another bracket leaves the one rank as it is, and goes again without it.
        let both = top.toggled_bracket(0);
        assert_eq!(both, set(&[1, 2, 3, 4, 5, 20]));
        assert_eq!(both.toggled_bracket(0), top);
    }

    /// One click for a rank, one more for a range.
    #[test]
    fn a_rank_is_picked_alone_and_then_as_a_range() {
        let brackets = AiLevels::bracket(1).toggled_bracket(3);
        let one = brackets.picked(20);
        assert_eq!((one.single(), one.levels()), (Some(20), vec![20]));
        assert_eq!(one.picked(20), one, "the same again changes nothing");
        assert_eq!(one.picked(18), AiLevels::span(18, 20));
        assert_eq!(AiLevels::only(18).picked(20), AiLevels::span(20, 18));
        // A range is over with the next pick, on either side of it or in it.
        for level in [19, 3, 18] {
            assert_eq!(AiLevels::span(18, 20).picked(level), AiLevels::only(level));
        }
        assert_eq!(AiLevels::NONE.picked(99), AiLevels::only(20));
        assert_eq!(AiLevels::NONE.single(), None);
    }

    #[test]
    fn levels_there_are_not_are_left_out() {
        assert_eq!(set(&[0, 1, 20, 21, 255]), set(&[1, 20]));
        assert!(!set(&[1, 20]).has(0) && !set(&[1, 20]).has(21));
        assert_eq!(AiLevels::from(u32::MAX).levels().len(), 20);
        assert!(AiLevels::from(1 << 20).is_empty());
    }

    #[test]
    fn neighbours_read_as_one_range() {
        let label = |levels: AiLevels| levels.label();
        assert_eq!(label(AiLevels::only(20)), "Rank 20");
        assert_eq!(label(AiLevels::span(18, 20)), "Ranks 18\u{2013}20");
        assert_eq!(label(AiLevels::span(10, 11)), "Ranks 10\u{2013}11");
        assert_eq!(label(AiLevels::bracket(2).with(AiLevels::bracket(3))), "Ranks 11\u{2013}20");
        assert_eq!(label(AiLevels::bracket(0).with(AiLevels::span(18, 20))), "Ranks 1\u{2013}5, 18\u{2013}20");
        assert_eq!(label(AiLevels::bracket(0).with(AiLevels::only(20))), "Ranks 1\u{2013}5, 20");
        assert_eq!(label(AiLevels::span(1, 20)), "Ranks 1\u{2013}20");
        assert_eq!(label(AiLevels::NONE), "");
    }

    /// Whatever an older build makes of a set, it is a level in it, and a single rank stays that.
    #[test]
    fn older_builds_are_told_no_level_outside_the_set() {
        let sets = (0..1 << AI_BRACKETS).map(|bits| AiLevels::from(AiBrackets::from(bits)));
        let spans = (1..=20).flat_map(|low| (low..=20).map(move |high| AiLevels::span(low, high)));
        for set in sets.chain(spans).filter(|set| !set.is_empty()) {
            assert!(set.has(set.stand_in()), "{set:?}");
            let brackets = AiLevels::from(set.whole_brackets());
            assert_eq!(brackets.common(set), brackets, "{set:?}");
            if let Some(level) = set.single() {
                assert_eq!((set.stand_in(), set.whole_brackets()), (level, AiBrackets::NONE));
            }
        }
        for bits in 0..1 << AI_BRACKETS {
            assert_eq!(AiLevels::from(AiBrackets::from(bits)).whole_brackets(), AiBrackets::from(bits));
        }
        assert!(AiLevels::span(18, 20).whole_brackets().is_empty());
        assert_eq!(AiLevels::span(18, 20).stand_in(), 19);
        assert_eq!(u8::from(AiLevels::span(9, 20).whole_brackets()), 0b1100);
    }

    #[test]
    fn every_level_is_as_likely_as_the_next() {
        let drawn = |set: AiLevels, draws: u64| {
            let mut drawn = [0u32; 21];
            (0..draws).for_each(|seed| drawn[usize::from(set.draw(splitmix64(seed)).unwrap())] += 1);
            drawn
        };
        let cases = [
            AiLevels::bracket(1).with(AiLevels::bracket(3)),
            AiLevels::span(18, 20),
            AiLevels::bracket(0).with(AiLevels::only(20)),
            AiLevels::only(20),
        ];
        for set in cases {
            let n = set.levels().len() as u64;
            for (level, times) in drawn(set, 1_000 * n).iter().enumerate() {
                let wanted = set.has(level as u8);
                assert!(if wanted { (850..1150).contains(times) } else { *times == 0 }, "{set:?}, level {level}: {times}");
            }
        }
        assert_eq!(AiLevels::NONE.draw(3), None);
    }

    #[test]
    fn they_travel_as_numbers() {
        let levels = AiLevels::span(18, 20);
        assert_eq!(serde_json::to_string(&levels).unwrap(), "917504");
        assert_eq!(serde_json::from_str::<AiLevels>("917504").unwrap(), levels);
        assert_eq!(serde_json::from_str::<AiLevels>("4294967295").unwrap(), AiLevels::span(1, 20));
        let brackets = AiBrackets::from(0b0110);
        assert_eq!(serde_json::to_string(&brackets).unwrap(), "6");
        assert_eq!(serde_json::from_str::<AiBrackets>("246").unwrap(), brackets);
    }
}
