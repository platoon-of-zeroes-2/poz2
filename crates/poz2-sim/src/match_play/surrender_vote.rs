//! Team surrender votes.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{PlayerId, SimWorld, TeamId};

// ---------------------------------------------------------------------------------------
// 3b. Team surrender votes (Milestone 41b)
// ---------------------------------------------------------------------------------------

/// A team surrender vote lasts this many ticks (20 s).
pub const SURRENDER_VOTE_TICKS: u64 = 160;
/// After a failed vote the team waits this many ticks (60 s) before it may call another.
pub const SURRENDER_COOLDOWN_TICKS: u64 = 480;

/// Yes votes a team of `voters` active humans needs to surrender: a strict majority,
/// `voters / 2 + 1`. One voter (a 1v1, or the last human of a team) surrenders alone;
/// two need both (2/2), three need 2/3 and four need 3/4.
pub fn surrender_votes_needed(voters: usize) -> usize {
    voters / 2 + 1
}

/// An open surrender vote of one team ([`SimWorld::active_surrender_votes`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurrenderVoteState {
    pub team: TeamId,
    pub initiator: PlayerId,
    pub votes_yes: Vec<PlayerId>,
    pub votes_no: Vec<PlayerId>,
    /// Yes votes that end the match ([`surrender_votes_needed`] of the voters when the
    /// vote opened).
    pub needed: usize,
    /// How many teammates could vote when the vote opened.
    pub voters: usize,
    /// The vote fails on this tick if it has not passed.
    pub expires_tick: u64,
}

impl SurrenderVoteState {
    /// Seconds of voting left at `tick` (rounded up).
    pub fn secs_left(&self, tick: u64) -> u64 {
        self.expires_tick
            .saturating_sub(tick)
            .div_ceil(u64::from(crate::SIM_TICK_HZ.max(1)))
    }

    /// Whether `player` has voted.
    pub fn has_voted(&self, player: PlayerId) -> bool {
        self.votes_yes.contains(&player) || self.votes_no.contains(&player)
    }
}

impl SimWorld {
    /// Mark the AI-run seats (lobby CPU slots). They never vote on a surrender; every other
    /// seat counts as a human voter while its `ai_takeover` is off. Part of the lockstep
    /// state, so every peer must mark the same seats.
    pub fn set_computer_players(&mut self, players: impl IntoIterator<Item = PlayerId>) {
        self.computer_players = players.into_iter().collect();
    }

    /// Players of `team` who may vote on a surrender: humans (not
    /// [`SimWorld::computer_players`]) whose army is not under AI takeover.
    pub fn surrender_voters(&self, team: TeamId) -> Vec<PlayerId> {
        self.players
            .iter()
            .filter(|p| p.team == team && !p.ai_takeover && !self.computer_players.contains(&p.id))
            .map(|p| p.id)
            .collect()
    }

    /// The open surrender vote of `team`, if any.
    pub fn surrender_vote_for_team(&self, team: TeamId) -> Option<&SurrenderVoteState> {
        self.active_surrender_votes.iter().find(|v| v.team == team)
    }

    /// Ticks until `team` may call another surrender vote (0 = now).
    pub fn surrender_cooldown_ticks(&self, team: TeamId) -> u64 {
        self.surrender_cooldown_until
            .get(team as usize)
            .map_or(0, |&until| until.saturating_sub(self.tick))
    }

    /// [`SimCommand::VoteSurrender`]: `agree` opens a vote (or votes yes on the open one);
    /// `!agree` votes no. A vote passes once [`surrender_votes_needed`] teammates agreed
    /// (the match ends, the other team wins) and fails once that can no longer happen or
    /// after [`SURRENDER_VOTE_TICKS`]; a failed vote locks the team out for
    /// [`SURRENDER_COOLDOWN_TICKS`].
    pub fn vote_surrender(&mut self, player_id: PlayerId, agree: bool) {
        if self.winner_team.is_some() {
            return;
        }
        let Some(team) = self.players.get(player_id as usize).map(|p| p.team) else {
            return;
        };
        if self.computer_players.contains(&player_id) {
            return;
        }
        let idx = match self
            .active_surrender_votes
            .iter()
            .position(|v| v.team == team)
        {
            Some(idx) => idx,
            None => {
                if !agree || self.surrender_cooldown_ticks(team) > 0 {
                    return;
                }
                let mut voters = self.surrender_voters(team);
                if !voters.contains(&player_id) {
                    // A player whose army the AI is holding still speaks for themself.
                    voters.push(player_id);
                }
                let voters = voters.len();
                self.active_surrender_votes.push(SurrenderVoteState {
                    team,
                    initiator: player_id,
                    votes_yes: Vec::new(),
                    votes_no: Vec::new(),
                    needed: surrender_votes_needed(voters),
                    voters,
                    expires_tick: self.tick + SURRENDER_VOTE_TICKS,
                });
                self.active_surrender_votes.len() - 1
            }
        };
        let vote = &mut self.active_surrender_votes[idx];
        vote.votes_yes.retain(|&p| p != player_id);
        vote.votes_no.retain(|&p| p != player_id);
        if agree {
            vote.votes_yes.push(player_id);
        } else {
            vote.votes_no.push(player_id);
        }
        self.settle_surrender_vote(idx);
    }

    /// Pass or fail vote `idx` when its tally decides it.
    fn settle_surrender_vote(&mut self, idx: usize) {
        let vote = &self.active_surrender_votes[idx];
        let team = vote.team;
        if vote.votes_yes.len() >= vote.needed {
            self.active_surrender_votes.remove(idx);
            if self.winner_team.is_none() {
                self.winner_team = Some(1 - team.min(1));
            }
            self.active_surrender_votes.clear();
        } else if vote.votes_no.len() > vote.voters.saturating_sub(vote.needed) {
            self.fail_surrender_vote(idx);
        }
    }

    fn fail_surrender_vote(&mut self, idx: usize) {
        let vote = self.active_surrender_votes.remove(idx);
        if let Some(until) = self.surrender_cooldown_until.get_mut(vote.team as usize) {
            *until = self.tick + SURRENDER_COOLDOWN_TICKS;
        }
    }

    /// End of step: votes past their time fail.
    pub(crate) fn step_surrender_votes(&mut self) {
        while let Some(idx) = self
            .active_surrender_votes
            .iter()
            .position(|v| self.tick >= v.expires_tick)
        {
            self.fail_surrender_vote(idx);
        }
    }

    /// Lockstep state of the surrender votes for `state_hash`.
    pub(crate) fn surrender_hash_words(&self) -> Vec<u64> {
        let mut out = vec![
            self.surrender_cooldown_until[0],
            self.surrender_cooldown_until[1],
            self.computer_players
                .iter()
                .fold(0u64, |acc, &p| acc | 1u64 << (p % 64)),
        ];
        for v in &self.active_surrender_votes {
            out.push(
                u64::from(v.team)
                    | u64::from(v.initiator) << 8
                    | (v.needed as u64) << 16
                    | (v.voters as u64) << 32,
            );
            out.push(v.expires_tick);
            out.push(
                v.votes_yes
                    .iter()
                    .fold(0u64, |acc, &p| acc | 1u64 << (p % 64)),
            );
            out.push(
                v.votes_no
                    .iter()
                    .fold(0u64, |acc, &p| acc | 1u64 << (p % 64)),
            );
        }
        out
    }
}
