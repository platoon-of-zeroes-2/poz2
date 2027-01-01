//! The Conscript tripwire flare.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{
    dist_sq, DamageSource, PlayerId, ReconReveal, SIM_DT, SimWorld, SquadId, TeamId, TickerKind,
};
use crate::protocol::SquadRole;
use crate::squads::soviet_army_rules::is_conscript_squad;

/// `fieldcraft_trip_flare_mp`: 15 munitions, 30 s recharge, 4 m range, veterancy 1.
pub const TRIPWIRE_FLARE_COST_MUN: f32 = 15.0;
pub const TRIPWIRE_FLARE_RECHARGE_SECS: f32 = 30.0;
pub const TRIPWIRE_FLARE_PLANT_RANGE_M: f32 = 4.0;
/// An enemy squad this close trips the wire (m).
pub const TRIPWIRE_FLARE_TRIGGER_M: f32 = 2.5;
/// `fieldcraft_mine_mp`: 80 damage within 2 m, one soldier at most.
pub const TRIPWIRE_FLARE_DAMAGE: f32 = 80.0;
pub const TRIPWIRE_FLARE_DAMAGE_RADIUS_M: f32 = 2.0;
/// The flare lights this much ground for the planter's team (m, s). Retail
/// `flare_fire_mp` burns 5 s plus a 3 s action; the radius is this build's estimate.
pub const TRIPWIRE_FLARE_REVEAL_RADIUS_M: f32 = 30.0;
pub const TRIPWIRE_FLARE_REVEAL_SECS: f32 = 8.0;

/// A tripwire flare a Conscript squad planted ([`SimWorld::tripwire_flares`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TripwireFlare {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    /// Seconds the flare still burns once tripped; `None` while the wire is set.
    pub burning_secs: Option<f32>,
    /// Seconds until the wire just set can be tripped (`flare_mine_mp`
    /// `mine_ext/initial_delay_seconds`).
    #[serde(default)]
    pub arming_secs: f32,
}

impl SimWorld {
    pub(crate) fn order_tripwire_flare(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(sq) = self.squads.get(&squad_id) else {
            return;
        };
        if sq.owner != player_id
            || !is_conscript_squad(sq)
            || sq.vet_level < 1
            || sq.models == 0
            || sq.retreating
            || self
                .m21
                .flare_recharge
                .get(&squad_id)
                .copied()
                .unwrap_or(0.0)
                > 0.0
            || self.players[player_id as usize].resources.munitions < TRIPWIRE_FLARE_COST_MUN
        {
            return;
        }
        let (sx, sz) = (sq.x, sq.z);
        if dist_sq(sx, sz, x, z) <= TRIPWIRE_FLARE_PLANT_RANGE_M.powi(2) {
            self.plant_tripwire_flare(player_id, squad_id, x, z);
            return;
        }
        // Walk up to the spot first; the flare goes down on arrival.
        let agent = sq.nav_agent();
        let path = self.nav.find_path_for(sx, sz, x, z, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
            sq.target_pos = sq.waypoints.first().copied();
            sq.capturing_point = None;
        }
        self.m21.pending_flares.insert(squad_id, (x, z));
    }

    fn plant_tripwire_flare(&mut self, player_id: PlayerId, squad_id: SquadId, x: f32, z: f32) {
        let Some(team) = self.players.get(player_id as usize).map(|p| p.team) else {
            return;
        };
        if self.players[player_id as usize].resources.munitions < TRIPWIRE_FLARE_COST_MUN {
            return;
        }
        self.players[player_id as usize].resources.munitions -= TRIPWIRE_FLARE_COST_MUN;
        self.m21
            .flare_recharge
            .insert(squad_id, TRIPWIRE_FLARE_RECHARGE_SECS);
        self.m21_place_trip_flare(player_id, team, x, z);
    }

    /// Set a tripwire flare at `(x, z)`; the price is paid.
    pub(crate) fn m21_place_trip_flare(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        x: f32,
        z: f32,
    ) {
        self.m21.next_flare_id += 1;
        let arming_secs = self.stats.retail_mines.get("flare_mine_mp").map_or(0.0, |m| m.arm_secs);
        self.tripwire_flares.push(TripwireFlare {
            id: self.m21.next_flare_id,
            owner: player_id,
            team,
            x,
            z,
            burning_secs: None,
            arming_secs,
        });
        self.push_ticker(x, z, "TRIPWIRE FLARE SET", TickerKind::Xp);
    }

    pub(crate) fn step_pending_flares(&mut self) {
        let pending: Vec<(SquadId, (f32, f32))> = self
            .m21
            .pending_flares
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        for (sid, (x, z)) in pending {
            let Some(sq) = self.squads.get(&sid) else {
                self.m21.pending_flares.remove(&sid);
                continue;
            };
            if sq.models == 0 || sq.retreating {
                self.m21.pending_flares.remove(&sid);
                continue;
            }
            let owner = sq.owner;
            if dist_sq(sq.x, sq.z, x, z) <= TRIPWIRE_FLARE_PLANT_RANGE_M.powi(2) {
                self.m21.pending_flares.remove(&sid);
                if let Some(sq) = self.squads.get_mut(&sid) {
                    sq.waypoints.clear();
                    sq.target_pos = None;
                }
                self.plant_tripwire_flare(owner, sid, x, z);
            } else if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                // Stopped short (blocked or re-ordered): no flare.
                self.m21.pending_flares.remove(&sid);
            }
        }
    }

    pub(crate) fn step_tripwire_flares(&mut self) {
        let mut tripped: Vec<(usize, SquadId)> = Vec::new();
        for (i, f) in self.tripwire_flares.iter_mut().enumerate() {
            if let Some(left) = f.burning_secs.as_mut() {
                *left -= SIM_DT;
                continue;
            }
            f.arming_secs -= SIM_DT;
            if f.arming_secs > 0.0 {
                continue;
            }
            let victim = self
                .squads
                .values()
                .filter(|s| {
                    s.team != f.team
                        && s.models > 0
                        && s.boarded_in.is_none()
                        && s.garrisoned_in.is_none()
                        && !s.role.is_vehicle()
                })
                .find(|s| dist_sq(s.x, s.z, f.x, f.z) <= TRIPWIRE_FLARE_TRIGGER_M.powi(2))
                .map(|s| s.id);
            if let Some(v) = victim {
                f.burning_secs = Some(TRIPWIRE_FLARE_REVEAL_SECS);
                tripped.push((i, v));
            }
        }
        let mut dead = Vec::new();
        for (i, victim) in tripped {
            let f = self.tripwire_flares[i].clone();
            self.recon_reveals.push(ReconReveal {
                team: f.team,
                x: f.x,
                z: f.z,
                radius: TRIPWIRE_FLARE_REVEAL_RADIUS_M,
                remaining_secs: TRIPWIRE_FLARE_REVEAL_SECS,
            });
            let in_blast = self.squads.get(&victim).is_some_and(|s| {
                dist_sq(s.x, s.z, f.x, f.z) <= TRIPWIRE_FLARE_DAMAGE_RADIUS_M.powi(2)
            });
            if in_blast {
                let source = DamageSource {
                    player: f.owner,
                    squad_id: None,
                    name: "Tripwire Flare".into(),
                    role: SquadRole::LineInfantry,
                    is_mortar: false,
                };
                if self.hurt_and_record(victim, TRIPWIRE_FLARE_DAMAGE, &source) {
                    dead.push(victim);
                }
            }
            self.push_ticker(f.x, f.z, "FLARE TRIPPED!", TickerKind::Critical);
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
        self.tripwire_flares
            .retain(|f| f.burning_secs.is_none_or(|left| left > 0.0));
    }
}
