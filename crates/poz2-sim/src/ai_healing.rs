//! Where the AI's hurt squads go to be healed.

use crate::{
    dist_sq, BuildingKind, BunkerUpgrade, Faction, FieldDefenseKind, PlayerObservation, SimCommand,
    SquadRole,
};
use crate::ai_objectives::{AiM85, SEC};

/// What [`AiM85::healing`] wants of this think.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Aid {
    Order(SimCommand),
    /// Nothing else is bought until the manpower is there.
    Save,
}

/// Manpower that stays in the bank for the squads coming home.
const AID_RESERVE_MP: f32 = 30.0;
/// Medics come after the opening, with three line squads out.
pub(crate) const AID_FROM_TICKS: u64 = 240 * SEC;
/// An aid order is not given again for this long: it is being trained or built.
const AID_AGAIN_TICKS: u64 = 60 * SEC;

impl AiM85 {
    /// BUG-538: medics for the three armies whose HQ research has none. A squad comes home
    /// some thirteen times in twenty minutes; without medics it went back out with four
    /// fifths of its health.
    pub(crate) fn healing(&mut self, obs: &PlayerObservation, army: Faction) -> Option<Aid> {
        let aid = obs.m85.aid;
        if aid.medics {
            return None;
        }
        if let Some(id) = aid.station {
            return (obs.resources.munitions >= MEDICS_MUN).then_some(Aid::Order(
                SimCommand::UpgradeBunker {
                    defense_id: id,
                    upgrade: BunkerUpgrade::Medic,
                },
            ));
        }
        // BUG-623 (M86): the officers of the US Forces come with their tiers and take the place
        // of the third rifle squad, so in every other match no ambulance ever came, and the
        // hurt squads stood in the yard waiting for it: 13% of all the time, other armies 3%.
        let officers = self.officers && army == Faction::UsForces;
        let line = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.role == SquadRole::LineInfantry || officers && s.role == SquadRole::EliteInfantry
            })
            .count();
        if line < 3
            || obs.tick < AID_FROM_TICKS
            || self
                .aid_at
                .is_some_and(|t| obs.tick.saturating_sub(t) < AID_AGAIN_TICKS)
        {
            return None;
        }
        let (x, z, yaw) = aid.site?;
        let builder = || {
            obs.own_squads
                .iter()
                .filter(|s| {
                    s.role == SquadRole::Pioneer
                        && !s.retreating
                        && !s.garrisoned
                        && !s.in_combat
                        && s.hp_ratio > 0.4
                        && matches!(s.order, crate::OrderKind::None)
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, x, z)
                        .total_cmp(&dist_sq(b.x, b.z, x, z))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| s.id)
        };
        let (price, fuel, order) = match army {
            Faction::UsForces => (
                250.0,
                10.0,
                SimCommand::ProduceRetail {
                    sbps: AMBULANCE.to_string(),
                },
            ),
            Faction::Wehrmacht => (
                150.0,
                0.0,
                SimCommand::BuildFieldDefense {
                    squad_id: builder()?,
                    kind: FieldDefenseKind::Bunker,
                    x,
                    z,
                    yaw,
                },
            ),
            Faction::British if obs.built_structures.contains(&BuildingKind::Barracks) => (
                FORWARD_ASSEMBLY_MP,
                0.0,
                SimCommand::BuildRetailConstruction {
                    squad_id: builder()?,
                    ebp: FORWARD_ASSEMBLY.to_string(),
                    x,
                    z,
                    yaw,
                },
            ),
            _ => return None,
        };
        if obs.resources.fuel < fuel {
            return None;
        }
        if obs.resources.manpower < price + AID_RESERVE_MP {
            return Some(Aid::Save);
        }
        self.aid_at = Some(obs.tick);
        Some(Aid::Order(order))
    }
}

/// BUG-538: the ambulance stands beside the yard where the squads come home and nowhere
/// else. The rules for idle units took it for an armed half-track and sent it to the
/// front with an attack-move: 51 of 76 were lost.
pub(crate) fn park_ambulances(obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    for sq in obs.own_squads.iter().filter(|s| s.ambulance) {
        cmds.retain(|c| c.squad_id() != Some(sq.id));
        let Some((x, z, yaw)) = obs.m85.aid.site else {
            continue;
        };
        let home = dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= AMBULANCE_HOME_M * AMBULANCE_HOME_M;
        let astray = !matches!(sq.order, crate::OrderKind::None);
        if !sq.retreating && ((sq.idle && !home) || astray) {
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: Some(yaw),
            });
        } else if obs.m85.aid.asleep == Some(sq.id) {
            // A drive switches the heal area off; nobody ever switched it on again.
            cmds.push(SimCommand::ToggleAmbulanceHeal { squad_id: sq.id });
        }
    }
}

/// The British field headquarters that takes medics, its price, and that of the medics (the
/// same in a Wehrmacht bunker).
pub(crate) const FORWARD_ASSEMBLY: &str = "brit_forward_hq_mp";
pub(crate) const FORWARD_ASSEMBLY_MP: f32 = 200.0;
pub(crate) const MEDICS_MUN: f32 = 60.0;

/// The US Forces WC54, and how near (m) to the HQ it is at home.
pub(crate) const AMBULANCE: &str = "dodge_wc51_ambulance_squad_mp";
const AMBULANCE_HOME_M: f32 = 24.0;
