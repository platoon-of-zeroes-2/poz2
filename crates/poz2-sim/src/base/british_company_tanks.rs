//! The Company Post's specialization tanks, and the Platoon Post's Assault Officer.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{Faction, SimWorld};

// ---- BUG-236 / BUG-237: the Company Post's specialization tanks -----------------------------

/// The two tanks the British Company Post (`british_building_2_mp`, the sim's Motor Pool)
/// trains once its specialization is researched (BUG-236): `spawner_ext` slot 31
/// `comet_tank_squad_mp` behind `company_hammer_mp`, slot 32 `churchill_default_squad_mp`
/// behind `company_anvil_mp`. Prices are the retail `squad_cost_ext` (Comet 480 MP / 175
/// fuel, Churchill 490 / 165), both 60 s and 18 popcap. The gate is
/// [`crate::BuildingTech::unlocks_sbps`]. The M5 half-track and the Land Mattress are not
/// on the stock spawner (commander call-ins only, BUG-233/237).
///
/// The Centaur AA (BUG-146, M72) stands first: spawner item and ui slot 11 of the same
/// post, with no specialization gate, 320 MP / 100 fuel, 55 s, 10 popcap.
///
/// The [`BRITISH_OFFICER`] and the [`BRITISH_MEDICS`] stand last: `spawner_ext` slots 13 and 11
/// of the Platoon Command Post (`british_building_1_mp`), four men at 75 MP and 7 s each and
/// three at 60 MP, with nothing to research first. No card listed them, so neither could be
/// trained at all.
pub static BRITISH_SPEC_ROSTER: &[crate::RetailRosterUnit] = &[
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "centaur_aa_mk2_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/centaur_squad_mp/centaur_aa_mk2_squad_mp.rgd",
        name: "Centaur AA Mk. II",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 320.0,
        munitions: 0.0,
        fuel: 100.0,
        popcap: 10,
        build_secs: 55.0,
        models: 1,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "comet_tank_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/comet_tank_squad_mp/comet_tank_squad_mp.rgd",
        name: "Comet Heavy Cruiser Tank",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 480.0,
        munitions: 0.0,
        fuel: 175.0,
        popcap: 18,
        build_secs: 60.0,
        models: 1,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: "churchill_default_squad_mp",
        sbps_path: "attrib/sbps/races/british/vehicles/churchill_squad/churchill_default_squad_mp.rgd",
        name: "Churchill Mk. VII Infantry Tank",
        role: crate::SquadRole::LightTank,
        building: crate::BuildingKind::MotorPool,
        requires: None,
        manpower: 490.0,
        munitions: 0.0,
        fuel: 165.0,
        popcap: 18,
        build_secs: 60.0,
        models: 1,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: BRITISH_OFFICER,
        sbps_path: "attrib/sbps/races/british/soldiers/brit_officer_squad/air_support_officer_squad_mp.rgd",
        name: "Assault Officer",
        role: crate::SquadRole::LineInfantry,
        building: crate::BuildingKind::Barracks,
        requires: None,
        manpower: 300.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 8,
        build_secs: 28.0,
        models: 4,
    },
    crate::RetailRosterUnit {
        faction: Faction::British,
        sbps: BRITISH_MEDICS,
        sbps_path: "attrib/sbps/races/british/soldiers/brit_medic_squad/brit_medic_squad_mp.rgd",
        name: "British Medic Squad",
        role: crate::SquadRole::LineInfantry,
        building: crate::BuildingKind::Barracks,
        requires: None,
        manpower: 180.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 2,
        build_secs: 21.0,
        models: 3,
    },
];

/// The British medics: three men with pistols who tend the infantry round them
/// (`medic_area_heal`). `spawner_ext` slot 11 of the Platoon Command Post
/// (`british_building_1_mp`), with nothing to research first.
///
/// `forward_observation_squad_mp` is left out on purpose: no building's `spawner_ext`, no
/// ability and no commander of the archive fields it, only the campaign's script constants
/// (`attrib/scar/luaconstsauto.scar`) name it.
pub const BRITISH_MEDICS: &str = "brit_medic_squad_mp";

/// The British officer: he and three guards with Stens. A player has one at a time (his squad's
/// own `max_squad_cap` 1, see [`crate::SimWorld::officer_cap_reached`]).
pub const BRITISH_OFFICER: &str = "air_support_officer_squad_mp";

/// `squad_capture_strategic_point_ext/capture_rate_multiplier` of the [`BRITISH_OFFICER`].
pub const OFFICER_CAPTURE_RATE: f32 = 1.25;

/// The [`BRITISH_SPEC_ROSTER`] row of `sbps`, if it is one.
pub fn british_spec_unit(sbps: &str) -> Option<&'static crate::RetailRosterUnit> {
    BRITISH_SPEC_ROSTER.iter().find(|u| u.sbps == sbps)
}

impl SimWorld {
    /// What of [`BRITISH_SPEC_ROSTER`] `player_id` may train now: the Company Post's tanks (the
    /// Centaur at once, the Comet after Hammer, the Churchill after Anvil) and the Platoon
    /// Post's officer and medics. Render shows each on the card of its own post and orders it with
    /// [`crate::SimCommand::ProduceRetail`].
    pub fn british_company_post_spec_units(
        &self,
        player_id: crate::PlayerId,
    ) -> Vec<&'static crate::RetailRosterUnit> {
        BRITISH_SPEC_ROSTER
            .iter()
            .filter(|u| self.roster_unit_unlocked(player_id, u))
            .collect()
    }
}
