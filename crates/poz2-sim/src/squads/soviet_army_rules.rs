//! Soviet rules: six-man crews, 7-man Conscripts, 6 m sandbag walls and the commander tanks.
//!
//! - Soviet team weapons crew six; Conscript 7-man rules; Conscript sandbags are 6 m
//!   long; the T-34/85, KV-1 and KV-8 train at the Soviet Tank Depot once the commander
//!   unlocks them; a wrecked HQ stays a husk until engineers repair it to full health.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{PlayerId, SimWorld, Squad};
use crate::protocol::{
    BuildingKind, CommanderSquadUpgrade, Faction, RetailRosterUnit, SquadRole, SquadUpgrade,
};

/// Soviet MG, AT gun, mortar and howitzer crews (`m1910_maxim`, `pm-41`, `zis-3`
/// loadouts list six soldiers).
pub const SOVIET_TEAM_WEAPON_CREW: u32 = 6;

/// Half length of a sandbag fence piece (m): the retail German, OKW and British fence
/// simbox half extent `x 2.46` (a 4.92 m piece; Milestone 52, BUG-079, was 2.4). Walls
/// take their own blueprint's simbox ([`SimWorld::sandbag_half_len`]).
pub const SANDBAG_HALF_LEN_M: f32 = crate::construction::sandbag_lines::FENCE_SANDBAG_HALF_LEN_M;
/// Conscript sandbags are the Soviet wall: a 9.6 m segment, room for a whole squad
/// side by side.
pub const CONSCRIPT_SANDBAG_HALF_LEN_M: f32 = crate::construction::sandbag_lines::SOVIET_SANDBAG_HALF_LEN_M;

/// Commander tanks Soviet players train at the Tank Depot once unlocked. Retail does the
/// same: `tank_depot_mp` `spawner_ext` lists all three behind their unlock upgrade
/// (BUG-278). The other armies' commander units are [`crate::base::commander_roster::COMMANDER_BUILDS`].
pub static COMMANDER_T4_ROSTER: &[RetailRosterUnit] = &[
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "t_34_85_squad_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/t_34_squad/t_34_85_squad_mp.rgd",
        name: "T-34/85 Medium Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 380.0,
        munitions: 0.0,
        fuel: 130.0,
        popcap: 14,
        build_secs: 45.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "kv-1_commander_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/kv-1/kv-1_commander_mp.rgd",
        name: "KV-1 Heavy Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 420.0,
        munitions: 0.0,
        fuel: 145.0,
        popcap: 16,
        build_secs: 60.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Soviet,
        sbps: "kv-8_mp",
        sbps_path: "attrib/sbps/races/soviet/vehicles/kv-8/kv-8_mp.rgd",
        name: "KV-8 Flamethrower Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 390.0,
        munitions: 0.0,
        fuel: 145.0,
        popcap: 14,
        build_secs: 55.0,
        models: 1,
    },
];

/// The commander passive (`attrib/commander_ability/soviet/commander/passive/...`) that
/// unlocks a [`COMMANDER_T4_ROSTER`] unit.
pub fn commander_t4_unlock(sbps: &str) -> Option<&'static str> {
    match sbps {
        "t_34_85_squad_mp" => Some("t34_85_unlock"),
        "kv-1_commander_mp" => Some("kv1_unlock"),
        "kv-8_mp" => Some("kv-8_unlock"),
        _ => None,
    }
}

/// A [`COMMANDER_T4_ROSTER`] unit by squad blueprint.
pub fn commander_t4_unit(sbps: &str) -> Option<&'static RetailRosterUnit> {
    COMMANDER_T4_ROSTER.iter().find(|u| u.sbps == sbps)
}

/// A conscript squad (`conscript_squad_mp`, or its display name).
pub fn is_conscript_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("conscript")
}

/// Whether sandbag walls this squad lays are Conscript walls, longer than a fence piece
/// ([`CONSCRIPT_SANDBAG_HALF_LEN_M`]). The renderer asks this to space and draw a drag.
pub fn lays_wide_sandbags(sq: &Squad) -> bool {
    is_conscript_squad(sq)
}

/// A ZiS-3 crew (`m1942_zis-3_76mm_at_gun_squad_mp`).
pub fn is_zis3_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    key.contains("zis")
}

/// A crewed howitzer (ML-20, B-4, leFH 18, M1 Pack Howitzer, 25-pounder).
pub fn is_howitzer_squad(sq: &Squad) -> bool {
    let key = format!("{} {}", sq.retail_squad, sq.display_name).to_ascii_lowercase();
    [
        "howitzer",
        "ml-20",
        "ml_20",
        "b-4",
        "b4_",
        "le_fh",
        "lefh",
        "25_pounder",
        "25-pounder",
    ]
    .iter()
    .any(|n| key.contains(n))
}

/// MG, AT gun, mortar or howitzer: a team weapon whose Soviet crew is six.
pub fn is_soviet_crew_weapon(sq: &Squad) -> bool {
    !sq.role.is_vehicle()
        && (matches!(
            sq.role,
            SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar
        ) || is_howitzer_squad(sq))
}

/// The 7-man upgrade is barred from a Conscript squad that already carries a slot weapon or
/// the commander PPsH / PTRS package (JD's rule).
pub fn seven_man_blocked(sq: &Squad) -> bool {
    let conscript_like = sq.role == SquadRole::LineInfantry
        && !sq.display_name.to_ascii_lowercase().contains("guard");
    if !conscript_like {
        return false;
    }
    let ppsh_ptrs = |u: &CommanderSquadUpgrade| {
        matches!(
            u,
            CommanderSquadUpgrade::ConscriptPpsh | CommanderSquadUpgrade::ConscriptPtrs
        )
    };
    !sq.slot_weapons.is_empty()
        || sq.weapon_slots_used > 0
        || sq.commander_upgrades.iter().any(ppsh_ptrs)
        || sq
            .pending_commander_upgrade
            .as_ref()
            .is_some_and(|(u, _)| ppsh_ptrs(u))
        || sq
            .squad_upgrades
            .iter()
            .any(|u| matches!(u, SquadUpgrade::Ptrs))
}

impl SimWorld {
    /// Half length of field defense `defense_id` when it is a sandbag wall (m).
    pub fn sandbag_half_len(&self, defense_id: u32) -> f32 {
        if self.m21.wide_sandbags.contains(&defense_id) {
            return CONSCRIPT_SANDBAG_HALF_LEN_M;
        }
        // Milestone 52 (BUG-079): the retail simbox of the wall's blueprint.
        self.field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.kind == crate::protocol::FieldDefenseKind::Sandbags)
            .map_or(SANDBAG_HALF_LEN_M, |d| {
                self.retail_sandbag_half_extents(d).0
            })
    }

    /// Half depth (m) across sandbag wall `defense_id`: its blueprint's retail simbox.
    pub fn sandbag_half_depth(&self, defense_id: u32) -> f32 {
        self.field_defenses
            .iter()
            .find(|d| d.id == defense_id && d.kind == crate::protocol::FieldDefenseKind::Sandbags)
            .map_or(crate::construction::sandbag_lines::FENCE_SANDBAG_HALF_DEPTH_M, |d| {
                self.retail_sandbag_half_extents(d).1
            })
    }

    /// Whether sandbag wall `defense_id` is a Conscript's (the Soviet wall).
    pub fn sandbag_is_conscript_wall(&self, defense_id: u32) -> bool {
        self.m21.wide_sandbags.contains(&defense_id)
    }

    /// Commander tanks `player_id` may train at the Tank Depot now: its locked-in commander
    /// carries the unlock and its command points reach the unlock's cost (or it bought it).
    pub fn unlocked_t4_commander_units(
        &self,
        player_id: PlayerId,
    ) -> Vec<&'static RetailRosterUnit> {
        COMMANDER_T4_ROSTER
            .iter()
            .filter(|u| self.commander_build_block(player_id, u.sbps).is_none())
            .collect()
    }

    /// Soviet MG, AT gun, mortar and howitzer squads crew six, whoever built or recrewed them.
    pub(crate) fn step_crew_rules(&mut self) {
        let soviet: Vec<PlayerId> = self
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| p.faction == Faction::Soviet)
            .map(|(i, _)| i as PlayerId)
            .collect();
        if soviet.is_empty() {
            return;
        }
        for sq in self.squads.values_mut() {
            if soviet.contains(&sq.owner)
                && sq.max_models < SOVIET_TEAM_WEAPON_CREW
                && is_soviet_crew_weapon(sq)
            {
                sq.max_models = SOVIET_TEAM_WEAPON_CREW;
                while sq.slot_offsets.len() < sq.max_models as usize {
                    let i = sq.slot_offsets.len() as f32;
                    sq.slot_offsets
                        .push(((i * 2.4).psin() * 1.8, (i * 2.4).pcos() * 1.8));
                }
            }
            if sq.has_seven_man && seven_man_conscript(sq) {
                sq.weapon_slots_max = 0;
            }
        }
    }
}

/// A 7-man Conscript squad gives up its weapon slots (JD's rule).
fn seven_man_conscript(sq: &Squad) -> bool {
    sq.role == SquadRole::LineInfantry && !sq.display_name.to_ascii_lowercase().contains("guard")
}
