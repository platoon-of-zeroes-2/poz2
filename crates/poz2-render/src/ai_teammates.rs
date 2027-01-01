//! #151: what a player asks of the AI teammates, on this side of the sim.
//!
//! The lobby and the Team Status panel pick how each of them carries itself ([`AiStance`]); the
//! Attack, Defend and Capture pings call them ([`poz2_sim::match_play::team_calls`]), and the one
//! that speaks for them says so in team chat.

use std::collections::BTreeMap;

use bevy::prelude::*;
use poz2_sim::{AiStance, CallAnswer, PlayerId, SIM_TICK_HZ, SimCommand, SimWorld, TacticalPingKind};

use crate::SimResource;
use crate::chat_ping::ChatState;

/// A stance the sim has not taken up is asked for again after this.
const RESEND_TICKS: u64 = 4 * SIM_TICK_HZ as u64;
/// What the lobby picked is asked for in this much of a match; a server that drops the order is
/// not asked for ever.
const ASK_UNTIL_TICK: u64 = 60 * SIM_TICK_HZ as u64;

/// What a stance means, short enough for the foot of the Team Status panel.
pub(crate) fn stance_hint(stance: AiStance) -> &'static str {
    match stance {
        AiStance::Balanced => "Balanced: plays as it would on its own.",
        AiStance::Aggressive => "Aggressive: pushes sooner, takes more risks.",
        AiStance::Defensive => "Defensive: holds ground, pulls back sooner.",
        AiStance::SupportPlayer => "Support Player: goes where your squads are.",
    }
}

/// The words on a stance button.
pub(crate) fn stance_label(stance: AiStance) -> String {
    format!("Stance: {}", stance.label())
}

/// The stances the lobby picked, by sim player, until the match has them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PickedStances {
    left: BTreeMap<PlayerId, AiStance>,
    asked: Option<u64>,
}

impl PickedStances {
    pub fn new(picked: BTreeMap<PlayerId, AiStance>) -> Self {
        let left = picked.into_iter().filter(|(_, stance)| *stance != AiStance::Balanced).collect();
        Self { left, asked: None }
    }

    /// A pick made in the match counts for more than the lobby's.
    pub fn forget(&mut self, player: PlayerId) {
        self.left.remove(&player);
    }

    /// The orders to give now.
    fn orders(&mut self, world: &SimWorld) -> Vec<SimCommand> {
        self.left.retain(|player, stance| world.ai_stance(*player) != *stance);
        if world.tick > ASK_UNTIL_TICK {
            self.left.clear();
        }
        if self.left.is_empty() || self.asked.is_some_and(|at| (at..at + RESEND_TICKS).contains(&world.tick)) {
            return Vec::new();
        }
        self.asked = Some(world.tick);
        self.left.iter().map(|(&player, &stance)| SimCommand::SetAiStance { player, stance }).collect()
    }
}

/// Ask for the stances the lobby picked.
pub(crate) fn send_picked_stances(lobby: Option<ResMut<crate::lobby::LobbyState>>, mut sim: ResMut<SimResource>) {
    let Some(mut lobby) = lobby else { return };
    if lobby.open || lobby.picked_stances.left.is_empty() || crate::replay_playback_active() {
        return;
    }
    let orders = lobby.picked_stances.orders(&sim.world);
    sim.issue_local_commands(&orders);
}

/// What the AI says when it takes up a call.
fn answer_text(answer: &CallAnswer) -> Option<&'static str> {
    Some(match answer.kind {
        TacticalPingKind::Attack => "Attacking your mark.",
        TacticalPingKind::Defend => "Moving to hold your mark.",
        TacticalPingKind::Capture => "Taking the point at your mark.",
        _ => return None,
    })
}

/// Put the answers of this tick in team chat, once each.
pub(crate) fn show_call_answers(
    chat: &mut ChatState,
    last_shown: &mut Option<u64>,
    world: &SimWorld,
    local: PlayerId,
    name_of: impl Fn(PlayerId) -> String,
) {
    // A new match or a rewind starts over.
    if last_shown.is_some_and(|t| world.tick < t) {
        *last_shown = None;
    }
    let Some(team) = world.players.get(usize::from(local)).map(|p| p.team) else { return };
    let since = *last_shown;
    for answer in world.call_answers(team).filter(|a| since.is_none_or(|t| a.tick > t)) {
        *last_shown = Some(answer.tick);
        if let Some(text) = answer_text(answer) {
            chat.push_incoming(name_of(answer.player), text.to_string(), true);
        }
    }
}

#[cfg(test)]
#[path = "ai_teammates_tests.rs"]
mod tests;
