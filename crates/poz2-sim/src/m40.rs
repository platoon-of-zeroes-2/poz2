//! Milestone 40 lane B: custom match rules, the optional "Allied Logistics" gamemode
//! flags (resource transfer with a tax, unit transfer a teammate accepts or declines),
//! typed tactical pings, fast deterministic world snapshots (reconnect, desync recovery,
//! resume from a replay) and retail `map_entry_point` arrival sites.
//!
//! Retail sources (patch 4.0.24336.0):
//!
//! * match rules: the lobby's win conditions (`victorypoint` at 250 / 500 / 1000 tickets,
//!   `annihilation`), its "High Resources" option and fixed or random starting positions;
//! * arrival sites: `map_entry_point` entities in `MPScenarios.sga` `.sgb` files. Measured
//!   on the four test maps (see `m40_sim_tests`): Minsk Pocket and Red Ball Express put
//!   theirs on the playable border (0.0 to 2.0 m inside it); City 17 puts all eleven 23 to
//!   35 m inside the border, 17 to 30 m closer to each HQ than the nearest border point;
//!   Langres's eastern pair stands 40 m inside, 32 m closer to that HQ. Retail spawns
//!   `spawn_at_map_entry_point` call-ins on these markers, so the sim uses the nearest
//!   marker of the player's side whenever it is closer to the HQ than the border.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{MatchSetup, OrderKind, PlayerId, SimCommand, SimWorld, SquadId, TeamId, dist_sq};
use poz2_map::ScenarioMap;

// ---------------------------------------------------------------------------------------
// 1. Match rules
// ---------------------------------------------------------------------------------------

/// The lobby's victory-point targets.
pub const VICTORY_POINT_TARGETS: [u32; 3] = [250, 500, 1000];
/// Standard competitive CoH2 tickets.
pub const DEFAULT_VICTORY_POINTS: u32 = 500;
/// "High Resources": starting resources and all income times this.
pub const HIGH_RESOURCE_MULT: f32 = 1.5;
/// Default resource-transfer tax (%).
pub const DEFAULT_TRANSFER_TAX_PCT: u8 = 15;
/// Highest resource-transfer tax a lobby may set (%).
pub const MAX_TRANSFER_TAX_PCT: u8 = 50;

/// How a match is won.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VictoryMode {
    /// Each team starts with this many tickets; holding more victory points drains the
    /// other team's, and a team at 0 loses. Losing every base structure still loses.
    VictoryPoints(u32),
    /// No ticket drain: a team loses when all its base structures (HQ and production
    /// buildings; base bunkers do not count) are destroyed.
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
        r
    }

    /// Milestone 47: whether starts are picked per player by each team (the
    /// `StartingPositions` lobby option "Team Pick").
    pub fn is_team_pick(&self) -> bool {
        self.team_start_pick || !self.team_start_assignments.is_empty()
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

// ---------------------------------------------------------------------------------------
// 2. Allied Logistics
// ---------------------------------------------------------------------------------------

/// A unit-transfer offer lapses after this many ticks (30 s).
pub const UNIT_TRANSFER_OFFER_TICKS: u64 = 240;

/// A squad offered to a teammate, waiting for [`SimCommand::RespondUnitTransfer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingUnitTransfer {
    pub id: u32,
    pub squad_id: SquadId,
    pub from_player: PlayerId,
    pub to_player: PlayerId,
    /// Population the squad takes from the receiver's cap.
    pub popcap: u32,
    /// The tick the offer lapses on.
    pub expires_tick: u64,
}

/// What happened in a logistics notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LogisticsEventKind {
    /// Resources left the sender (`sent`, as manpower, munitions, fuel) and `received`
    /// arrived after the `tax_pct` tax.
    ResourcesTransferred {
        sent: [f32; 3],
        received: [f32; 3],
        tax_pct: u8,
    },
    UnitOffered {
        offer_id: u32,
        squad_id: SquadId,
        popcap: u32,
    },
    UnitTransferred {
        offer_id: u32,
        squad_id: SquadId,
        popcap: u32,
    },
    UnitDeclined {
        offer_id: u32,
        squad_id: SquadId,
    },
    /// The offer lapsed (time out, or the squad died or left the sender).
    UnitOfferExpired {
        offer_id: u32,
        squad_id: SquadId,
    },
    /// The receiver accepted but lacked population; the offer stays open.
    UnitRefusedPopcap {
        offer_id: u32,
        squad_id: SquadId,
        popcap: u32,
    },
}

/// A team-scoped logistics notification ([`SimWorld::last_logistics_events`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogisticsEvent {
    pub tick: u64,
    pub team: TeamId,
    pub from_player: PlayerId,
    pub to_player: PlayerId,
    pub kind: LogisticsEventKind,
}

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

/// Milestone 40 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M40State {
    next_transfer_id: u32,
    /// Notifications from this tick's commands, shown after the next step.
    pending_logistics: Vec<LogisticsEvent>,
    /// Pings from this tick's commands, shown after the next step.
    pending_pings: Vec<TacticalPingEvent>,
    /// Ticks of each player's recent pings (the flood cap).
    ping_ticks: BTreeMap<PlayerId, Vec<u64>>,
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
        if self.rules.victory_mode == VictoryMode::Annihilation && self.winner_team.is_none() {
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
            }
        }
        self.step_surrender_votes();
    }

    fn player_team(&self, player: PlayerId) -> TeamId {
        self.players
            .get(player as usize)
            .map(|p| p.team)
            .unwrap_or(0)
    }

    fn teammates(&self, a: PlayerId, b: PlayerId) -> bool {
        a != b
            && match (self.players.get(a as usize), self.players.get(b as usize)) {
                (Some(pa), Some(pb)) => pa.team == pb.team,
                _ => false,
            }
    }

    /// [`SimCommand::TransferResources`]: send `(mp, mun, fuel)` to a teammate, who
    /// receives them less [`MatchRules::resource_transfer_tax_pct`]. Returns whether it went.
    pub fn transfer_resources(
        &mut self,
        from: PlayerId,
        to: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
    ) -> bool {
        if !self.rules.allow_resource_transfer || !self.teammates(from, to) {
            return false;
        }
        let amounts = [mp, mun, fuel];
        if amounts.iter().any(|a| !a.is_finite() || *a < 0.0) || amounts.iter().all(|a| *a == 0.0) {
            return false;
        }
        let r = &self.players[from as usize].resources;
        if r.manpower < mp || r.munitions < mun || r.fuel < fuel {
            self.note_resource_denied(from, mp, mun, fuel, 0);
            return false;
        }
        let keep = self.rules.transfer_keep_fraction();
        let received = amounts.map(|a| a * keep);
        let sender = &mut self.players[from as usize].resources;
        sender.manpower -= mp;
        sender.munitions -= mun;
        sender.fuel -= fuel;
        let receiver = &mut self.players[to as usize].resources;
        receiver.manpower += received[0];
        receiver.munitions += received[1];
        receiver.fuel += received[2];
        let team = self.player_team(from);
        self.m40.pending_logistics.push(LogisticsEvent {
            tick: self.tick,
            team,
            from_player: from,
            to_player: to,
            kind: LogisticsEventKind::ResourcesTransferred {
                sent: amounts,
                received,
                tax_pct: self
                    .rules
                    .resource_transfer_tax_pct
                    .min(MAX_TRANSFER_TAX_PCT),
            },
        });
        true
    }

    /// [`SimCommand::OfferUnitTransfer`]: offer a live squad to a teammate. Returns the
    /// offer id.
    pub fn offer_unit_transfer(
        &mut self,
        from: PlayerId,
        squad_id: SquadId,
        to: PlayerId,
    ) -> Option<u32> {
        if !self.rules.allow_unit_transfer || !self.teammates(from, to) {
            return None;
        }
        if self
            .pending_unit_transfers
            .iter()
            .any(|o| o.squad_id == squad_id)
        {
            return None;
        }
        let sq = self.squads.get(&squad_id)?;
        let offerable = sq.owner == from
            && sq.models > 0
            && !sq.abandoned_vehicle
            && sq.boarded_in.is_none()
            && sq.transport_occupant.is_none()
            && !self.m21.walk_ons.contains_key(&squad_id);
        if !offerable {
            return None;
        }
        let popcap = sq.popcap;
        self.m40.next_transfer_id += 1;
        let id = self.m40.next_transfer_id;
        self.pending_unit_transfers.push(PendingUnitTransfer {
            id,
            squad_id,
            from_player: from,
            to_player: to,
            popcap,
            expires_tick: self.tick + UNIT_TRANSFER_OFFER_TICKS,
        });
        let team = self.player_team(from);
        self.m40.pending_logistics.push(LogisticsEvent {
            tick: self.tick,
            team,
            from_player: from,
            to_player: to,
            kind: LogisticsEventKind::UnitOffered {
                offer_id: id,
                squad_id,
                popcap,
            },
        });
        Some(id)
    }

    /// [`SimCommand::RespondUnitTransfer`]: the receiver accepts or declines an offer.
    /// Returns whether the squad changed hands.
    pub fn respond_unit_transfer(
        &mut self,
        responder: PlayerId,
        offer_id: u32,
        accept: bool,
    ) -> bool {
        let Some(idx) = self
            .pending_unit_transfers
            .iter()
            .position(|o| o.id == offer_id && o.to_player == responder)
        else {
            return false;
        };
        let offer = self.pending_unit_transfers[idx].clone();
        let team = self.player_team(offer.from_player);
        let tick = self.tick;
        let event = |kind| LogisticsEvent {
            tick,
            team,
            from_player: offer.from_player,
            to_player: offer.to_player,
            kind,
        };
        if !accept {
            self.pending_unit_transfers.remove(idx);
            let e = event(LogisticsEventKind::UnitDeclined {
                offer_id,
                squad_id: offer.squad_id,
            });
            self.m40.pending_logistics.push(e);
            return false;
        }
        let Some(pop) = self
            .squads
            .get(&offer.squad_id)
            .filter(|s| s.models > 0 && s.owner == offer.from_player)
            .map(|s| s.popcap)
        else {
            // The squad died or left the sender: step_m40 reports the lapse.
            return false;
        };
        let receiver = &self.players[responder as usize];
        if receiver.popcap_used + pop > receiver.popcap_max {
            // Voiced as `ResourceDenied { kind: Popcap }` on the next tick.
            self.note_resource_denied(responder, 0.0, 0.0, 0.0, pop);
            let e = event(LogisticsEventKind::UnitRefusedPopcap {
                offer_id,
                squad_id: offer.squad_id,
                popcap: pop,
            });
            self.m40.pending_logistics.push(e);
            return false;
        }
        self.pending_unit_transfers.remove(idx);
        let from = &mut self.players[offer.from_player as usize];
        from.popcap_used = from.popcap_used.saturating_sub(pop);
        self.players[responder as usize].popcap_used += pop;
        let sid = offer.squad_id;
        self.pending_garrison.remove(&sid);
        self.m23_cancel_for_order(sid);
        if let Some(sq) = self.squads.get_mut(&sid) {
            sq.owner = responder;
            // The sender's orders do not follow the squad.
            sq.order_queue.clear();
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.capturing_point = None;
            sq.order = OrderKind::None;
            sq.focus_target = None;
            sq.focus_building = None;
            sq.pending_barrage = None;
            sq.active_barrage = None;
            sq.pending_creep_end = None;
            sq.pending_throw = None;
        }
        let e = event(LogisticsEventKind::UnitTransferred {
            offer_id,
            squad_id: sid,
            popcap: pop,
        });
        self.m40.pending_logistics.push(e);
        true
    }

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
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        let team = self.player_team(player);
        self.m40.pending_pings.push(TacticalPingEvent {
            tick,
            player,
            team,
            kind,
            x: x.clamp(-hw, hw),
            z: z.clamp(-hh, hh),
        });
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

    /// This tick's logistics notifications `team` sees.
    pub fn logistics_events_for_team(
        &self,
        team: TeamId,
    ) -> impl Iterator<Item = &LogisticsEvent> + '_ {
        self.last_logistics_events
            .iter()
            .filter(move |e| e.team == team)
    }

    /// Open unit-transfer offers waiting for `player`'s answer.
    pub fn unit_transfer_offers_for(
        &self,
        player: PlayerId,
    ) -> impl Iterator<Item = &PendingUnitTransfer> + '_ {
        self.pending_unit_transfers
            .iter()
            .filter(move |o| o.to_player == player)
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
        out
    }
}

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

// ---------------------------------------------------------------------------------------
// 4. World snapshots
// ---------------------------------------------------------------------------------------

/// First bytes of every world snapshot.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"OC2SNAP\0";
/// Snapshot layout version; bumped when the codec (not the world) changes.
pub const SNAPSHOT_VERSION: u32 = 1;

impl SimWorld {
    /// The whole deterministic simulation state as bytes: tick, RNG, players, squads,
    /// buildings, points, defenses, charges, rules, transfer offers, AI takeover, map
    /// buildings, craters, the navigation grid with its obstacles, the scenario and the stats
    /// tables. [`SimWorld::from_snapshot_bytes`] restores a world whose `state_hash` and every
    /// later step match this one's. The same world always gives the same bytes.
    pub fn snapshot_bytes(&self) -> Result<Vec<u8>, String> {
        let mut enc = codec::Encoder::with_capacity(1 << 20);
        enc.out.extend_from_slice(SNAPSHOT_MAGIC);
        enc.out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
        // Room for the payload checksum, filled in below.
        enc.out.extend_from_slice(&[0u8; 8]);
        self.serialize(&mut enc)
            .map_err(|e| format!("snapshot: {e}"))?;
        let sum = crate::fnv1a(&enc.out[20..]);
        enc.out[12..20].copy_from_slice(&sum.to_le_bytes());
        Ok(enc.out)
    }

    /// Per top-level field of the world: its name, encoded size and FNV-1a digest. Two
    /// peers that disagree on `state_hash` compare these to name the state that diverged
    /// (desync recovery), and the sizes show what a snapshot spends its bytes on.
    pub fn snapshot_field_digests(&self) -> Result<Vec<(&'static str, usize, u64)>, String> {
        codec::struct_field_digests(self).map_err(|e| format!("snapshot: {e}"))
    }

    /// Rebuild a world from [`SimWorld::snapshot_bytes`].
    pub fn from_snapshot_bytes(bytes: &[u8]) -> Result<SimWorld, String> {
        if bytes.len() < 20 || &bytes[..8] != SNAPSHOT_MAGIC {
            return Err("not an POZ2 world snapshot".into());
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap_or_default());
        if version != SNAPSHOT_VERSION {
            return Err(format!(
                "snapshot version {version}, expected {SNAPSHOT_VERSION}"
            ));
        }
        let sum = u64::from_le_bytes(bytes[12..20].try_into().unwrap_or_default());
        if sum != crate::fnv1a(&bytes[20..]) {
            return Err("snapshot checksum mismatch".into());
        }
        let mut dec = codec::Decoder::new(&bytes[20..]);
        let world = SimWorld::deserialize(&mut dec).map_err(|e| format!("snapshot: {e}"))?;
        if !dec.is_empty() {
            return Err("snapshot has trailing bytes".into());
        }
        Ok(world)
    }

    /// Replay `commands` (`(tick, player, command)`, applied at `tick` before that tick's
    /// step, as the client records them) on a fresh world up to `target_tick` and hand the
    /// world back live: every command stamped before `target_tick` is in, the ones stamped
    /// `target_tick` or later are not. Milestone 41's "Resume Live From Replay" scrubs here.
    pub fn resume_from_replay_at_tick(
        map: ScenarioMap,
        stats: crate::ArmyStatsDb,
        setup: &MatchSetup,
        commands: &[(u64, PlayerId, SimCommand)],
        target_tick: u64,
    ) -> Result<SimWorld, String> {
        Self::resume_from_replay_with_rules(
            map,
            stats,
            setup,
            &MatchRules::default(),
            commands,
            target_tick,
        )
    }

    /// [`SimWorld::resume_from_replay_at_tick`] for a match played under `rules`.
    pub fn resume_from_replay_with_rules(
        map: ScenarioMap,
        stats: crate::ArmyStatsDb,
        setup: &MatchSetup,
        rules: &MatchRules,
        commands: &[(u64, PlayerId, SimCommand)],
        target_tick: u64,
    ) -> Result<SimWorld, String> {
        if commands.windows(2).any(|w| w[1].0 < w[0].0) {
            return Err("replay commands are not in tick order".into());
        }
        if let Some(bad) = commands
            .iter()
            .find(|c| usize::from(c.1) >= setup.players.len())
        {
            return Err(format!(
                "replay command for player {} of {}",
                bad.1,
                setup.players.len()
            ));
        }
        let mut world = Self::from_map_with_rules(map, stats, setup, rules);
        let mut next = 0usize;
        while world.tick < target_tick {
            if world.winner_team.is_some() && !world.continue_after_victory {
                return Err(format!(
                    "the match ended at tick {}, before tick {target_tick}",
                    world.tick
                ));
            }
            while let Some(&(tick, pid, _)) = commands.get(next).filter(|c| c.0 <= world.tick) {
                // One `apply_commands` call per (tick, player) run, as recorded.
                let start = next;
                while commands
                    .get(next)
                    .is_some_and(|c| c.0 == tick && c.1 == pid)
                {
                    next += 1;
                }
                let batch: Vec<SimCommand> =
                    commands[start..next].iter().map(|c| c.2.clone()).collect();
                world.apply_commands(pid, &batch);
            }
            world.step();
        }
        Ok(world)
    }
}

/// A compact, deterministic binary serde format for world snapshots. Integers are LEB128
/// varints (zigzag for signed), floats their exact bits, structs a count of `(field-name
/// hash, value)` pairs (so `skip_serializing_if` and `#[serde(default)]` fields work), maps
/// sorted by encoded key (so `HashMap`s encode the same on every peer).
///
/// A struct is a four-byte field count, then per field the four-byte FNV-1a hash of its
/// name and the value.
pub mod codec {
    use serde::de::{self, DeserializeSeed, IntoDeserializer, MapAccess, SeqAccess, Visitor};
    use serde::ser::{self, Serialize};
    use std::fmt;

    #[derive(Debug)]
    pub struct Error(pub String);

    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    impl ser::Error for Error {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Self(msg.to_string())
        }
    }

    impl de::Error for Error {
        fn custom<T: fmt::Display>(msg: T) -> Self {
            Self(msg.to_string())
        }
    }

    type Result<T> = std::result::Result<T, Error>;

    /// FNV-1a of a struct field name, the key a field is written under.
    pub fn field_hash(name: &str) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        for b in name.bytes() {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }

    pub struct Encoder {
        pub out: Vec<u8>,
    }

    impl Encoder {
        pub fn with_capacity(n: usize) -> Self {
            Self {
                out: Vec::with_capacity(n),
            }
        }

        fn varint(&mut self, mut v: u64) {
            while v >= 0x80 {
                self.out.push((v as u8) | 0x80);
                v >>= 7;
            }
            self.out.push(v as u8);
        }

        fn varint128(&mut self, mut v: u128) {
            while v >= 0x80 {
                self.out.push((v as u8) | 0x80);
                v >>= 7;
            }
            self.out.push(v as u8);
        }

        fn zigzag(&mut self, v: i64) {
            self.varint(((v << 1) ^ (v >> 63)) as u64);
        }

        fn encode<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
            let mut e = Encoder::with_capacity(16);
            value.serialize(&mut e)?;
            Ok(e.out)
        }
    }

    /// A sequence, map or struct being written.
    pub struct Compound<'a> {
        enc: &'a mut Encoder,
        mode: Mode,
    }

    enum Mode {
        /// Elements go straight to the output (known-length sequences, tuples).
        Direct,
        /// An unknown-length sequence: body and element count, written at the end.
        Buffered(Vec<u8>, u64),
        /// A struct: a fixed four-byte field count at `count_at`, patched at the end.
        Struct { count_at: usize, n: u32 },
        /// A map: entries sorted by encoded key at the end.
        Map {
            entries: Vec<(Vec<u8>, Vec<u8>)>,
            key: Option<Vec<u8>>,
        },
    }

    impl<'a> Compound<'a> {
        fn new(enc: &'a mut Encoder, mode: Mode) -> Self {
            Self { enc, mode }
        }

        fn begin_struct(enc: &'a mut Encoder) -> Self {
            let count_at = enc.out.len();
            enc.out.extend_from_slice(&[0u8; 4]);
            Self {
                enc,
                mode: Mode::Struct { count_at, n: 0 },
            }
        }

        fn element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            match &mut self.mode {
                Mode::Buffered(body, n) => {
                    let mut e = Encoder {
                        out: std::mem::take(body),
                    };
                    value.serialize(&mut e)?;
                    *body = e.out;
                    *n += 1;
                    Ok(())
                }
                _ => value.serialize(&mut *self.enc),
            }
        }

        fn field<T: Serialize + ?Sized>(&mut self, name: &'static str, value: &T) -> Result<()> {
            let Mode::Struct { n, .. } = &mut self.mode else {
                return Err(Error("struct field outside a struct".into()));
            };
            *n += 1;
            self.enc
                .out
                .extend_from_slice(&field_hash(name).to_le_bytes());
            value.serialize(&mut *self.enc)
        }

        fn finish(self) -> Result<()> {
            match self.mode {
                Mode::Direct => {}
                Mode::Buffered(body, n) => {
                    self.enc.varint(n);
                    self.enc.out.extend_from_slice(&body);
                }
                Mode::Struct { count_at, n } => {
                    self.enc.out[count_at..count_at + 4].copy_from_slice(&n.to_le_bytes());
                }
                Mode::Map { mut entries, .. } => {
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                    if entries.windows(2).any(|w| w[0].0 == w[1].0) {
                        return Err(Error("map has two equal keys".into()));
                    }
                    self.enc.varint(entries.len() as u64);
                    for (k, v) in entries {
                        self.enc.out.extend_from_slice(&k);
                        self.enc.out.extend_from_slice(&v);
                    }
                }
            }
            Ok(())
        }
    }

    impl<'a> ser::Serializer for &'a mut Encoder {
        type Ok = ();
        type Error = Error;
        type SerializeSeq = Compound<'a>;
        type SerializeTuple = Compound<'a>;
        type SerializeTupleStruct = Compound<'a>;
        type SerializeTupleVariant = Compound<'a>;
        type SerializeMap = Compound<'a>;
        type SerializeStruct = Compound<'a>;
        type SerializeStructVariant = Compound<'a>;

        fn serialize_bool(self, v: bool) -> Result<()> {
            self.out.push(u8::from(v));
            Ok(())
        }
        fn serialize_i8(self, v: i8) -> Result<()> {
            self.out.push(v as u8);
            Ok(())
        }
        fn serialize_i16(self, v: i16) -> Result<()> {
            self.zigzag(i64::from(v));
            Ok(())
        }
        fn serialize_i32(self, v: i32) -> Result<()> {
            self.zigzag(i64::from(v));
            Ok(())
        }
        fn serialize_i64(self, v: i64) -> Result<()> {
            self.zigzag(v);
            Ok(())
        }
        fn serialize_i128(self, v: i128) -> Result<()> {
            self.varint128(((v << 1) ^ (v >> 127)) as u128);
            Ok(())
        }
        fn serialize_u8(self, v: u8) -> Result<()> {
            self.out.push(v);
            Ok(())
        }
        fn serialize_u16(self, v: u16) -> Result<()> {
            self.varint(u64::from(v));
            Ok(())
        }
        fn serialize_u32(self, v: u32) -> Result<()> {
            self.varint(u64::from(v));
            Ok(())
        }
        fn serialize_u64(self, v: u64) -> Result<()> {
            self.varint(v);
            Ok(())
        }
        fn serialize_u128(self, v: u128) -> Result<()> {
            self.varint128(v);
            Ok(())
        }
        fn serialize_f32(self, v: f32) -> Result<()> {
            self.out.extend_from_slice(&v.to_bits().to_le_bytes());
            Ok(())
        }
        fn serialize_f64(self, v: f64) -> Result<()> {
            self.out.extend_from_slice(&v.to_bits().to_le_bytes());
            Ok(())
        }
        fn serialize_char(self, v: char) -> Result<()> {
            self.varint(u64::from(u32::from(v)));
            Ok(())
        }
        fn serialize_str(self, v: &str) -> Result<()> {
            self.varint(v.len() as u64);
            self.out.extend_from_slice(v.as_bytes());
            Ok(())
        }
        fn serialize_bytes(self, v: &[u8]) -> Result<()> {
            self.varint(v.len() as u64);
            self.out.extend_from_slice(v);
            Ok(())
        }
        fn serialize_none(self) -> Result<()> {
            self.out.push(0);
            Ok(())
        }
        fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
            self.out.push(1);
            value.serialize(self)
        }
        fn serialize_unit(self) -> Result<()> {
            Ok(())
        }
        fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
            Ok(())
        }
        fn serialize_unit_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
        ) -> Result<()> {
            self.varint(u64::from(index));
            Ok(())
        }
        fn serialize_newtype_struct<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            value: &T,
        ) -> Result<()> {
            value.serialize(self)
        }
        fn serialize_newtype_variant<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            value: &T,
        ) -> Result<()> {
            self.varint(u64::from(index));
            value.serialize(self)
        }
        fn serialize_seq(self, len: Option<usize>) -> Result<Compound<'a>> {
            match len {
                Some(n) => {
                    self.varint(n as u64);
                    Ok(Compound::new(self, Mode::Direct))
                }
                None => Ok(Compound::new(self, Mode::Buffered(Vec::new(), 0))),
            }
        }
        fn serialize_tuple(self, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_tuple_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Compound<'a>> {
            self.varint(u64::from(index));
            Ok(Compound::new(self, Mode::Direct))
        }
        fn serialize_map(self, _len: Option<usize>) -> Result<Compound<'a>> {
            Ok(Compound::new(
                self,
                Mode::Map {
                    entries: Vec::new(),
                    key: None,
                },
            ))
        }
        fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Compound<'a>> {
            Ok(Compound::begin_struct(self))
        }
        fn serialize_struct_variant(
            self,
            _name: &'static str,
            index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Compound<'a>> {
            self.varint(u64::from(index));
            Ok(Compound::begin_struct(self))
        }
        fn is_human_readable(&self) -> bool {
            false
        }
    }

    impl ser::SerializeSeq for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTuple for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTupleStruct for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeTupleVariant for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            self.element(value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeMap for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
            let Mode::Map { key: slot, .. } = &mut self.mode else {
                return Err(Error("map key outside a map".into()));
            };
            *slot = Some(Encoder::encode(key)?);
            Ok(())
        }
        fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
            let Mode::Map { entries, key } = &mut self.mode else {
                return Err(Error("map value outside a map".into()));
            };
            let key = key
                .take()
                .ok_or_else(|| Error("map value without a key".into()))?;
            entries.push((key, Encoder::encode(value)?));
            Ok(())
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeStruct for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            self.field(key, value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    impl ser::SerializeStructVariant for Compound<'_> {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            self.field(key, value)
        }
        fn end(self) -> Result<()> {
            self.finish()
        }
    }

    pub struct Decoder<'de> {
        input: &'de [u8],
    }

    impl<'de> Decoder<'de> {
        pub fn new(input: &'de [u8]) -> Self {
            Self { input }
        }

        pub fn is_empty(&self) -> bool {
            self.input.is_empty()
        }

        fn take(&mut self, n: usize) -> Result<&'de [u8]> {
            if self.input.len() < n {
                return Err(Error("snapshot ends early".into()));
            }
            let (head, tail) = self.input.split_at(n);
            self.input = tail;
            Ok(head)
        }

        fn byte(&mut self) -> Result<u8> {
            Ok(self.take(1)?[0])
        }

        fn varint(&mut self) -> Result<u64> {
            let mut v: u64 = 0;
            for shift in (0..64).step_by(7) {
                let b = self.byte()?;
                v |= u64::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err(Error("varint too long".into()))
        }

        fn varint128(&mut self) -> Result<u128> {
            let mut v: u128 = 0;
            for shift in (0..128).step_by(7) {
                let b = self.byte()?;
                v |= u128::from(b & 0x7f) << shift;
                if b & 0x80 == 0 {
                    return Ok(v);
                }
            }
            Err(Error("varint too long".into()))
        }

        fn zigzag(&mut self) -> Result<i64> {
            let v = self.varint()?;
            Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
        }

        fn len(&mut self) -> Result<usize> {
            let n = self.varint()?;
            usize::try_from(n)
                .ok()
                .filter(|&n| n <= self.input.len().saturating_mul(8).max(64))
                .ok_or_else(|| Error(format!("implausible length {n}")))
        }

        fn field_count(&mut self) -> Result<usize> {
            let b = self.take(4)?;
            Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        }

        fn int<T: TryFrom<u64>>(&mut self) -> Result<T> {
            let v = self.varint()?;
            T::try_from(v).map_err(|_| Error(format!("integer {v} out of range")))
        }

        fn sint<T: TryFrom<i64>>(&mut self) -> Result<T> {
            let v = self.zigzag()?;
            T::try_from(v).map_err(|_| Error(format!("integer {v} out of range")))
        }

        fn str(&mut self) -> Result<&'de str> {
            let n = self.len()?;
            std::str::from_utf8(self.take(n)?).map_err(|e| Error(e.to_string()))
        }
    }

    struct Seq<'a, 'de> {
        de: &'a mut Decoder<'de>,
        left: usize,
    }

    impl<'de> SeqAccess<'de> for Seq<'_, 'de> {
        type Error = Error;
        fn next_element_seed<T: DeserializeSeed<'de>>(
            &mut self,
            seed: T,
        ) -> Result<Option<T::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            seed.deserialize(&mut *self.de).map(Some)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    struct Map<'a, 'de> {
        de: &'a mut Decoder<'de>,
        left: usize,
    }

    impl<'de> MapAccess<'de> for Map<'_, 'de> {
        type Error = Error;
        fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            seed.deserialize(&mut *self.de).map(Some)
        }
        fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    /// A struct's `(field-name hash, value)` pairs, handed to the derived visitor as a map
    /// keyed by field name.
    struct Fields<'a, 'de> {
        de: &'a mut Decoder<'de>,
        fields: &'static [&'static str],
        left: usize,
        /// Where the next field is looked for first: fields arrive in declaration order
        /// unless one was skipped, so this finds each in one hash.
        cursor: usize,
    }

    impl<'de> MapAccess<'de> for Fields<'_, 'de> {
        type Error = Error;
        fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>> {
            if self.left == 0 {
                return Ok(None);
            }
            self.left -= 1;
            let raw = self.de.take(4)?;
            let hash = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let n = self.fields.len();
            let Some(i) = (0..n)
                .map(|k| (self.cursor + k) % n)
                .find(|&i| field_hash(self.fields[i]) == hash)
            else {
                return Err(Error(format!(
                    "unknown struct field #{hash:08x} (fields {:?})",
                    self.fields
                )));
            };
            self.cursor = i + 1;
            let name = self.fields[i];
            seed.deserialize(de::value::StrDeserializer::<Error>::new(name))
                .map(Some)
        }
        fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn size_hint(&self) -> Option<usize> {
            Some(self.left)
        }
    }

    struct Enum<'a, 'de> {
        de: &'a mut Decoder<'de>,
    }

    impl<'de, 'a> de::EnumAccess<'de> for Enum<'a, 'de> {
        type Error = Error;
        type Variant = Self;
        fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self)> {
            let index: u32 = self.de.int()?;
            let v = seed.deserialize(index.into_deserializer())?;
            Ok((v, self))
        }
    }

    impl<'de> de::VariantAccess<'de> for Enum<'_, 'de> {
        type Error = Error;
        fn unit_variant(self) -> Result<()> {
            Ok(())
        }
        fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
            seed.deserialize(&mut *self.de)
        }
        fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self.de,
                left: len,
            })
        }
        fn struct_variant<V: Visitor<'de>>(
            self,
            fields: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            let left = self.de.field_count()?;
            visitor.visit_map(Fields {
                de: self.de,
                fields,
                left,
                cursor: 0,
            })
        }
    }

    impl<'de> de::Deserializer<'de> for &mut Decoder<'de> {
        type Error = Error;

        fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value> {
            Err(Error(
                "snapshots are not self-describing (deserialize_any)".into(),
            ))
        }
        fn deserialize_ignored_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value> {
            Err(Error("snapshots cannot skip unknown values".into()))
        }
        fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.byte()? {
                0 => visitor.visit_bool(false),
                1 => visitor.visit_bool(true),
                b => Err(Error(format!("bad bool {b}"))),
            }
        }
        fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i8(self.byte()? as i8)
        }
        fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i16(self.sint()?)
        }
        fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i32(self.sint()?)
        }
        fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_i64(self.zigzag()?)
        }
        fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let v = self.varint128()?;
            visitor.visit_i128(((v >> 1) as i128) ^ -((v & 1) as i128))
        }
        fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u8(self.byte()?)
        }
        fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u16(self.int()?)
        }
        fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u32(self.int()?)
        }
        fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u64(self.varint()?)
        }
        fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u128(self.varint128()?)
        }
        fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let b = self.take(4)?;
            visitor.visit_f32(f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
        }
        fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let b = self.take(8)?;
            let mut a = [0u8; 8];
            a.copy_from_slice(b);
            visitor.visit_f64(f64::from_bits(u64::from_le_bytes(a)))
        }
        fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let v: u32 = self.int()?;
            visitor.visit_char(char::from_u32(v).ok_or_else(|| Error(format!("bad char {v}")))?)
        }
        fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_borrowed_str(self.str()?)
        }
        fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_borrowed_str(self.str()?)
        }
        fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let n = self.len()?;
            visitor.visit_borrowed_bytes(self.take(n)?)
        }
        fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            self.deserialize_bytes(visitor)
        }
        fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            match self.byte()? {
                0 => visitor.visit_none(),
                1 => visitor.visit_some(self),
                b => Err(Error(format!("bad option tag {b}"))),
            }
        }
        fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_unit()
        }
        fn deserialize_unit_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_unit()
        }
        fn deserialize_newtype_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_newtype_struct(self)
        }
        fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let left = self.len()?;
            visitor.visit_seq(Seq { de: self, left })
        }
        fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self,
                left: len,
            })
        }
        fn deserialize_tuple_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            len: usize,
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_seq(Seq {
                de: self,
                left: len,
            })
        }
        fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            let left = self.len()?;
            visitor.visit_map(Map { de: self, left })
        }
        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _name: &'static str,
            fields: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            let left = self.field_count()?;
            visitor.visit_map(Fields {
                de: self,
                fields,
                left,
                cursor: 0,
            })
        }
        fn deserialize_enum<V: Visitor<'de>>(
            self,
            _name: &'static str,
            _variants: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value> {
            visitor.visit_enum(Enum { de: self })
        }
        fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
            visitor.visit_u32(self.int()?)
        }
        fn is_human_readable(&self) -> bool {
            false
        }
    }

    /// Name, encoded size and FNV-1a digest of each field of a struct value.
    pub fn struct_field_digests<T: Serialize + ?Sized>(
        value: &T,
    ) -> Result<Vec<(&'static str, usize, u64)>> {
        let mut splitter = FieldSplitter { fields: Vec::new() };
        value.serialize(&mut splitter)?;
        Ok(splitter.fields)
    }

    struct FieldSplitter {
        fields: Vec<(&'static str, usize, u64)>,
    }

    fn not_a_struct<T>() -> Result<T> {
        Err(Error("field digests need a struct".into()))
    }

    impl ser::SerializeStruct for &mut FieldSplitter {
        type Ok = ();
        type Error = Error;
        fn serialize_field<T: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &T,
        ) -> Result<()> {
            let bytes = Encoder::encode(value)?;
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in &bytes {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            self.fields.push((key, bytes.len(), h));
            Ok(())
        }
        fn end(self) -> Result<()> {
            Ok(())
        }
    }

    impl<'a> ser::Serializer for &'a mut FieldSplitter {
        type Ok = ();
        type Error = Error;
        type SerializeSeq = ser::Impossible<(), Error>;
        type SerializeTuple = ser::Impossible<(), Error>;
        type SerializeTupleStruct = ser::Impossible<(), Error>;
        type SerializeTupleVariant = ser::Impossible<(), Error>;
        type SerializeMap = ser::Impossible<(), Error>;
        type SerializeStruct = &'a mut FieldSplitter;
        type SerializeStructVariant = ser::Impossible<(), Error>;

        fn serialize_struct(
            self,
            _name: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeStruct> {
            Ok(self)
        }
        fn serialize_bool(self, _v: bool) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i8(self, _v: i8) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i16(self, _v: i16) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i32(self, _v: i32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_i64(self, _v: i64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u8(self, _v: u8) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u16(self, _v: u16) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u32(self, _v: u32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_u64(self, _v: u64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_f32(self, _v: f32) -> Result<()> {
            not_a_struct()
        }
        fn serialize_f64(self, _v: f64) -> Result<()> {
            not_a_struct()
        }
        fn serialize_char(self, _v: char) -> Result<()> {
            not_a_struct()
        }
        fn serialize_str(self, _v: &str) -> Result<()> {
            not_a_struct()
        }
        fn serialize_bytes(self, _v: &[u8]) -> Result<()> {
            not_a_struct()
        }
        fn serialize_none(self) -> Result<()> {
            not_a_struct()
        }
        fn serialize_some<T: Serialize + ?Sized>(self, _value: &T) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit(self) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit_struct(self, _name: &'static str) -> Result<()> {
            not_a_struct()
        }
        fn serialize_unit_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
        ) -> Result<()> {
            not_a_struct()
        }
        fn serialize_newtype_struct<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            value: &T,
        ) -> Result<()> {
            value.serialize(self)
        }
        fn serialize_newtype_variant<T: Serialize + ?Sized>(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _value: &T,
        ) -> Result<()> {
            not_a_struct()
        }
        fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq> {
            not_a_struct()
        }
        fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple> {
            not_a_struct()
        }
        fn serialize_tuple_struct(
            self,
            _name: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeTupleStruct> {
            not_a_struct()
        }
        fn serialize_tuple_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeTupleVariant> {
            not_a_struct()
        }
        fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap> {
            not_a_struct()
        }
        fn serialize_struct_variant(
            self,
            _name: &'static str,
            _index: u32,
            _variant: &'static str,
            _len: usize,
        ) -> Result<Self::SerializeStructVariant> {
            not_a_struct()
        }
    }

    /// Encode any serde value with the snapshot codec.
    pub fn to_bytes<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>> {
        Encoder::encode(value)
    }

    /// Decode a value written by [`to_bytes`].
    pub fn from_bytes<'de, T: serde::Deserialize<'de>>(bytes: &'de [u8]) -> Result<T> {
        let mut d = Decoder::new(bytes);
        let v = T::deserialize(&mut d)?;
        if !d.is_empty() {
            return Err(Error("trailing bytes".into()));
        }
        Ok(v)
    }
}

// ---------------------------------------------------------------------------------------
// 5. Retail map_entry_point arrival sites
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// The scenario's authored `map_entry_point`s on `team`'s side: markers whose nearest
    /// starting position belongs to that team.
    pub fn team_map_entry_points(&self, team: TeamId) -> Vec<poz2_map::AuthoredEntryPoint> {
        let starts = self.map.starting_positions();
        let groups = self.map.team_starting_positions();
        let Some(group) = groups.get(team as usize) else {
            return Vec::new();
        };
        self.map
            .authored_entry_points()
            .into_iter()
            .filter(|e| {
                starts.get(e.nearest_start_idx).is_some_and(|&(sx, sz)| {
                    group
                        .iter()
                        .any(|&(gx, gz)| (gx - sx).abs() < 0.5 && (gz - sz).abs() < 0.5)
                })
            })
            .collect()
    }

    /// The nearest authored `map_entry_point` of `player_id`'s side that is on the playable
    /// map, clear, and connected to the HQ by ground, with its distance to the HQ.
    pub(crate) fn nearest_authored_entry_point(
        &self,
        player_id: PlayerId,
    ) -> Option<((f32, f32), f32)> {
        let p = self.players.get(player_id as usize)?;
        let markers = self.team_map_entry_points(p.team);
        if markers.is_empty() {
            return None;
        }
        let (hx, hz) = (p.hq_x, p.hq_z);
        let reach = self.arrival_reach(player_id);
        let discs = self.vehicle_footprints();
        markers
            .into_iter()
            .filter(|e| e.passable && e.edge_dist >= 0.0)
            .filter(|e| {
                reach.iter().all(|r| r.contains(e.x, e.z))
                    && !self.nav.is_blocked_world(e.x, e.z)
                    && !self.point_on_rubble(e.x, e.z)
                    && !discs.iter().any(|&(dx, dz, r)| {
                        let rr = r + crate::movement_rules::OFFMAP_ENTRY_CLEARANCE_M;
                        dist_sq(e.x, e.z, dx, dz) < rr * rr
                    })
            })
            .map(|e| ((e.x, e.z), dist_sq(e.x, e.z, hx, hz).sqrt()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Whether `(x, z)` is an authored `map_entry_point` (within 0.5 m).
    pub(crate) fn is_authored_entry_point(&self, x: f32, z: f32) -> bool {
        self.map.placed_entities.iter().any(|e| {
            e.ebp_name
                .eq_ignore_ascii_case(poz2_map::MAP_ENTRY_POINT_MARKER)
                && dist_sq(e.pos[0], e.pos[2], x, z) < 0.25
        })
    }
}

// ---------------------------------------------------------------------------------------
// Serde helpers for shared tables
// ---------------------------------------------------------------------------------------

/// Serde for `Arc<T>` fields without serde's `rc` feature: the value is written in place
/// and read back into a fresh `Arc`.
pub(crate) mod serde_arc {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<T: Serialize, S: Serializer>(value: &Arc<T>, s: S) -> Result<S::Ok, S::Error> {
        T::serialize(value, s)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Arc<T>, D::Error> {
        T::deserialize(d).map(Arc::new)
    }
}

/// Serde for `Option<Arc<T>>` fields.
pub(crate) mod serde_arc_opt {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<T: Serialize, S: Serializer>(
        value: &Option<Arc<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        value.as_deref().serialize(s)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Arc<T>>, D::Error> {
        Option::<T>::deserialize(d).map(|v| v.map(Arc::new))
    }
}

/// `&'static str` fields (retail blueprint stems) read back from a snapshot go through a
/// process-wide intern table, so each distinct stem is leaked at most once.
pub(crate) mod serde_static_str {
    use std::collections::BTreeSet;
    use std::sync::{Mutex, OnceLock};

    pub(crate) fn intern(text: &str) -> &'static str {
        static TABLE: OnceLock<Mutex<BTreeSet<&'static str>>> = OnceLock::new();
        let table = TABLE.get_or_init(|| Mutex::new(BTreeSet::new()));
        let mut table = table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(&known) = table.get(text) {
            return known;
        }
        let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
        table.insert(leaked);
        leaked
    }
}
