//! The start positions a team picks before the match.
//!
//! * **Team start picks.** [`crate::MatchRules::team_start_assignments`] seats each player
//!   on the start their team chose for them, kept secret from the enemy team by `poz2-net`.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use crate::PlayerId;

// ------------------------------------------------------------------ team start picks

/// Start slot (index into the side's start list) for every player of `players`
/// (`(team, ...)` in setup order): the team's pick where it made one, else the lowest free
/// slot of that side. Picks out of range or claimed twice fall back to the free slots.
pub fn resolve_team_start_slots(
    teams: &[u8],
    side_sizes: [usize; 2],
    picks: &[(PlayerId, usize)],
) -> Vec<usize> {
    let pick_of: BTreeMap<PlayerId, usize> = picks.iter().copied().collect();
    let mut out = vec![usize::MAX; teams.len()];
    let mut taken: [Vec<bool>; 2] = [
        vec![false; side_sizes[0].max(1)],
        vec![false; side_sizes[1].max(1)],
    ];
    for (i, &t) in teams.iter().enumerate() {
        let side = usize::from(t.min(1));
        if let Some(&want) = pick_of.get(&(i as PlayerId))
            && want < side_sizes[side]
            && !taken[side][want]
        {
            taken[side][want] = true;
            out[i] = want;
        }
    }
    let mut overflow = [0usize; 2];
    for (i, &t) in teams.iter().enumerate() {
        if out[i] != usize::MAX {
            continue;
        }
        let side = usize::from(t.min(1));
        let free = taken[side].iter().take(side_sizes[side]).position(|t| !t);
        match free {
            Some(k) => {
                taken[side][k] = true;
                out[i] = k;
            }
            // More players than starts: the extra bases beside the side's starts, as the
            // seat order does.
            None => {
                out[i] = side_sizes[side] + overflow[side];
                overflow[side] += 1;
            }
        }
    }
    out
}
