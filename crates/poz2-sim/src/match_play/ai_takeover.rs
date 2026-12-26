//! Handing an army to the AI, and when it may pick a commander.
//!
//! * **AI takeover waits before it picks a commander (BUG-083).** An army handed to the AI
//!   ([`SimWorld::set_ai_takeover`]) used to lock in a commander on the AI's first think.
//!   The sim now keeps each seat's continuous takeover clock ([`M53State::ai_takeover_since`],
//!   in the state hash) and refuses `SelectCommander` / `SelectRetailCommander` for that
//!   seat until the takeover has run longer than [`AI_TAKEOVER_COMMANDER_DELAY_TICKS`]
//!   (300 s). Toggling takeover off and on restarts the clock. CPU seats never take over, so
//!   they pick as before; a human who picks a commander first takes control back.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{PlayerId, SIM_DT, SIM_TICK_HZ, SimWorld, TickerKind};

// ---------------------------------------------------------------------------------------
// 5. AI takeover
// ---------------------------------------------------------------------------------------

/// The default idle time before AI takes over an AFK player's army (s): JD's "more than 1
/// minute". The renderer's Options offer [`AI_TAKEOVER_AFK_SHORT_SECS`] too.
pub const AI_TAKEOVER_AFK_DEFAULT_SECS: f32 = 60.0;
/// The shorter AFK option (s).
pub const AI_TAKEOVER_AFK_SHORT_SECS: f32 = 30.0;

impl SimWorld {
    /// [`crate::SimCommand::SetAiTakeover`]: hand `player_id`'s army to the AI controller
    /// (or take it back). Part of the lockstep state (`state_hash`), so every peer agrees
    /// who commands an army after a toggle, an AFK takeover or a reconnect.
    pub fn set_ai_takeover(&mut self, player_id: PlayerId, enabled: bool) {
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return;
        };
        if p.ai_takeover == enabled {
            return;
        }
        p.ai_takeover = enabled;
        if enabled {
            // The AI plays its whole army on one stance; the human's per-class stances would
            // go on overruling it.
            p.class_attack_stances.clear();
        }
        let (x, z) = (p.hq_x, p.hq_z);
        // Milestone 53 (BUG-083): the continuous takeover clock restarts on every toggle.
        if enabled {
            self.m53.ai_takeover_since.insert(player_id, self.tick);
        } else {
            self.m53.ai_takeover_since.remove(&player_id);
        }
        let text = if enabled {
            "AI TAKEOVER ON"
        } else {
            "AI TAKEOVER OFF"
        };
        self.push_ticker(x, z, text, TickerKind::Xp);
    }

    /// Whether the AI commands `player_id`'s army right now.
    pub fn is_ai_takeover(&self, player_id: PlayerId) -> bool {
        self.players
            .get(player_id as usize)
            .is_some_and(|p| p.ai_takeover)
    }

    /// Players whose army the AI commands right now, by id.
    pub fn ai_takeover_players(&self) -> Vec<PlayerId> {
        self.players
            .iter()
            .filter(|p| p.ai_takeover)
            .map(|p| p.id)
            .collect()
    }
}

/// BUG-083: a seat the AI took over picks no commander until the takeover has run longer
/// than this (300 s at 8 Hz). JD's rule; retail has no AI takeover.
pub const AI_TAKEOVER_COMMANDER_DELAY_TICKS: u64 = 300 * SIM_TICK_HZ as u64;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-083: AI takeover commander delay
    // -----------------------------------------------------------------------------------

    /// Whether `player_id`'s commander pick is held back: the AI commands the army and the
    /// takeover has not yet run longer than [`AI_TAKEOVER_COMMANDER_DELAY_TICKS`].
    pub fn m53_commander_pick_locked(&self, player_id: PlayerId) -> bool {
        if !self.is_ai_takeover(player_id) {
            return false;
        }
        self.m53
            .ai_takeover_since
            .get(&player_id)
            .is_some_and(|&since| {
                self.tick.saturating_sub(since) <= AI_TAKEOVER_COMMANDER_DELAY_TICKS
            })
    }

    /// Seconds `player_id`'s army has been under continuous AI takeover (`None` when not).
    pub fn ai_takeover_secs(&self, player_id: PlayerId) -> Option<f32> {
        if !self.is_ai_takeover(player_id) {
            return None;
        }
        let since = self.m53.ai_takeover_since.get(&player_id)?;
        Some(self.tick.saturating_sub(*since) as f32 * SIM_DT)
    }
}
