//! Allies and Axis: which side each team fights on, and which side of the map it starts from.

use serde::{Deserialize, Serialize};

use crate::draft::splitmix64;
use crate::ladder::faction_is_allied;

/// Which end of the map each team starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MapSides {
    /// Team 1 at the map's first side.
    #[default]
    Standard,
    /// Team 1 at the map's second side.
    Swapped,
    /// The lobby's own coin decides ([`map_sides_swapped`]), and everybody sees which way it
    /// fell before the match, so that starts can be picked.
    Random,
}

/// The coin [`MapSides::Random`] flips: the same for everybody who knows the lobby's `seed`.
pub fn map_sides_swapped(seed: u64) -> bool {
    // The match itself draws from this seed too; the constant keeps the two apart.
    splitmix64(seed ^ 0x51DE_5A1D_E5C0_1217) >> 63 == 1
}

impl MapSides {
    /// Whether the teams start at each other's side in a lobby with this `seed`.
    pub fn swapped(self, seed: u64) -> bool {
        match self {
            Self::Standard => false,
            Self::Swapped => true,
            Self::Random => map_sides_swapped(seed),
        }
    }
}

/// Which team is the Allies in a new lobby, until somebody picks an army (issue #63).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ArmySides {
    /// Team 1, and so whoever joins first.
    #[default]
    AlliesFirst,
    /// Team 2.
    AxisFirst,
    /// The lobby's own coin decides, as for [`MapSides::Random`].
    Random,
}

impl ArmySides {
    /// The team (`0` or `1`) that is the Allies in a lobby with this `seed`.
    pub fn allies_team(self, seed: u64) -> u8 {
        match self {
            Self::AlliesFirst => 0,
            Self::AxisFirst => 1,
            // Another constant than the map's coin: the two have to fall independently.
            Self::Random => (splitmix64(seed ^ 0xA111_50FA_8155_1DE5) >> 63) as u8,
        }
    }
}

/// The army an open seat of `team` shows while `allies_team` is the Allies.
pub(crate) fn stock_faction(team: u8, allies_team: u8) -> &'static str {
    if team.min(1) == allies_team { "soviet" } else { "german" }
}

/// Why these armies, as `(team, faction code)`, may not fight each other, or `None`. Each team
/// fights on one side, and the two teams on different ones. Codes nobody here knows (a mod's own
/// faction) are taken on trust, and a team without an army decides nothing.
pub fn army_conflict<'a>(armies: impl IntoIterator<Item = (u8, &'a str)>) -> Option<String> {
    // Per team, whether it has Allied and whether it has Axis armies.
    let mut has = [[false; 2]; 2];
    for (team, code) in armies {
        if let Some(allied) = faction_is_allied(code) {
            has[usize::from(team.min(1))][usize::from(!allied)] = true;
        }
    }
    for (team, sides) in has.iter().enumerate() {
        if *sides == [true, true] {
            return Some(format!(
                "Team {} has both Allied and Axis armies; everybody on a team has to fight on the same side",
                team + 1
            ));
        }
    }
    let name = |sides: [bool; 2]| if sides[0] { "Allied" } else { "Axis" };
    (has[0] == has[1] && has[0] != [false, false]).then(|| {
        format!("both teams have {} armies; one team has to be the Allies and the other the Axis", name(has[0]))
    })
}

/// The side `team` fights on (`true` for the Allies): that of its own `(team, faction code)`
/// armies, else the one the other team left, else the Allies for `allies_team`.
pub(crate) fn team_is_allied<'a>(
    armies: impl IntoIterator<Item = (u8, &'a str)>,
    team: u8,
    allies_team: u8,
) -> bool {
    let mut other = None;
    for (at, code) in armies {
        match faction_is_allied(code) {
            Some(allied) if at == team => return allied,
            Some(allied) => other = other.or(Some(allied)),
            None => {}
        }
    }
    other.map_or(team == allies_team, |allied| !allied)
}

/// The army a player of `code` leads on the Allied or Axis side: their own when it belongs
/// there (or nobody can tell), else that side's first one.
pub(crate) fn army_for_side(code: &str, allied: bool) -> String {
    match faction_is_allied(code) {
        Some(theirs) if theirs != allied => if allied { "soviet" } else { "german" }.to_string(),
        _ => code.to_string(),
    }
}

/// Most commanders, and most Intel Bulletins, one player takes into a match.
pub const MAX_LOADOUT_PICKS: usize = 3;

/// A loadout as a client sent it: at most [`MAX_LOADOUT_PICKS`], each once, no zero.
pub(crate) fn clean_picks(ids: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for &id in ids {
        if id != 0 && !out.contains(&id) && out.len() < MAX_LOADOUT_PICKS {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_is_allies_against_axis() {
        for (armies, legal) in [
            (vec![(0, "soviet"), (1, "german")], true),
            (vec![(0, "west_german"), (1, "aef"), (0, "german"), (1, "british")], true),
            (vec![(0, "soviet"), (1, "aef")], false),
            (vec![(0, "german"), (1, "west_german")], false),
            (vec![(0, "soviet"), (0, "german"), (1, "west_german")], false),
            (vec![(0, "soviet"), (1, "german"), (1, "british")], false),
            (vec![(0, "soviet"), (0, "aef")], true),
            (vec![(0, "soviet"), (0, "somebodys_mod"), (1, "somebodys_mod")], true),
            (vec![], true),
        ] {
            assert_eq!(army_conflict(armies.iter().copied()).is_none(), legal, "{armies:?}");
        }
        let why = army_conflict([(0, "soviet"), (1, "aef")]).unwrap();
        assert!(why.contains("both teams have Allied armies"), "{why}");
        let why = army_conflict([(0, "soviet"), (1, "aef"), (1, "german")]).unwrap();
        assert!(why.starts_with("Team 2 has both"), "{why}");
    }

    #[test]
    fn a_team_without_an_army_takes_the_side_that_is_left() {
        assert!(team_is_allied([], 0, 0));
        assert!(!team_is_allied([], 1, 0));
        assert!(!team_is_allied([], 0, 1) && team_is_allied([], 1, 1), "as the coin fell");
        assert!(team_is_allied([(0, "german")], 1, 0));
        assert!(!team_is_allied([(1, "aef")], 0, 0));
        assert!(team_is_allied([(0, "soviet"), (1, "british")], 1, 0), "its own armies come first");
        assert_eq!(army_for_side("aef", true), "aef");
        assert_eq!(army_for_side("aef", false), "german");
        assert_eq!(army_for_side("okw", true), "soviet");
        assert_eq!(army_for_side("somebodys_mod", true), "somebodys_mod");
    }

    /// Every peer has to flip the same way, on every machine and in every later build of a
    /// match's replay.
    #[test]
    fn the_coin_is_fair_and_the_same_for_everybody() {
        let heads = (0..10_000u64).filter(|seed| map_sides_swapped(*seed)).count();
        assert!((4_700..5_300).contains(&heads), "{heads}");
        let first: Vec<bool> = (0..8).map(map_sides_swapped).collect();
        assert_eq!(first, (0..8).map(|seed| MapSides::Random.swapped(seed)).collect::<Vec<_>>());
        assert!(!MapSides::Standard.swapped(3) && MapSides::Swapped.swapped(3));
    }

    /// Issue #63: neither side of the war comes with the first seat, nor with an end of the map.
    #[test]
    fn the_armies_coin_is_fair_and_has_nothing_to_do_with_the_maps() {
        let mut seen = [[0u32; 2]; 2];
        for seed in 0..10_000u64 {
            let axis_first = usize::from(ArmySides::Random.allies_team(seed));
            seen[axis_first][usize::from(map_sides_swapped(seed))] += 1;
        }
        assert!(seen.iter().flatten().all(|n| (2_300..2_700).contains(n)), "{seen:?}");
        assert_eq!((ArmySides::AlliesFirst.allies_team(3), ArmySides::AxisFirst.allies_team(3)), (0, 1));
        assert_eq!([0, 1].map(|team| stock_faction(team, 0)), ["soviet", "german"]);
        assert_eq!([0, 1].map(|team| stock_faction(team, 1)), ["german", "soviet"]);
    }

    #[test]
    fn loadout_picks_are_three_different_ones() {
        assert_eq!(clean_picks(&[7, 0, 7, 8, 9, 10]), [7, 8, 9]);
        assert!(clean_picks(&[]).is_empty());
    }
}
