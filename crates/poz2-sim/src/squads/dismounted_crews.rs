//! Vehicle crews and medics on foot, and how they look.
//!
//! - BUG-125 / BUG-130: the ambulance's heal area turns off when it is ordered to move, and it
//!   sends out no jogging medics; dismounted crews report what they are
//!   ([`crate::SimWorld::dismounted_crew_kind`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{SimWorld, SquadId};

// ---------------------------------------------------------------------------------------
// BUG-125 / BUG-130: the ambulance and dismounted crews
// ---------------------------------------------------------------------------------------

/// Retail WC54 heal areas (`aef_timed_ability_ambulance_heal_area`) heal in place: no medic
/// models leave the vehicle until its crew dismounts as a Medic squad.
pub const AMBULANCE_SENDS_RUNNERS: bool = false;
/// `vehicle_crew_troop_mp` animator `armies\aef\soldiers\vehicle_crew\vehicle_crew`.
pub const VEHICLE_CREW_RGM: &str = "data/art/armies/aef/soldiers/vehicle_crew/vehicle_crew.rgm";
/// `usf_medic_mp` animator `armies\aef\soldiers\medic\medic`.
pub const USF_MEDIC_RGM: &str = "data/art/armies/aef/soldiers/medic/medic.rgm";

/// What a dismounted US Forces vehicle crew is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DismountedCrewKind {
    /// `vehicle_crew_squad_mp`: 4 men, M3 Grease Guns, repair (`aef_repair_ability_vehicle_crew_mp`).
    VehicleCrew,
    /// `usf_medic_squad_mp`: the WC54's 3 medics (`medic_auto_heal`, 20 m).
    Medics,
    /// `assault_engineer_squad_mp`: the M3 assault half-track's crew.
    AssaultEngineers,
}

impl DismountedCrewKind {
    /// Retail model of one soldier of the crew.
    pub fn model_rgm(self) -> &'static str {
        match self {
            Self::VehicleCrew => VEHICLE_CREW_RGM,
            Self::Medics => USF_MEDIC_RGM,
            Self::AssaultEngineers => {
                "data/art/armies/aef/soldiers/assault_engineer/assault_engineer.rgm"
            }
        }
    }
}

impl SimWorld {
    // ---- BUG-125 / BUG-130 -------------------------------------------------------------

    /// What `squad_id` is when it is a dismounted US Forces vehicle crew.
    pub fn dismounted_crew_kind(&self, squad_id: SquadId) -> Option<DismountedCrewKind> {
        let sq = self.squads.get(&squad_id)?;
        match sq.retail_squad.as_str() {
            crate::US_VEHICLE_CREW_SQUAD => Some(DismountedCrewKind::VehicleCrew),
            crate::US_MEDIC_SQUAD => Some(DismountedCrewKind::Medics),
            "assault_engineer_squad_mp" if sq.crew_of_vehicle.is_some() => {
                Some(DismountedCrewKind::AssaultEngineers)
            }
            _ => None,
        }
    }
}

/// BUG-454: a medical vehicle squad (the WC54 ambulance) the AI keeps behind the front.
pub fn is_ambulance(retail_squad: &str) -> bool {
    retail_squad.contains("ambulance")
}
