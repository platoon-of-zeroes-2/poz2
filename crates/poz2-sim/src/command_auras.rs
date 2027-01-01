//! Standing command auras (BUG-682): what a unit gives the allies round it just by being
//! there.
//!
//! Retail hangs them on the unit's own blueprint (`squad_action_apply_ext/actions/add_aura`,
//! `action_apply_ext`, or a veterancy rank's `squad_actions`), not on an ability, so no order
//! ever started them and the sim had none: the Panzer IV Command Tank, the Command Panther
//! and the Commissar fought as plain units, and a veteran Sherman's Radio Net did nothing.
//!
//! The effects run as `army:` parts ([`crate::commanders::commander_cards`]), which start and end them as
//! squads come into and leave the circle.

use crate::abilities::ability_effects::{
    own, ACC, ARMOR, DAMAGE, Mod, Part, RANGE, RECV_DMG, RELOAD, SIGHT,
};
use crate::{RetailUnitIdentity, SimWorld, Squad, SquadId, SquadRole, dist_sq};

const SPEED: &str = crate::abilities::ability_effects::SPEED;
const ACCELERATE: &str = "acceleration_multiplier";
const DECELERATE: &str = "deceleration_multiplier";

/// Whom one part of an aura reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuraFor {
    Everyone,
    Vehicles,
    /// Everyone on foot, crewed weapons included.
    Foot,
    /// Everyone on foot but mortar teams and officers.
    Fighters,
    Mortars,
    /// `heavy_tank`, `medium_tank` or the T-70.
    Tanks,
}

/// One group of modifiers of an aura.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuraPart {
    pub reaches: AuraFor,
    /// Veterancy the unit giving it needs.
    pub vet: u8,
    pub part: Part,
}

/// One retail command aura.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommandAura {
    /// `attrib/aura/**` stem; the effect runs under `army:<stem>`.
    pub aura: &'static str,
    /// Name for the HUD.
    pub name: &'static str,
    /// Squad blueprints that carry it.
    pub carriers: &'static [&'static str],
    /// `area_info/radius` (m).
    pub radius_m: f32,
    /// How many carriers count at once: with more than one, carrier `n` gives part `n`.
    pub stacks: usize,
    pub parts: &'static [AuraPart],
}

const fn part(reaches: AuraFor, vet: u8, mods: &'static [Mod]) -> AuraPart {
    AuraPart {
        reaches,
        vet,
        part: own(0.0, mods),
    }
}

const RADIO_NET: AuraPart = part(
    AuraFor::Tanks,
    1,
    &[(RELOAD, false, 0.9), (SIGHT, false, 1.05)],
);

/// Every aura a fielded unit carries by itself, from live `AttribArchive.sga`.
pub const COMMAND_AURAS: &[CommandAura] = &[
    // Exclusive: a second Command Tank adds nothing. It does not shield itself.
    CommandAura {
        aura: "command_tank_defensive_mp",
        name: "Command Tank",
        carriers: &["panzer_iv_command_squad_mp"],
        radius_m: 45.0,
        stacks: 1,
        parts: &[part(AuraFor::Everyone, 0, &[(RECV_DMG, false, 0.9)])],
    },
    // Each veterancy rank swaps the aura for one that adds a line to the last.
    CommandAura {
        aura: "command_panther",
        name: "Command Panther",
        carriers: &["panther_commander_squad_mp"],
        radius_m: 80.0,
        stacks: 1,
        parts: &[
            part(
                AuraFor::Vehicles,
                0,
                &[
                    (SPEED, false, 1.1),
                    (ACCELERATE, false, 1.1),
                    (DECELERATE, false, 1.1),
                    (SIGHT, true, 15.0),
                ],
            ),
            part(AuraFor::Vehicles, 2, &[(ACC, false, 1.2)]),
            part(AuraFor::Vehicles, 3, &[(RELOAD, false, 0.8)]),
            part(AuraFor::Vehicles, 4, &[(RANGE, true, 5.0)]),
            part(AuraFor::Foot, 5, &[(ACC, false, 1.2), (RELOAD, false, 0.8)]),
        ],
    },
    // `multiply_add` 0.15 is x1.15.
    CommandAura {
        aura: "soviet_commissar_inspire",
        name: "Commissar",
        carriers: &["commissar_squad_mp"],
        radius_m: 25.0,
        stacks: 1,
        parts: &[
            part(
                AuraFor::Fighters,
                0,
                &[(ACC, false, 1.15), (ARMOR, false, 1.15)],
            ),
            part(
                AuraFor::Mortars,
                0,
                &[(DAMAGE, false, 1.15), (ARMOR, false, 1.15)],
            ),
        ],
    },
    // Radio Net: every other veteran Sherman near a tank hands it a
    // `sherman_battle_group_item_mp`, three at most.
    CommandAura {
        aura: "sherman_battle_group_vet",
        name: "Radio Net",
        carriers: &[
            "m4a3_sherman_squad_mp",
            "m4a3_76mm_sherman_squad_mp",
            "m4a3_76mm_sherman_squad_commander_mp",
            "soviet_76mm_sherman_mp",
        ],
        radius_m: 35.0,
        stacks: 3,
        parts: &[RADIO_NET, RADIO_NET, RADIO_NET],
    },
];

/// The aura running under `army:<name>`.
pub fn command_aura(name: &str) -> Option<&'static CommandAura> {
    COMMAND_AURAS.iter().find(|a| a.aura == name)
}

impl AuraFor {
    fn holds(self, s: &Squad) -> bool {
        self.reaches(s.role, &s.retail_squad)
    }

    /// Whether it reaches a squad of this role and blueprint.
    pub(crate) fn reaches(self, role: SquadRole, sbps: &str) -> bool {
        let is = |types: &[&str]| {
            RetailUnitIdentity::by_sbps(sbps).is_some_and(|u| {
                u.unit_types
                    .iter()
                    .chain(u.squad_types)
                    .any(|t| types.contains(t))
            })
        };
        let vehicle = role.is_vehicle();
        match self {
            AuraFor::Everyone => true,
            AuraFor::Vehicles => vehicle,
            AuraFor::Foot => !vehicle,
            AuraFor::Fighters => !vehicle && role != SquadRole::Mortar && !is(&["officer"]),
            AuraFor::Mortars => role == SquadRole::Mortar,
            AuraFor::Tanks => vehicle && is(&["heavy_tank", "medium_tank", "t_70"]),
        }
    }
}

impl SimWorld {
    /// Every `(squad, aura, part)` in force now.
    pub(crate) fn command_auras_in_force(&self) -> Vec<(SquadId, &'static str, usize)> {
        let mut out = Vec::new();
        for a in COMMAND_AURAS {
            let carriers: Vec<&Squad> = self
                .squads
                .values()
                .filter(|s| s.models > 0 && !s.abandoned_vehicle)
                .filter(|s| a.carriers.contains(&s.retail_squad.as_str()))
                .collect();
            if carriers.is_empty() {
                continue;
            }
            for s in self.squads.values().filter(|s| s.models > 0) {
                let near = carriers.iter().filter(|c| {
                    c.id != s.id
                        && c.team == s.team
                        && dist_sq(c.x, c.z, s.x, s.z) <= a.radius_m * a.radius_m
                });
                if a.stacks > 1 {
                    let givers = near.filter(|c| c.vet_level >= a.parts[0].vet).count();
                    if givers > 0 && a.parts[0].reaches.holds(s) {
                        out.extend((0..givers.min(a.stacks)).map(|i| (s.id, a.aura, i)));
                    }
                } else if let Some(vet) = near.map(|c| c.vet_level).max() {
                    for (i, p) in a.parts.iter().enumerate() {
                        if vet >= p.vet && p.reaches.holds(s) {
                            out.push((s.id, a.aura, i));
                        }
                    }
                }
            }
        }
        out
    }
}
