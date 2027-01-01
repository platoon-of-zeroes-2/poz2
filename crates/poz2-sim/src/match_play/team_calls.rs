//! What a player asks of the AI teammates (#151): the Attack, Defend and Capture pings, and how
//! each AI teammate carries itself.
//!
//! Both reach the sim as commands ([`SimCommand::TacticalPing`], [`SimCommand::SetAiStance`]),
//! so every peer and every replay has them. The sim only keeps them and tells the AI of them in
//! its observation ([`TeamOrders`]); what the AI does about it is in
//! [`crate::ai::ai_team_calls`], and leaves the sim as ordinary orders.
//!
//! No retail field: `tuning/tuning.rgd` `ui/event_cues/*/ping_type` and its neighbours say how a
//! ping looks and sounds, and nothing says what an AI makes of one (searched `ping`, `beacon`,
//! `ai_teammate`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::tactical_pings::TacticalPingKind;
use crate::{PlayerId, SIM_TICK_HZ, SimWorld, Squad, SquadRole, TeamId, dist_sq};

/// How long the AI teammates act on a call (75 s).
pub const TEAM_CALL_TICKS: u64 = 75 * SIM_TICK_HZ as u64;
/// One player's calls are answered in chat no more often than this (12 s). The AI acts on all.
pub const CALL_ANSWER_GAP_TICKS: u64 = 12 * SIM_TICK_HZ as u64;

/// How an AI teammate carries itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AiStance {
    /// As it would on its own.
    #[default]
    Balanced,
    /// Takes worse odds, pushes sooner and sits on fewer quiet points.
    Aggressive,
    /// Breaks off sooner, pushes only when well ahead and guards what is held.
    Defensive,
    /// Goes where the players' own squads are.
    SupportPlayer,
}

impl AiStance {
    pub const ALL: [Self; 4] = [Self::Balanced, Self::Aggressive, Self::Defensive, Self::SupportPlayer];

    pub fn label(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Aggressive => "Aggressive",
            Self::Defensive => "Defensive",
            Self::SupportPlayer => "Support Player",
        }
    }

    /// The next one round.
    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

/// A call of a player to the team's AIs: the newest one each player made.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TeamCall {
    pub tick: u64,
    pub player: PlayerId,
    pub kind: TacticalPingKind,
    pub x: f32,
    pub z: f32,
}

/// An AI teammate takes up a call ([`SimWorld::call_answers`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CallAnswer {
    pub tick: u64,
    /// The AI's player.
    pub player: PlayerId,
    pub team: TeamId,
    /// Who called.
    pub caller: PlayerId,
    pub kind: TacticalPingKind,
}

/// The part of a [`crate::PlayerObservation`] about the team's wishes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamOrders {
    /// Live calls of the teammates who are people, by player.
    #[serde(default)]
    pub calls: Vec<TeamCall>,
    /// How this player's army is asked to carry itself while the AI holds it.
    #[serde(default)]
    pub stance: AiStance,
    /// The teammates who are people and play their army themselves.
    #[serde(default)]
    pub people: Vec<PlayerId>,
}

/// What the match keeps of it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamCallState {
    calls: BTreeMap<PlayerId, TeamCall>,
    /// Tick of the last chat answer each caller got.
    answered: BTreeMap<PlayerId, u64>,
    /// Stances other than [`AiStance::Balanced`], by the AI's player.
    stances: BTreeMap<PlayerId, AiStance>,
    /// Answers to this tick's commands, shown after the next step ...
    pending: Vec<CallAnswer>,
    /// ... and those shown now.
    shown: Vec<CallAnswer>,
}

/// Whether a ping of this kind asks the AI teammates for something.
pub fn is_team_call(kind: TacticalPingKind) -> bool {
    matches!(kind, TacticalPingKind::Attack | TacticalPingKind::Defend | TacticalPingKind::Capture)
}

/// Whether a squad of `role` is sent when a teammate calls for `kind`.
pub fn answers_call(kind: TacticalPingKind, role: SquadRole) -> bool {
    use SquadRole as R;
    match kind {
        TacticalPingKind::Attack => matches!(
            role,
            R::LineInfantry | R::EliteInfantry | R::LightTank | R::TankDestroyer | R::AssaultGun
        ),
        TacticalPingKind::Defend => {
            matches!(role, R::LineInfantry | R::EliteInfantry | R::MachineGun | R::AtGun)
        }
        TacticalPingKind::Capture => matches!(role, R::LineInfantry | R::EliteInfantry | R::Pioneer),
        _ => false,
    }
}

impl SimWorld {
    /// Whether the AI plays `player`'s army now: a computer's seat, or a person's the AI took over.
    pub fn is_ai_played(&self, player: PlayerId) -> bool {
        self.computer_players.contains(&player) || self.is_ai_takeover(player)
    }

    /// [`SimCommand::SetAiStance`](crate::SimCommand::SetAiStance): `by` asks the army of `player`,
    /// of the same team, to carry itself so while the AI plays it. Returns whether it was taken.
    pub fn set_ai_stance(&mut self, by: PlayerId, player: PlayerId, stance: AiStance) -> bool {
        let seats = self.players.len();
        if usize::from(by) >= seats
            || usize::from(player) >= seats
            || self.player_team(by) != self.player_team(player)
            || self.computer_players.contains(&by)
        {
            return false;
        }
        if stance == AiStance::Balanced {
            self.m40.team_calls.stances.remove(&player);
        } else {
            self.m40.team_calls.stances.insert(player, stance);
        }
        true
    }

    /// How the AI carries `player`'s army.
    pub fn ai_stance(&self, player: PlayerId) -> AiStance {
        self.m40.team_calls.stances.get(&player).copied().unwrap_or_default()
    }

    /// The answers of the AI teammates of `team` shown this tick.
    pub fn call_answers(&self, team: TeamId) -> impl Iterator<Item = &CallAnswer> + '_ {
        self.m40.team_calls.shown.iter().filter(move |a| a.team == team)
    }

    /// A placed ping, when it is a person's call to the AI teammates. A newer call of the same
    /// player takes the place of the older one.
    pub(super) fn note_team_call(&mut self, player: PlayerId, kind: TacticalPingKind, x: f32, z: f32) {
        if !is_team_call(kind) || self.computer_players.contains(&player) {
            return;
        }
        let tick = self.tick;
        let call = TeamCall { tick, player, kind, x, z };
        let team = self.player_team(player);
        let speaker = self.who_answers(&call, team);
        let state = &mut self.m40.team_calls;
        state.calls.insert(player, call);
        let Some(speaker) = speaker else {
            return;
        };
        if state.answered.get(&player).is_some_and(|t| t + CALL_ANSWER_GAP_TICKS > tick) {
            return;
        }
        state.answered.insert(player, tick);
        state.pending.push(CallAnswer { tick, player: speaker, team, caller: player, kind });
    }

    /// The AI teammate that speaks for all who take the call up: the one with a squad for it
    /// nearest to the place. `None` when no AI has one, or there is no point left to take.
    fn who_answers(&self, call: &TeamCall, team: TeamId) -> Option<PlayerId> {
        if call.kind == TacticalPingKind::Capture
            && !self.points.iter().any(|p| !crate::point_fully_held_by(p, team))
        {
            return None;
        }
        let to = |s: &Squad| dist_sq(s.x, s.z, call.x, call.z);
        self.squads
            .values()
            .filter(|s| s.team == team && s.owner != call.player && s.models > 0 && !s.retreating)
            .filter(|s| answers_call(call.kind, s.role) && self.is_ai_played(s.owner))
            .min_by(|a, b| to(a).total_cmp(&to(b)).then(a.id.cmp(&b.id)))
            .map(|s| s.owner)
    }

    /// Start of a step: the answers to the last commands are shown, and old calls lapse.
    pub(super) fn begin_team_calls_tick(&mut self) {
        let tick = self.tick;
        let state = &mut self.m40.team_calls;
        state.shown = std::mem::take(&mut state.pending);
        state.calls.retain(|_, c| c.tick + TEAM_CALL_TICKS > tick);
        state.answered.retain(|_, t| *t + CALL_ANSWER_GAP_TICKS > tick);
    }

    pub(crate) fn team_orders(&self, player: PlayerId) -> TeamOrders {
        let team = self.player_team(player);
        let mate = |p: PlayerId| p != player && self.player_team(p) == team;
        TeamOrders {
            calls: (self.m40.team_calls.calls.values())
                .filter(|c| mate(c.player) && c.tick + TEAM_CALL_TICKS > self.tick)
                .copied()
                .collect(),
            stance: self.ai_stance(player),
            people: (self.players.iter().map(|p| p.id))
                .filter(|p| mate(*p) && !self.is_ai_played(*p))
                .collect(),
        }
    }

    /// For `state_hash`. Nothing in a match without calls and stances, whose hash stays as it was.
    pub(super) fn team_call_hash_words(&self) -> Vec<u64> {
        let state = &self.m40.team_calls;
        let mut out = Vec::new();
        for c in state.calls.values() {
            out.push(0x4341_4c4c << 32 | u64::from(c.player) << 8 | c.kind as u64);
            out.extend([c.tick, u64::from(c.x.to_bits()) << 32 | u64::from(c.z.to_bits())]);
        }
        for (p, t) in &state.answered {
            out.extend([0x414e_5357 << 32 | u64::from(*p), *t]);
        }
        for (p, s) in &state.stances {
            out.push(0x5354_4e43 << 32 | u64::from(*p) << 8 | *s as u64);
        }
        out
    }
}
