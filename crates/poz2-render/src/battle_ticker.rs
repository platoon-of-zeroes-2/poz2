//! Which battle tickers the viewer reads.

use crate::{FogPov, pov_team};
use poz2_sim::{BattleTicker, PlayerId, SimWorld};

/// Whether the viewer reads ticker `t` (BUG-293): what the viewed team sees, the
/// construction experience of any base building, and the answer to the local player's own
/// order wherever it was aimed.
pub(crate) fn ticker_readable(world: &SimWorld, t: &BattleTicker, pov: FogPov, pid: PlayerId) -> bool {
    let Some(team) = pov_team(pov) else { return true };
    if world.players.get(pid as usize).is_some_and(|p| p.team == team) {
        world.ticker_visible_to_player(t, pid)
    } else {
        world.ticker_visible_to_team(t, team)
    }
}
