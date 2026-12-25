//! Resource and unit transfers between teammates.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{OrderKind, PlayerId, SimWorld, SquadId, TeamId};

/// Highest resource-transfer tax a lobby may set (%).
pub const MAX_TRANSFER_TAX_PCT: u8 = 50;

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

impl SimWorld {
    pub(crate) fn player_team(&self, player: PlayerId) -> TeamId {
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
}
