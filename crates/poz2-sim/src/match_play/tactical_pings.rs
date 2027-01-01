//! Tactical pings on the map.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{PlayerId, SimWorld, TeamId};

// ---------------------------------------------------------------------------------------
// 3. Tactical pings
// ---------------------------------------------------------------------------------------

/// A minimap ping: the classic one (`Default`) or a typed tactical call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TacticalPingKind {
    #[default]
    Default,
    Attack,
    Defend,
    NeedHelp,
    Danger,
    /// "Take this point" (#151). Last, so the older kinds keep their numbers.
    Capture,
}

/// A ping a teammate shows ([`SimWorld::last_tactical_pings`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TacticalPingEvent {
    pub tick: u64,
    pub player: PlayerId,
    pub team: TeamId,
    pub kind: TacticalPingKind,
    pub x: f32,
    pub z: f32,
}

/// The ping flood window (5 s).
pub const PING_WINDOW_TICKS: u64 = 40;
/// Pings one player may place per window; more are dropped.
pub const PING_MAX_PER_WINDOW: usize = 3;

impl SimWorld {
    /// [`SimCommand::TacticalPing`]: mark `(x, z)` for the sender's team. At most
    /// [`PING_MAX_PER_WINDOW`] per player per [`PING_WINDOW_TICKS`]; returns whether it
    /// was placed.
    pub fn place_tactical_ping(
        &mut self,
        player: PlayerId,
        kind: TacticalPingKind,
        x: f32,
        z: f32,
    ) -> bool {
        if !x.is_finite() || !z.is_finite() || self.players.get(player as usize).is_none() {
            return false;
        }
        let tick = self.tick;
        let recent = self.m40.ping_ticks.entry(player).or_default();
        recent.retain(|&t| t + PING_WINDOW_TICKS > tick);
        if recent.len() >= PING_MAX_PER_WINDOW {
            return false;
        }
        recent.push(tick);
        let (x, z) = self.whole_map_bounds().clamp(x, z);
        let team = self.player_team(player);
        self.m40.pending_pings.push(TacticalPingEvent {
            tick,
            player,
            team,
            kind,
            x,
            z,
        });
        self.note_team_call(player, kind, x, z);
        true
    }

    /// This tick's pings `team` sees.
    pub fn tactical_pings_for_team(
        &self,
        team: TeamId,
    ) -> impl Iterator<Item = &TacticalPingEvent> + '_ {
        self.last_tactical_pings
            .iter()
            .filter(move |p| p.team == team)
    }
}
