//! Custom match rules: victory, resources and starting positions.
//!
//! * match rules: the lobby's win conditions (`victorypoint` at 250 / 500 / 1000 tickets,
//!   `annihilation`), its "High Resources" option and fixed or random starting positions;
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use poz2_map::ScenarioMap;
use serde::{Deserialize, Serialize};
use crate::{MatchSetup, PlayerId, SimCommand, SimWorld, TeamId};
use crate::match_play::allied_logistics::{LogisticsEvent, LogisticsEventKind, MAX_TRANSFER_TAX_PCT};
use crate::match_play::tactical_pings::{PING_WINDOW_TICKS, TacticalPingEvent};
use crate::coop_waves::CoopSurvival;

// ---------------------------------------------------------------------------------------
// 1. Match rules
// ---------------------------------------------------------------------------------------

/// The lobby's victory-point targets.
pub const VICTORY_POINT_TARGETS: [u32; 3] = [250, 500, 1000];
/// Standard competitive CoH2 tickets.
pub const DEFAULT_VICTORY_POINTS: u32 = 500;
/// "High Resources": starting resources and all income times this. Manpower / munitions /
/// fuel at the start of a match, standard and high:
///
/// | army | standard | high |
/// | --- | --- | --- |
/// | Soviet | 390 / 0 / 20 | 585 / 0 / 30 |
/// | Wehrmacht | 420 / 0 / 20 | 630 / 0 / 30 |
/// | US Forces | 400 / 0 / 20 | 600 / 0 / 30 |
/// | British | 340 / 0 / 20 | 510 / 0 / 30 |
/// | OKW | 320 / 0 / 10 | 480 / 0 / 15 |
///
/// The multiplier is this engine's own rule, not a number read from the game's files.
/// Replays store the rule, so another multiplier would break the ones recorded with it.
pub const HIGH_RESOURCE_MULT: f32 = 1.5;
/// Default resource-transfer tax (%).
pub const DEFAULT_TRANSFER_TAX_PCT: u8 = 15;

/// How a match is won.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VictoryMode {
    /// Each team starts with this many tickets; holding more victory points drains the
    /// other team's, and a team at 0 loses. Losing every base structure still loses.
    VictoryPoints(u32),
    /// No ticket drain: a team loses when all its base structures (HQ and production
    /// buildings; base bunkers do not count) are destroyed. When both sides lose their last
    /// one in the same tick, the side with the larger army left in the field wins, and team
    /// 0 if those are equal too: a match always ends, and on every peer the same way.
    Annihilation,
}

impl Default for VictoryMode {
    fn default() -> Self {
        Self::VictoryPoints(DEFAULT_VICTORY_POINTS)
    }
}

impl VictoryMode {
    /// Whether victory points drain tickets in this mode.
    pub fn drains_victory_points(self) -> bool {
        matches!(self, Self::VictoryPoints(_))
    }
}

/// Resource rate of a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResourceRate {
    /// 1.0x starting resources and income.
    #[default]
    Standard,
    /// 1.5x starting resources and income ([`HIGH_RESOURCE_MULT`]).
    High,
}

impl ResourceRate {
    pub fn multiplier(self) -> f32 {
        match self {
            Self::Standard => 1.0,
            Self::High => HIGH_RESOURCE_MULT,
        }
    }
}

/// How players are seated on their side's starting positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartingPositions {
    /// Lobby slot order.
    #[default]
    Fixed,
    /// A seed-determined shuffle of each side's starting positions (every peer agrees).
    Random,
}

/// The lobby's match rules. The default is standard competitive CoH2: 500 victory points,
/// standard resources, fixed starts, no resource or unit transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchRules {
    pub victory_mode: VictoryMode,
    pub resource_rate: ResourceRate,
    pub starting_positions: StartingPositions,
    /// "Allied Logistics": teammates may send each other resources.
    pub allow_resource_transfer: bool,
    /// Share of a resource transfer lost on the way (%), `0..=50`.
    pub resource_transfer_tax_pct: u8,
    /// "Allied Logistics": players may offer a squad to a teammate.
    pub allow_unit_transfer: bool,
    /// Milestone 47: "Team Pick" starts. Each player chooses a start on their team's side
    /// of the map (not tied to their lobby seat), unseen by the enemy team; the lobby server
    /// fills [`Self::team_start_assignments`] when the match starts.
    #[serde(default)]
    pub team_start_pick: bool,
    /// Milestone 47: `(player, start index on their team's side)` chosen by each team.
    /// Players with no pick (or a clashing one) take the lowest free start of their side.
    /// Non-empty assignments override [`Self::starting_positions`].
    #[serde(default)]
    pub team_start_assignments: Vec<(PlayerId, usize)>,
    /// Milestone 75 (BUG-414): players may still issue orders while the match is paused
    /// (they run when it resumes). Off by default, as in retail.
    #[serde(default)]
    pub allow_orders_while_paused: bool,
    /// Milestone 77 (BUG-439): "Walk-in Trenches". Off (the default) keeps the retail slit
    /// trench, which a squad enters only by a garrison order. On, an infantry squad that
    /// stops inside a finished, empty slit trench (its own team's, or any unmanned one)
    /// settles into it without an order: its soldiers line the dug recess and it takes
    /// the trench's Heavy cover all round.
    #[serde(default)]
    pub walk_in_trenches: bool,
    /// Whether players may use the helpers that play for them, Auto-Reinforce and
    /// Auto-Repair ([`crate::qol`]). On by default; a host turns it off for a classic or
    /// tournament match, and then no player can use them.
    #[serde(default = "crate::default_true")]
    pub qol_helpers_allowed: bool,
    /// "Sandbox": the offline practice tools of [`crate::sandbox`] (unit spawner, cheats,
    /// matchup inspector). Never on in a networked match ([`Self::for_network`]).
    #[serde(default)]
    pub sandbox_mode: bool,
    /// "Co-op Wave Defense" ([`crate::coop_waves`]): one team holds its bases against
    /// waves of enemies. `None` (the default) is a normal match, and is left out of saved
    /// rules so that they read as they always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coop_survival: Option<CoopSurvival>,
}

impl Default for MatchRules {
    fn default() -> Self {
        Self {
            victory_mode: VictoryMode::default(),
            resource_rate: ResourceRate::Standard,
            starting_positions: StartingPositions::Fixed,
            allow_resource_transfer: false,
            resource_transfer_tax_pct: DEFAULT_TRANSFER_TAX_PCT,
            allow_unit_transfer: false,
            team_start_pick: false,
            team_start_assignments: Vec::new(),
            allow_orders_while_paused: false,
            walk_in_trenches: false,
            qol_helpers_allowed: true,
            sandbox_mode: false,
            coop_survival: None,
        }
    }
}

impl MatchRules {
    /// Standard rules with both "Allied Logistics" flags on.
    pub fn allied_logistics() -> Self {
        Self {
            allow_resource_transfer: true,
            allow_unit_transfer: true,
            ..Self::default()
        }
    }

    /// The rules with out-of-range values brought into range: the tax to `0..=50` and a
    /// zero-ticket target to the default 500.
    pub fn sanitized(&self) -> Self {
        let mut r = self.clone();
        r.resource_transfer_tax_pct = r.resource_transfer_tax_pct.min(MAX_TRANSFER_TAX_PCT);
        if r.victory_mode == VictoryMode::VictoryPoints(0) {
            r.victory_mode = VictoryMode::default();
        }
        r.coop_survival = r.coop_survival.map(CoopSurvival::sanitized);
        r
    }

    /// These rules as a networked match may use them: the sandbox is offline only.
    #[must_use]
    pub fn for_network(&self) -> Self {
        Self { sandbox_mode: false, ..self.sanitized() }
    }

    /// Whether victory points drain tickets: not in Annihilation, and not in a wave defense,
    /// which is decided by the waves alone.
    pub fn drains_victory_points(&self) -> bool {
        self.coop_survival.is_none() && self.victory_mode.drains_victory_points()
    }

    /// Milestone 47: whether starts are picked per player by each team (the
    /// `StartingPositions` lobby option "Team Pick").
    pub fn is_team_pick(&self) -> bool {
        self.team_start_pick || !self.team_start_assignments.is_empty()
    }

    /// What a new lobby starts with (issue #63): the standard rules, with Team Pick starts.
    ///
    /// [`Default`] stays the classic rules: it is what a replay, a save or a payload without
    /// the field means.
    pub fn lobby_default() -> Self {
        Self::default().with_team_pick()
    }

    /// These rules with Team Pick starts on.
    pub fn with_team_pick(mut self) -> Self {
        self.team_start_pick = true;
        self
    }

    /// The share of a transfer that arrives (`1 - tax`).
    pub fn transfer_keep_fraction(&self) -> f32 {
        1.0 - f32::from(self.resource_transfer_tax_pct.min(MAX_TRANSFER_TAX_PCT)) / 100.0
    }
}

/// Milestone 40 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M40State {
    pub(crate) next_transfer_id: u32,
    /// Notifications from this tick's commands, shown after the next step.
    pub(crate) pending_logistics: Vec<LogisticsEvent>,
    /// Pings from this tick's commands, shown after the next step.
    pub(crate) pending_pings: Vec<TacticalPingEvent>,
    /// Ticks of each player's recent pings (the flood cap).
    pub(crate) ping_ticks: BTreeMap<PlayerId, Vec<u64>>,
    /// The AI Coach's notes for the scorecard. Kept with the match so that snapshots and
    /// rejoins carry them; left out of [`SimWorld::m40_hash_words`], as nothing reads them back.
    #[serde(default)]
    pub(crate) coach: crate::match_play::match_analytics::CoachLog,
    /// What the players ask of their AI teammates.
    #[serde(default)]
    pub(crate) team_calls: crate::match_play::team_calls::TeamCallState,
}

impl SimWorld {
    /// Build a skirmish under `rules` (victory mode, resource rate, starting positions and
    /// the "Allied Logistics" flags). [`SimWorld::from_map_with_setup`] is this with
    /// [`MatchRules::default`].
    pub fn from_map_with_rules(
        map: ScenarioMap,
        stats: crate::ArmyStatsDb,
        setup: &MatchSetup,
        rules: &MatchRules,
    ) -> Self {
        Self::from_map_with_setup_and_rules(map, stats, setup, &rules.sanitized())
    }

    /// The match rules (also the pub field [`SimWorld::rules`]).
    pub fn match_rules(&self) -> &MatchRules {
        &self.rules
    }

    /// Seat players on a seed-determined shuffle of each side's starts.
    pub(crate) fn m40_shuffle_starts(starts: &mut [Vec<(f32, f32)>; 2], seed: u64) {
        let mut state = seed ^ 0x4d34_305f_5354_4152; // "M40_STAR"
        let mut next = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        for side in starts.iter_mut() {
            for i in (1..side.len()).rev() {
                let j = (next() % (i as u64 + 1)) as usize;
                side.swap(i, j);
            }
        }
    }

    /// Apply the start-of-match parts of [`SimWorld::rules`]: the ticket target and the
    /// starting resources. Called once by the constructor.
    pub(crate) fn m40_apply_rules_at_start(&mut self) {
        if let VictoryMode::VictoryPoints(target) = self.rules.victory_mode {
            // A tuning pack's `vp_start_override` still wins over the lobby.
            if self.stats.vp_start_override.is_none() {
                let target = target.min(i32::MAX as u32) as i32;
                self.team_vp = [target, target];
            }
        }
        if self.rules.resource_rate != ResourceRate::Standard {
            let mult = self.rules.resource_rate.multiplier();
            for p in &mut self.players {
                p.resources.manpower *= mult;
                p.resources.munitions *= mult;
                p.resources.fuel *= mult;
            }
        }
    }

    /// Income multiplier of the resource rate (exactly 1.0 for standard resources).
    pub(crate) fn m40_income_mult(&self) -> f32 {
        self.rules.resource_rate.multiplier()
    }

    /// Start-of-step: last tick's command notifications and pings become visible.
    pub(crate) fn m40_begin_tick(&mut self) {
        self.last_logistics_events = std::mem::take(&mut self.m40.pending_logistics);
        self.last_tactical_pings = std::mem::take(&mut self.m40.pending_pings);
        let tick = self.tick;
        self.m40.ping_ticks.retain(|_, ticks| {
            ticks.retain(|&t| t + PING_WINDOW_TICKS > tick);
            !ticks.is_empty()
        });
        self.begin_team_calls_tick();
        self.begin_sandbox_tick();
    }

    /// End-of-step: lapse stale unit offers and check annihilation.
    pub(crate) fn step_m40(&mut self) {
        let tick = self.tick;
        let mut lapsed = Vec::new();
        self.pending_unit_transfers.retain(|o| {
            let alive = self
                .squads
                .get(&o.squad_id)
                .is_some_and(|s| s.models > 0 && s.owner == o.from_player);
            if alive && tick < o.expires_tick {
                true
            } else {
                lapsed.push(o.clone());
                false
            }
        });
        for o in lapsed {
            let team = self.player_team(o.from_player);
            self.last_logistics_events.push(LogisticsEvent {
                tick,
                team,
                from_player: o.from_player,
                to_player: o.to_player,
                kind: LogisticsEventKind::UnitOfferExpired {
                    offer_id: o.id,
                    squad_id: o.squad_id,
                },
            });
        }
        if self.rules.victory_mode == VictoryMode::Annihilation
            && self.rules.coop_survival.is_none()
            && self.winner_team.is_none()
        {
            let standing = |team: TeamId| {
                self.buildings.iter().any(|b| {
                    b.team == team && b.hp > 0.0 && b.kind != crate::BuildingKind::BaseBunker
                })
            };
            let (a, b) = (standing(0), standing(1));
            if !a && b {
                self.winner_team = Some(1);
            } else if a && !b {
                self.winner_team = Some(0);
            } else if !a && !b {
                let army = |team: TeamId| -> f32 {
                    let alive = self.squads.values().filter(|s| s.team == team && s.models > 0);
                    alive.map(|s| s.cost_mp + 2.5 * s.cost_fuel).sum()
                };
                self.winner_team = Some(TeamId::from(army(1) > army(0)));
            }
        }
        self.step_surrender_votes();
        self.step_coop_waves();
    }

    /// Apply one Milestone 40 command; false when `cmd` is not one.
    pub(crate) fn m40_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) -> bool {
        match *cmd {
            SimCommand::TransferResources {
                to_player,
                mp,
                mun,
                fuel,
            } => {
                self.transfer_resources(player_id, to_player, mp, mun, fuel);
            }
            SimCommand::OfferUnitTransfer {
                squad_id,
                to_player,
            } => {
                self.offer_unit_transfer(player_id, squad_id, to_player);
            }
            SimCommand::RespondUnitTransfer { offer_id, accept } => {
                self.respond_unit_transfer(player_id, offer_id, accept);
            }
            SimCommand::TacticalPing { kind, x, z } => {
                self.place_tactical_ping(player_id, kind, x, z);
            }
            SimCommand::SetAiStance { player, stance } => {
                self.set_ai_stance(player_id, player, stance);
            }
            SimCommand::VoteSurrender { agree } => {
                self.vote_surrender(player_id, agree);
            }
            _ => return false,
        }
        true
    }

    /// Lockstep state of Milestone 40 (rules, offers, ping throttles) for `state_hash`.
    pub(crate) fn m40_hash_words(&self) -> Vec<u64> {
        let r = &self.rules;
        let mut out = vec![
            match r.victory_mode {
                VictoryMode::VictoryPoints(t) => u64::from(t),
                VictoryMode::Annihilation => u64::MAX,
            },
            r.resource_rate as u64
                | (r.starting_positions as u64) << 4
                | u64::from(r.allow_resource_transfer) << 8
                | u64::from(r.allow_unit_transfer) << 9
                | u64::from(r.resource_transfer_tax_pct) << 16,
            u64::from(self.m40.next_transfer_id),
        ];
        // Milestone 47: only Team Pick matches add words, so other hashes are unchanged.
        if r.is_team_pick() {
            out.push(u64::from(r.team_start_pick) | (r.team_start_assignments.len() as u64) << 1);
            for &(p, k) in &r.team_start_assignments {
                out.push(u64::from(p) | (k as u64) << 32);
            }
        }
        for o in &self.pending_unit_transfers {
            out.push(u64::from(o.id) | u64::from(o.squad_id) << 32);
            out.push(
                u64::from(o.from_player) | u64::from(o.to_player) << 8 | u64::from(o.popcap) << 16,
            );
            out.push(o.expires_tick);
        }
        for (p, ticks) in &self.m40.ping_ticks {
            out.push(u64::from(*p) << 56 | ticks.len() as u64);
            out.extend(ticks.iter().copied());
        }
        out.extend(self.surrender_hash_words());
        // Both are empty in every other match, whose hashes are unchanged.
        out.extend(self.sandbox_hash_words());
        out.extend(self.coop_hash_words());
        out.extend(self.team_call_hash_words());
        out
    }
}
