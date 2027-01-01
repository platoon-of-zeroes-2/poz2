//! Milestone 72: what the commander cards do, from their retail files.
//!
//! The doctrine table names each card's files, but the sim then ran most cards on numbers
//! guessed from a word in their name, or ran something else:
//!
//! - BUG-362: a card that is a bare upgrade in retail opens a *dispatch ability* with its own
//!   price and recharge; the sim charged the squad's production price and waited 45 s
//!   ([`CARD_ABILITIES`]). Partisan Troops fielded four squads for 840 manpower.
//! - BUG-363: Assault Infantry Sections, the Cargo Truck, HEAT Shells, For the Fatherland,
//!   Armored Vehicle Detection, the Stuka Strafing Run and the Weapons Crate were something
//!   else entirely, or nothing ([`effect_override`]).
//! - BUG-364: every doctrine upgrade without a modelled effect made the whole army shoot 5 to
//!   12% better (or see further, or harder to hit).
//! - BUG-365: the army-wide orders (For Mother Russia, Combined Arms, Vanguard...) all gave
//!   one of four guessed profiles ([`ARMY_EFFECTS`]).
//! - BUG-366: loitering air strikes fired a salvo of generic shells at once ([`AIR_PLANS`]).
//! - BUG-367: airdrops paid made-up amounts ([`SimWorld::m72_airdrop`]).
//! - BUG-368: the blitzes, Order 227, Rapid Conscription and Relief Infantry paid a crate, a
//!   little experience, speed, or an Assault Grenadier squad.
//! - BUG-369: heavy tanks and officers limited to one in the field could be called again.
//! - BUG-370: a locked-down supply truck earned nothing.
//! - BUG-372: the I&R Pathfinders card fired their artillery barrage itself and never
//!   fielded the squad that calls it.
//! - BUG-371: the three forward posts all were a medic bunker, and Advanced Assembly and
//!   Radio Intercept did nothing.
//!
//! The live tests in `commanders/commander_cards_tests.rs` read the numbers back from the installed game.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::doctrine::{
    BuffProfile, CallInEntry, DoctrineAbility, DoctrineEffect, DoctrineKind, PassiveProfile,
    StrikePayload,
};
use crate::commanders::directional_air_strikes::{AircraftKind, DirectionalCorridorSpec};
use crate::commanders::recon_flights::{STUKA_RECON_LANE_M, TYPHOON_RECON_SIGHT_M};
use crate::abilities::ability_effects::{
    own, ACC, ARMOR, CAPTURE, COOLDOWN, DAMAGE, PEN, POSTURE, Part, RANGE, RECV_ACC, RECV_DMG,
    RELOAD, REVERT, SIGHT, SPEED,
};
use crate::abilities::ability_orders::{Act, DelayedAct};
use crate::{
    dist_sq, DroppedWeapon, PlayerId, PointKind, ReconReveal, SIM_DT, SIM_TICK_HZ, SimWorld, Squad,
    SquadId, SquadRole, SupplyCrate, TeamId, TickerKind, UnitBlueprintStats,
};

// ---------------------------------------------------------------------------------------
// Prices and recharge of cards that only open an ability (BUG-362)
// ---------------------------------------------------------------------------------------

/// The ability a bare-upgrade card opens, with its price and recharge for the offline game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardAbility {
    /// Doctrine row key.
    pub key: &'static str,
    /// `attrib/abilities/**` stem.
    pub ability: &'static str,
    /// `ability_bag/cost`: manpower, munitions, fuel.
    pub cost: [f32; 3],
    /// `ability_bag/recharge_time`.
    pub recharge: f32,
}

const fn card(
    key: &'static str,
    ability: &'static str,
    cost: [f32; 3],
    recharge: f32,
) -> CardAbility {
    CardAbility {
        key,
        ability,
        cost,
        recharge,
    }
}

pub const CARD_ABILITIES: &[CardAbility] = &[
    card(
        "paradrop_anti_tank_gun",
        "paradrops_anti_tank_gun",
        [125.0, 60.0, 0.0],
        27.0,
    ),
    card(
        "paradropped_support_drop",
        "air_drop_combat_group",
        [380.0, 80.0, 0.0],
        46.0,
    ),
    card(
        "paratroopers_mp",
        "paratroopers_paradrop_mp",
        [360.0, 0.0, 0.0],
        46.0,
    ),
    card(
        "pathfinders",
        "pathfinders_dispatch",
        [290.0, 0.0, 0.0],
        25.0,
    ),
    card(
        "pathfinders_recon",
        "pathfinders_recon_dispatch",
        [290.0, 0.0, 0.0],
        50.0,
    ),
    card(
        "m5_halftrack_brits",
        "m5_quad_halftrack_british_dispatch",
        [240.0, 0.0, 30.0],
        40.0,
    ),
    card(
        "mortar_81mm",
        "m1_81mm_mortar_dispatch_brits_mp",
        [230.0, 0.0, 0.0],
        60.0,
    ),
    card("raid_tommys", "raid_section_mp", [280.0, 0.0, 0.0], 35.0),
    card(
        "assault_tommys",
        "assault_sections",
        [280.0, 0.0, 0.0],
        35.0,
    ),
    card(
        "mechanized_group",
        "mechanized_assault_group",
        [490.0, 0.0, 20.0],
        44.0,
    ),
    card("stug_short_barrel", "stug_iii_e", [260.0, 0.0, 75.0], 60.0),
    card(
        "urban_assault_panzer_grenadiers",
        "urban_assault_grenadiers",
        [360.0, 0.0, 0.0],
        28.0,
    ),
    card(
        "supply_truck_lockdown",
        "supply_truck",
        [200.0, 0.0, 0.0],
        30.0,
    ),
    card(
        "stuka_strafe",
        "stuka_strafing_run",
        [0.0, 125.0, 0.0],
        180.0,
    ),
    card(
        "commissar_squad",
        "commissar_squad_mp",
        [120.0, 0.0, 0.0],
        12.0,
    ),
    card("dshk_machinegun", "dshk_mp", [300.0, 0.0, 0.0], 36.0),
    card(
        "dshk_machinegun_paradrop",
        "paradrop_dshk",
        [125.0, 50.0, 0.0],
        27.0,
    ),
    card("guard_troops", "cmd_guard_troops", [360.0, 0.0, 0.0], 36.0),
    card(
        "guards_airbourne_troops",
        "airbourne_paradrop",
        [360.0, 0.0, 0.0],
        46.0,
    ),
    card(
        "hm120_mortar_unlock",
        "cmd_120mm_mortar_crew",
        [340.0, 0.0, 0.0],
        60.0,
    ),
    card(
        "is-2_support",
        "cmd_is2_heavy_tank",
        [640.0, 0.0, 230.0],
        180.0,
    ),
    card("kv2_unlock", "kv-2", [630.0, 0.0, 230.0], 180.0),
    card(
        "partisan_commander_troops",
        "partisans_commander_anti_infantry",
        [210.0, 0.0, 0.0],
        16.0,
    ),
    card("shock_troops", "cmd_shock_troops", [360.0, 0.0, 0.0], 44.0),
    card(
        "tank_detection",
        "tank_detection_ability",
        [0.0, 45.0, 0.0],
        90.0,
    ),
    card(
        "weapon_crate_drop",
        "paradrop_weapon_crate",
        [0.0, 60.0, 0.0],
        40.0,
    ),
    card(
        "fallschrimjager_dispatch",
        "fallschirmjaeger",
        [340.0, 0.0, 0.0],
        56.0,
    ),
    card(
        "opel_blitz_dispatch",
        "opel_blitz_reinforce_truck_dispatch",
        [200.0, 0.0, 20.0],
        70.0,
    ),
];

pub fn card_ability(key: &str) -> Option<&'static CardAbility> {
    CARD_ABILITIES.iter().find(|c| c.key == key)
}

/// The squads a card fields where the doctrine table lists none, or every variant at once.
pub(crate) fn card_squads(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "pathfinders_recon" => {
            &["attrib/sbps/races/aef/soldiers/pathfinder_squad/pathfinder_squad_recon_mp.rgd"]
        }
        "assault_tommys" => {
            &["attrib/sbps/races/british/soldiers/tommy_squad/tommy_squad_assault_mp.rgd"]
        }
        "supply_truck_lockdown" => &[
            "attrib/sbps/races/german/vehicles/opel_blitz_supply_squad/opel_blitz_supply_squad.rgd",
        ],
        "partisan_commander_troops" => {
            &["attrib/sbps/races/soviet/soldiers/partisan_commander_squads/partisans_squad_mp.rgd"]
        }
        _ => return None,
    })
}

/// The retail squad of the Cargo Truck. It locks down exactly as the ZIS-6 does, so it
/// carries that truck's command card.
pub const CARGO_TRUCK: &str = "opel_blitz_supply_squad";

/// Heavy vehicles whose card stops recharging while one is in the field
/// (`requirements_self_recharge/required_squad`, cap 1): `(card, squad)`.
pub const RECHARGE_WAITS: &[(&str, &str)] = &[
    ("m26_pershing_dispatch", "m26_pershing_mp"),
    ("breakthrough_operation", "churchill_crocodile_mp"),
    ("churchill_avre", "churchill_avre_squad_mp"),
    ("elefant_unlock", "elefant_tank_destroyer_squad_mp"),
    ("tiger_tank", "tiger_squad_mp"),
    ("tiger_tank_ace", "tiger_ace_squad_mp"),
    ("kv2_unlock", "kv-2_mp"),
    ("is-2_support", "is-2_mp"),
    ("isu152_unlock", "isu-152_mp"),
    ("tiger_tank_okw", "west_german_tiger_squad_mp"),
    ("jagdtiger", "jagdtiger_td_squad_mp"),
    ("sturmtiger_dispatch", "sturmtiger_squad_mp"),
    ("command_panther", "king_tiger_squad_mp"),
];

/// Cards refused while this many of their squad are in the field (`required_squad
/// max_squad_cap`): `(card, squad, cap)`.
pub const FIELD_CAPS: &[(&str, &str, usize)] = &[
    ("assault_field_officer", "assault_officer_squad_mp", 1),
    ("jaeger_commander", "jaeger_officer_squad_mp", 1),
    (
        "luftwaffe_field_officer",
        "assault_officer_squad_luftwaffe_variant_mp",
        1,
    ),
    ("commissar_officer_squad", "commissar_commander_squad_mp", 1),
    ("command_panther", "panther_commander_squad_mp", 1),
    ("terror_officer", "terror_officer_squad_mp", 1),
    ("observation_valentine", "valentine_observation_mp", 1),
    ("armor_commander", "panzer_iv_command_squad_mp", 1),
    ("zis_6_supply_truck", "zis_6_supply_truck_mp", 8),
    ("supply_truck_lockdown", CARGO_TRUCK, 8),
];

// ---------------------------------------------------------------------------------------
// What kind of card it is (BUG-363)
// ---------------------------------------------------------------------------------------

/// The kind of a card the doctrine table files wrongly.
pub(crate) fn kind_override(key: &str) -> Option<DoctrineKind> {
    Some(match key {
        "assault_tommys" | "supply_truck_lockdown" | "pathfinders_recon" => DoctrineKind::CallIn,
        "heat_shells" => DoctrineKind::Passive,
        "for_the_father_land" | "tank_detection" | "relief_infantry" | "british_hold_the_line" => {
            DoctrineKind::Buff
        }
        "stuka_strafe" => DoctrineKind::Strike,
        _ => return None,
    })
}

const fn buff(secs: f32, vehicles: bool) -> DoctrineEffect {
    DoctrineEffect::Buff(BuffProfile {
        secs,
        infantry: true,
        vehicles,
        ..BuffProfile::NEUTRAL
    })
}

/// What the card does where the keyword rules get it wrong. A [`DoctrineEffect::Buff`] here
/// only tells how long the order lasts: its modifiers are in [`ARMY_EFFECTS`].
pub(crate) fn effect_override(row: &DoctrineAbility) -> Option<DoctrineEffect> {
    let key = row.key();
    if let Some(e) = army_effect(key) {
        return Some(buff(e.secs, e.parts.iter().any(|p| p.who == Who::Vehicles)));
    }
    Some(match key {
        "supply_truck_lockdown" => DoctrineEffect::CallIn {
            squads: card_squads(key)?,
            entry: CallInEntry::OffMap,
        },
        "assault_tommys" | "partisan_commander_troops" | "pathfinders_recon" => {
            DoctrineEffect::CallIn {
                squads: card_squads(key)?,
                entry: CallInEntry::Base,
            }
        }
        "heat_shells" => DoctrineEffect::Passive(PassiveProfile::NEUTRAL),
        "manpower_blitz" => buff(300.0, false),
        "munition_blitz" => buff(240.0, false),
        "command_vehicle" => buff(0.0, true),
        "stuka_strafe" => DoctrineEffect::Barrage {
            shells: 8,
            spread: 6.0,
            delay: 4.0,
            interval: 0.35,
            radius: 3.5,
            damage: 20.0,
            payload: StrikePayload::Blast,
            line: true,
        },
        // `loiter_area_radius` 75 for 60 s; the Stuka's single pass looks 100 m
        // ahead through 90 degrees.
        "recon_loiter" | "il-2_recon" | "recon_plane" => DoctrineEffect::Recon {
            radius: 75.0,
            secs: 60.0,
        },
        "aerial_superiority_recon_plane" => DoctrineEffect::Recon {
            radius: STUKA_RECON_LANE_M,
            secs: 15.0,
        },
        // `subreveal_area` of the whole sector for 60 s.
        "early_warning" => DoctrineEffect::Recon {
            radius: 40.0,
            secs: 60.0,
        },
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------
// Army-wide orders (BUG-365)
// ---------------------------------------------------------------------------------------

/// Which of the player's squads a part of an order reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// Everyone on foot, crewed weapons included.
    Infantry,
    /// Everyone on foot but anti-tank guns, mortars and howitzers.
    Light,
    /// Anti-tank guns, mortars and howitzers.
    Guns,
    /// Machine-gun teams.
    Hmg,
    Vehicles,
    /// Vehicles and the crews that left theirs.
    Crews,
}

/// When it holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum When {
    Always,
    /// Not fighting for this long (s).
    Calm(f32),
    /// Not fighting for this long and not retreating.
    Quiet(f32),
    /// Inside own supplied territory.
    OwnGround,
    /// Inside own territory, and calm for this long.
    OwnGroundCalm(f32),
    /// An own vehicle (or infantry squad) is within this distance (m).
    NearVehicle(f32),
    NearInfantry(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmyPart {
    pub who: Who,
    pub when: When,
    /// `apply_to_future_units`: squads that arrive during the order get it too.
    pub future: bool,
    pub part: Part,
}

/// One order to the whole army.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmyEffect {
    /// Doctrine row key.
    pub key: &'static str,
    /// `attrib/abilities/**` stem.
    pub ability: &'static str,
    pub secs: f32,
    pub parts: &'static [ArmyPart],
}

const fn army(
    who: Who,
    when: When,
    future: bool,
    mods: &'static [crate::abilities::ability_effects::Mod],
) -> ArmyPart {
    ArmyPart {
        who,
        when,
        future,
        part: own(0.0, mods),
    }
}

const CHARGE: &[crate::abilities::ability_effects::Mod] = &[(ACC, false, 1.15), (RECV_ACC, false, 0.9)];
const FASTER: &[crate::abilities::ability_effects::Mod] = &[(POSTURE, true, 1.0)];

/// Seconds Valiant Assault lasts: what the card says ("Duration 30 seconds", UCS 11065286). The
/// archive disagrees with itself and with the card: `duration_time` is 45 and
/// `apply_modifiers_action/duration` 60. The player is told 30, so 30 it is; the full 60 kept a
/// whole army sprinting for a minute.
pub(crate) const VALIANT_ASSAULT_SECS: f32 = 30.0;

pub const ARMY_EFFECTS: &[ArmyEffect] = &[
    ArmyEffect {
        key: "combined_arms",
        ability: "combined_arms",
        secs: 45.0,
        parts: &[
            army(
                Who::Vehicles,
                When::NearInfantry(30.0),
                true,
                &[(RANGE, true, 5.0), (RELOAD, false, 0.7)],
            ),
            army(
                Who::Infantry,
                When::NearVehicle(30.0),
                true,
                &[(ACC, false, 1.3), (RELOAD, false, 0.8)],
            ),
        ],
    },
    ArmyEffect {
        key: "raid_tactics",
        ability: "raid_tactics",
        secs: 45.0,
        parts: &[
            army(Who::Infantry, When::Always, true, &[(SIGHT, true, 7.0)]),
            army(
                Who::Vehicles,
                When::Always,
                true,
                &[(CAPTURE, true, 1.5), (REVERT, true, 2.5)],
            ),
        ],
    },
    ArmyEffect {
        key: "assault",
        ability: "assault",
        secs: 45.0,
        parts: &[
            army(Who::Infantry, When::Always, true, CHARGE),
            army(Who::Infantry, When::Calm(4.0), true, FASTER),
        ],
    },
    ArmyEffect {
        key: "rapid_advance",
        ability: "rapid_advance",
        secs: 60.0,
        parts: &[
            army(
                Who::Vehicles,
                When::Always,
                true,
                &[(CAPTURE, true, 1.0), (REVERT, true, 1.0)],
            ),
            army(
                Who::Infantry,
                When::Always,
                true,
                &[(CAPTURE, false, 2.0), (REVERT, false, 2.0)],
            ),
        ],
    },
    ArmyEffect {
        key: "breakthrough",
        ability: "breakthrough",
        secs: 60.0,
        parts: &[army(
            Who::Vehicles,
            When::Always,
            false,
            &[
                (CAPTURE, true, 0.0),
                (RELOAD, false, 0.85),
                (SPEED, false, 1.25),
            ],
        )],
    },
    ArmyEffect {
        key: "fast_march",
        ability: "fast_march",
        secs: 20.0,
        parts: &[army(Who::Light, When::Always, false, FASTER)],
    },
    ArmyEffect {
        key: "counterattack_tactics",
        ability: "counterattack_tactics",
        secs: 60.0,
        parts: &[army(
            Who::Infantry,
            When::Always,
            true,
            &[(CAPTURE, false, 2.5), (REVERT, false, 1.5)],
        )],
    },
    ArmyEffect {
        key: "breakthrough_tactics",
        ability: "breakthrough_tactics",
        secs: 60.0,
        parts: &[army(
            Who::Infantry,
            When::Always,
            true,
            &[(REVERT, false, 3.0)],
        )],
    },
    ArmyEffect {
        key: "for_mother_russia",
        ability: "for_mother_russia_ability",
        secs: 60.0,
        parts: &[
            army(Who::Infantry, When::Always, true, CHARGE),
            army(Who::Infantry, When::Calm(5.0), true, FASTER),
            army(Who::Guns, When::Always, true, &[(ACC, false, 1.25)]),
            army(Who::Hmg, When::Always, true, &[(ACC, false, 1.5)]),
        ],
    },
    ArmyEffect {
        key: "valiant_assault",
        ability: "valiant_assault",
        secs: VALIANT_ASSAULT_SECS,
        parts: &[
            army(Who::Infantry, When::Always, true, CHARGE),
            army(Who::Infantry, When::Calm(5.0), true, FASTER),
        ],
    },
    ArmyEffect {
        key: "for_the_father_land",
        ability: "for_the_fatherland",
        secs: 45.0,
        parts: &[army(
            Who::Infantry,
            When::OwnGround,
            true,
            &[(RECV_ACC, false, 0.65)],
        )],
    },
    ArmyEffect {
        key: "hold_the_line",
        ability: "hold_the_line",
        secs: 30.0,
        parts: &[
            ArmyPart {
                who: Who::Infantry,
                when: When::Always,
                future: false,
                part: Part {
                    pinned: true,
                    ..own(0.0, &[(ARMOR, false, 1.5), (DAMAGE, false, 1.5)])
                },
            },
            ArmyPart {
                who: Who::Vehicles,
                when: When::Always,
                future: false,
                part: Part {
                    pinned: true,
                    ..own(0.0, &[(DAMAGE, false, 1.5), (RECV_DMG, false, 0.667)])
                },
            },
        ],
    },
    ArmyEffect {
        key: "radio_silence",
        ability: "radio_silence",
        secs: 55.0,
        parts: &[army(
            Who::Light,
            When::Quiet(6.0),
            true,
            &[(SPEED, false, 1.4)],
        )],
    },
    ArmyEffect {
        key: "british_hold_the_line",
        ability: "british_hold_the_line",
        secs: 70.0,
        parts: &[army(
            Who::Infantry,
            When::OwnGround,
            true,
            &[(RECV_ACC, false, 0.8)],
        )],
    },
    // The next three change no squad's numbers: [`SimWorld::step_m72_cards`] carries them out.
    ArmyEffect {
        key: "spy_network",
        ability: "spy_network",
        secs: 15.0,
        parts: &[],
    },
    ArmyEffect {
        key: "tank_detection",
        ability: "tank_detection_ability",
        secs: 30.0,
        parts: &[],
    },
    ArmyEffect {
        key: "rapid_conscription",
        ability: "rapid_conscription",
        secs: 60.0,
        parts: &[],
    },
    ArmyEffect {
        key: "relief_infantry",
        ability: "relief_infantry",
        secs: 60.0,
        parts: &[],
    },
];

/// Parts that run without an order of their own, under `army:<name>#<part>` like the rest.
const STANDING: &[(&str, &[ArmyPart])] = &[
    // `elite_vehicle_crews`: vehicles and their crews learn 15% faster.
    (
        "elite_vehicle_crews",
        &[army(
            Who::Crews,
            When::Always,
            true,
            &[("received_experience_squad_modifier", false, 1.15)],
        )],
    ),
    // `command_vehicle`: what the aura gives; the vehicle itself fights worse.
    (
        "command_vehicle",
        &[
            army(
                Who::Infantry,
                When::Always,
                true,
                &[
                    (ACC, false, 1.2),
                    (COOLDOWN, false, 0.8),
                    (RELOAD, false, 0.8),
                ],
            ),
            army(
                Who::Vehicles,
                When::Always,
                true,
                &[
                    (ACC, false, 1.3),
                    (COOLDOWN, false, 0.7),
                    (RELOAD, false, 0.7),
                    (PEN, false, 1.15),
                ],
            ),
            army(
                Who::Vehicles,
                When::Always,
                true,
                &[
                    (ACC, false, 0.5),
                    (COOLDOWN, false, 2.0),
                    (RELOAD, false, 2.0),
                ],
            ),
        ],
    ),
    // A medical crate: infantry shoots better and is harder to hit; gun crews reload faster.
    (
        "medical_supplies",
        &[
            army(
                Who::Light,
                When::Always,
                true,
                &[(ACC, false, 1.15), (RECV_ACC, false, 0.87)],
            ),
            army(
                Who::Guns,
                When::Always,
                true,
                &[(RECV_ACC, false, 0.87), (RELOAD, false, 0.87)],
            ),
        ],
    ),
    // `resupply_station_aura`: vehicles near a Forward Supply Station reload faster.
    (
        FORWARD_STATION,
        &[army(
            Who::Vehicles,
            When::Always,
            true,
            &[(RELOAD, false, 0.85)],
        )],
    ),
    // Air Resupply: everyone on foot moves up faster on own ground.
    (
        "reinforce_the_front",
        &[army(Who::Infantry, When::OwnGroundCalm(0.0), true, FASTER)],
    ),
];

pub fn army_effect(key: &str) -> Option<&'static ArmyEffect> {
    ARMY_EFFECTS.iter().find(|e| e.key == key)
}

/// The standing effects and what each gives the squads round its source. The Command Vehicle's
/// third part is the price the vehicle itself pays.
pub(crate) fn standing_parts() -> impl Iterator<Item = (&'static str, &'static [ArmyPart])> {
    STANDING.iter().map(|(name, parts)| (*name, if *name == "command_vehicle" { &parts[..2] } else { *parts }))
}

pub(crate) const ARMY_PREFIX: &str = "army:";

/// Whether a running part belongs to an order of the player rather than to the squad itself.
pub(crate) fn is_army_key(key: &str) -> bool {
    key.starts_with(ARMY_PREFIX)
}

/// The part under `army:<name>` number `i` ([`crate::abilities::ability_effects::part_of_key`]).
pub(crate) fn army_part(stem: &str, i: usize) -> Option<&'static Part> {
    let name = stem.strip_prefix(ARMY_PREFIX)?;
    if let Some(a) = crate::command_auras::command_aura(name) {
        return a.parts.get(i).map(|p| &p.part);
    }
    army_parts(name)?.get(i).map(|p| &p.part)
}

fn army_parts(name: &str) -> Option<&'static [ArmyPart]> {
    army_effect(name)
        .map(|e| e.parts)
        .or_else(|| STANDING.iter().find(|(n, _)| *n == name).map(|(_, p)| *p))
}

/// The Forward Supply Station as a placed structure: mends vehicles and reinforces.
pub(crate) const FORWARD_STATION: &str = "forward_repair_station_mp";
/// A landed glider with its headquarters: medics, reinforcement and a retreat point.
pub(crate) const GLIDER_HQ: &str = "glider_headquarters_mp";
/// How far both the station's aura and its reinforcement reach (m).
pub(crate) const STATION_REACH_M: f32 = 25.0;
/// `advanced_assembly_research_repair_mp`: manpower, munitions, seconds.
pub const ADVANCED_ASSEMBLY: (f32, f32, f32) = (100.0, 45.0, 25.0);

/// Reach of the Designated Command Vehicle (m): infantry, vehicles.
const COMMAND_AURA_M: (f32, f32) = (40.0, 30.0);
/// `extended_sight_radius` of Soviet infantry (m).
const TANK_DETECTION_M: f32 = 90.0;
/// A medical crate's aura: radius (m), seconds, health it mends once.
const MEDICAL_AURA: (f32, f32, f32) = (25.0, 30.0, 27.0);

/// An order in force.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunningCard {
    pub player: PlayerId,
    /// Doctrine row key, or `reinforce_the_front`.
    pub key: String,
    pub left: f32,
    pub age: f32,
    /// Squads in the field when it was given.
    pub members: BTreeSet<SquadId>,
    /// Soldiers lost since (Rapid Conscription, Relief Infantry), and whether the free
    /// squad has come.
    pub fallen: u32,
    pub relieved: bool,
    /// Seconds until Typhoons answer again (Hold the Line!).
    pub answer_in: f32,
}

/// What a crate holds besides resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrateKind {
    Medical,
    /// `paradrop_crate_svt`: four SVT-40s for Conscripts, else 60 munitions.
    SvtRifles,
}

/// An opened medical crate's aura, moving with the squad that took it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MedicalAura {
    pub on: SquadId,
    pub secs: f32,
    pub healed: BTreeSet<SquadId>,
}

/// Milestone 72 commander state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CardState {
    pub running: Vec<RunningCard>,
    /// Designated Command Vehicles, one a player.
    pub command_vehicles: BTreeMap<PlayerId, SquadId>,
    /// Crates on the field that hold more than resources, by [`SupplyCrate::id`].
    pub crates: BTreeMap<u32, CrateKind>,
    pub auras: Vec<MedicalAura>,
    /// Supply trucks locked down, and for how long (s).
    pub trucks: BTreeMap<SquadId, f32>,
    /// Forward Assemblies with Advanced Assembly's repair team: seconds of research left.
    pub assemblies: BTreeMap<u32, f32>,
    /// The newest squad Radio Intercept has listened to.
    pub heard: SquadId,
    /// Some squad holds an `army:` part.
    active: bool,
}

// ---------------------------------------------------------------------------------------
// Air strikes (BUG-366)
// ---------------------------------------------------------------------------------------

/// `search_attack_target/target_info`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hunts {
    /// Attacks the clicked point.
    Point,
    Infantry,
    Vehicles,
    Anyone,
}

/// What one plane drops or fires in one pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AirGun {
    pub weapon: &'static str,
    /// Hardpoints, and rounds each gives a pass (`rate_of_fire` x `burst/duration`).
    pub guns: u8,
    pub rounds: u8,
    pub damage: f32,
    pub aoe: f32,
    pub pen: f32,
    pub suppression: f32,
    pub friendly: f32,
    /// `target_attack_time_sec`, `target_lead_in_distance`, `target_lead_out_distance`,
    /// `attack_sway_width`.
    pub run: [f32; 4],
}

/// One plane of a strike.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sortie {
    pub squad: &'static str,
    pub aircraft: AircraftKind,
    /// Seconds from the click until it is over the target.
    pub arrive: f32,
    /// `loiter_time_sec`; `0`: one pass and gone.
    pub loiter: f32,
    pub attacks: u8,
    pub gap: f32,
    pub hunts: Hunts,
    pub gun: AirGun,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AirPlan {
    /// Doctrine row key.
    pub key: &'static str,
    pub ability: &'static str,
    /// `loiter_area_radius` (m).
    pub radius: f32,
    pub sorties: &'static [Sortie],
}

#[allow(clippy::too_many_arguments)]
const fn sortie(
    squad: &'static str,
    aircraft: AircraftKind,
    arrive: f32,
    loiter: f32,
    attacks: u8,
    gap: f32,
    hunts: Hunts,
    gun: AirGun,
) -> Sortie {
    Sortie {
        squad,
        aircraft,
        arrive,
        loiter,
        attacks,
        gap,
        hunts,
        gun,
    }
}

const HISPANO: AirGun = AirGun {
    weapon: "hawker_typhoon_20mm_hispano_cannons",
    guns: 2,
    rounds: 50,
    damage: 14.0,
    aoe: 0.0,
    pen: 42.5,
    suppression: 0.0135,
    friendly: 1.0,
    run: [4.25, 20.0, 20.0, 4.0],
};
const TYPHOON_ROCKETS: AirGun = AirGun {
    weapon: "hawker_typhoon_rocket_left",
    guns: 2,
    rounds: 3,
    damage: 80.0,
    aoe: 6.0,
    pen: 420.0,
    suppression: 0.0,
    friendly: 0.025,
    run: [4.25, 8.0, 10.0, 4.0],
};
/// Two 37 mm cannon, a shot every 1.125 s over the 4.25 s run.
const STUKA_CANNON: AirGun = AirGun {
    weapon: "stuka_37mm_cannon_left_mp",
    guns: 2,
    rounds: 3,
    damage: 50.0,
    aoe: 3.0,
    pen: 170.0,
    suppression: 0.2,
    friendly: 0.25,
    run: [4.25, 10.0, 5.0, 4.0],
};
const VYA: AirGun = AirGun {
    weapon: "il2_vya-23_autocannon_mp",
    guns: 2,
    rounds: 50,
    damage: 3.0,
    aoe: 0.0,
    pen: 42.5,
    suppression: 0.0135,
    friendly: 0.025,
    run: [4.25, 12.0, 10.0, 3.0],
};
const MG17: AirGun = AirGun {
    weapon: "stuka_mg_17",
    guns: 2,
    rounds: 68,
    damage: 2.5,
    aoe: 0.0,
    pen: 2.0,
    suppression: 0.25,
    friendly: 1.0,
    run: [4.25, 20.0, 20.0, 4.0],
};
const MG17_ASSAULT: AirGun = AirGun {
    weapon: "stuka_mg_17_assault",
    damage: 5.0,
    pen: 100.0,
    run: [2.125, 20.0, 20.0, 3.0],
    ..MG17
};
const MG17_SECTOR: AirGun = AirGun {
    weapon: "stuka_mg_17_sector_assault",
    suppression: 0.0125,
    run: [2.75, 20.0, 20.0, 4.0],
    ..MG17
};
const BOMBS: AirGun = AirGun {
    weapon: "tactical_bomber_bombs",
    guns: 1,
    rounds: 24,
    damage: 300.0,
    aoe: 5.0,
    pen: 1000.0,
    suppression: 0.0,
    friendly: 0.5,
    run: [2.125, 40.0, 40.0, 7.0],
};
const BOMBS_ACCURATE: AirGun = AirGun {
    weapon: "tactical_bomber_bombs_accurate",
    aoe: 10.0,
    run: [2.125, 40.0, 40.0, 1.0],
    ..BOMBS
};

use AircraftKind::{Il2, Stuka, Typhoon};

const STUKA_37: &str = "stuka_ground_anti_tank_squad";
const STRAFE_TYPHOON: &str = "strafe_hawker_typhoon_mp";
const ROCKET_TYPHOON: &str = "rocket_hawker_typhoon_mp";
const ASSAULT_STUKA: &str = "stuka_ground_attack_west_germans_squad";
const SECTOR_STUKA: &str = "stuka_ground_attack_squad_sector_assault_mp";

pub const AIR_PLANS: &[AirPlan] = &[
    AirPlan {
        key: "straffing_run",
        ability: "strafing_run",
        radius: 50.0,
        sorties: &[
            sortie(
                STRAFE_TYPHOON,
                Typhoon,
                6.0,
                25.0,
                3,
                18.0,
                Hunts::Infantry,
                HISPANO,
            ),
            sortie(
                ROCKET_TYPHOON,
                Typhoon,
                6.0,
                23.0,
                3,
                18.0,
                Hunts::Vehicles,
                TYPHOON_ROCKETS,
            ),
        ],
    },
    AirPlan {
        key: "stuka_close_air_support",
        ability: "stuka_close_air_support",
        radius: 50.0,
        sorties: &[
            sortie(
                STUKA_37,
                Stuka,
                6.0,
                25.0,
                3,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
            sortie(
                STUKA_37,
                Stuka,
                9.5,
                23.0,
                3,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
        ],
    },
    AirPlan {
        key: "il-2_sturmovik_attack",
        ability: "il-2_sturmovik_attack",
        radius: 50.0,
        sorties: &[
            sortie(
                "il-2_stumovik_squad_mp",
                Il2,
                6.0,
                25.0,
                3,
                18.0,
                Hunts::Infantry,
                VYA,
            ),
            sortie(
                "il-2_stumovik_squad_mp",
                Il2,
                9.5,
                23.0,
                3,
                18.0,
                Hunts::Infantry,
                VYA,
            ),
        ],
    },
    AirPlan {
        key: "stuka_strafe",
        ability: "stuka_strafing_run",
        radius: 50.0,
        sorties: &[sortie(
            "stuka_ground_attack_squad",
            Stuka,
            4.0,
            23.0,
            3,
            18.0,
            Hunts::Anyone,
            MG17,
        )],
    },
    AirPlan {
        key: "airborne_assault",
        ability: "airborne_assault",
        radius: 50.0,
        sorties: &[
            sortie(
                ASSAULT_STUKA,
                Stuka,
                3.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                MG17_ASSAULT,
            ),
            sortie(
                ASSAULT_STUKA,
                Stuka,
                6.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                MG17_ASSAULT,
            ),
            sortie(
                ASSAULT_STUKA,
                Stuka,
                10.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                MG17_ASSAULT,
            ),
            sortie(
                STUKA_37,
                Stuka,
                20.0,
                25.0,
                2,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
            sortie(
                STUKA_37,
                Stuka,
                24.0,
                23.0,
                2,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
        ],
    },
    AirPlan {
        key: "okw_sector_assault",
        ability: "okw_sector_assault",
        radius: 50.0,
        sorties: &[
            sortie(
                SECTOR_STUKA,
                Stuka,
                5.0,
                45.0,
                3,
                4.0,
                Hunts::Anyone,
                MG17_SECTOR,
            ),
            sortie(
                STUKA_37,
                Stuka,
                6.0,
                23.0,
                3,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
            sortie(
                SECTOR_STUKA,
                Stuka,
                10.0,
                45.0,
                3,
                4.0,
                Hunts::Anyone,
                MG17_SECTOR,
            ),
            sortie(
                STUKA_37,
                Stuka,
                9.5,
                23.0,
                3,
                18.0,
                Hunts::Vehicles,
                STUKA_CANNON,
            ),
        ],
    },
    AirPlan {
        key: "allied_strategic_bombing",
        ability: "allied_strategic_bombing",
        radius: 50.0,
        sorties: &[
            sortie(
                "hawker_typhoon_air_superiority_mp",
                Typhoon,
                6.0,
                0.0,
                1,
                18.0,
                Hunts::Anyone,
                AirGun {
                    weapon: "hawker_typhoon_20mm_hispano_cannons_strategic_bombing",
                    damage: 8.0,
                    ..HISPANO
                },
            ),
            sortie(
                "tactical_bombers_accurate",
                AircraftKind::Heinkel,
                10.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS_ACCURATE,
            ),
            sortie(
                "tactical_bombers",
                AircraftKind::Heinkel,
                14.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS,
            ),
            sortie(
                "tactical_bombers",
                AircraftKind::Heinkel,
                15.5,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS,
            ),
        ],
    },
    AirPlan {
        key: "strategic_bombing",
        ability: "strategic_bombing",
        radius: 50.0,
        sorties: &[
            sortie(
                "tactical_bombers",
                AircraftKind::Heinkel,
                20.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS,
            ),
            sortie(
                "tactical_bombers",
                AircraftKind::Heinkel,
                23.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS,
            ),
            sortie(
                "tactical_bombers",
                AircraftKind::Heinkel,
                26.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS,
            ),
            sortie(
                "tactical_bombers_accurate",
                AircraftKind::Heinkel,
                30.0,
                0.0,
                1,
                1.0,
                Hunts::Point,
                BOMBS_ACCURATE,
            ),
        ],
    },
    // What Hold the Line! sends against an enemy in own territory.
    AirPlan {
        key: HOLD_THE_LINE_AIR,
        ability: "british_hold_the_line",
        radius: 60.0,
        sorties: &[
            sortie(
                STRAFE_TYPHOON,
                Typhoon,
                3.0,
                40.0,
                3,
                18.0,
                Hunts::Infantry,
                AirGun {
                    run: [4.25, 12.0, 10.0, 3.0],
                    ..HISPANO
                },
            ),
            sortie(
                ROCKET_TYPHOON,
                Typhoon,
                3.0,
                20.0,
                3,
                8.0,
                Hunts::Vehicles,
                AirGun {
                    run: [3.0, 8.0, 10.0, 2.0],
                    ..TYPHOON_ROCKETS
                },
            ),
        ],
    },
];

const HOLD_THE_LINE_AIR: &str = "british_hold_the_line_typhoons";

/// The plan a card key, ability stem or `.rgd` path flies.
pub fn air_plan(ability: &str) -> Option<&'static AirPlan> {
    let stem = ability
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(ability)
        .trim_end_matches(".rgd");
    AIR_PLANS.iter().find(|p| p.key == stem)
}

impl Sortie {
    /// This plane's pass as the Milestone 55 strikes lay theirs.
    fn pass(&self, ability: &'static str) -> DirectionalCorridorSpec {
        let g = self.gun;
        DirectionalCorridorSpec {
            ability,
            aircraft_squad: self.squad,
            aircraft_kind: self.aircraft,
            weapon: g.weapon,
            guns: g.guns,
            cost_mun: 0.0,
            recharge_secs: 0.0,
            delay_secs: 0.0,
            approach_distance_m: 0.0,
            attack_time_secs: g.run[0],
            lead_in_m: g.run[1],
            lead_out_m: g.run[2],
            sway_width_m: g.run[3],
            sway_hz: 2.0,
            speed: 100.0,
            dive_height_m: 30.0,
            damage: g.damage,
            aoe_radius_m: g.aoe,
            rate_of_fire: 0.0,
            burst_secs: 0.0,
            suppression: g.suppression,
            friendly_fire: g.friendly,
            penetration: g.pen,
            rounds_per_gun: g.rounds,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The simulation
// ---------------------------------------------------------------------------------------

fn calm_for(s: &Squad, tick: u64, secs: f32) -> bool {
    s.last_combat_tick
        .is_none_or(|t| tick.saturating_sub(t) >= (secs * SIM_TICK_HZ as f32) as u64)
}

fn is_gun(s: &Squad) -> bool {
    matches!(s.role, SquadRole::AtGun | SquadRole::Mortar)
}

impl Who {
    fn holds(self, s: &Squad) -> bool {
        self.reaches(s.role, &s.retail_squad)
    }

    /// Whether it reaches a squad of this role and blueprint.
    pub(crate) fn reaches(self, role: SquadRole, sbps: &str) -> bool {
        let foot = !role.is_vehicle();
        let gun = matches!(role, SquadRole::AtGun | SquadRole::Mortar);
        match self {
            Who::Infantry => foot,
            Who::Light => foot && !gun,
            Who::Guns => foot && gun,
            Who::Hmg => role == SquadRole::MachineGun,
            Who::Vehicles => !foot,
            // data-driven-ok: the crews' own blueprints, as before
            Who::Crews => !foot || sbps.contains("vehicle_crew"),
        }
    }
}

impl SimWorld {
    fn owns_card(&self, player: PlayerId, key: &str) -> bool {
        self.players.get(player as usize).is_some_and(|p| {
            p.doctrine_unlocks
                .iter()
                .any(|u| u.rsplit('/').next().and_then(|f| f.strip_suffix(".rgd")) == Some(key))
        })
    }

    /// `order227`: "increase resource income, but retreating is no longer possible".
    pub(crate) fn m72_may_not_retreat(&self, player: PlayerId) -> bool {
        self.owns_card(player, "order227")
    }

    /// How many squads `stem` the player has in the field.
    fn m72_fielded(&self, player: PlayerId, stem: &str) -> usize {
        self.squads
            .values()
            .filter(|s| s.owner == player && s.models > 0 && s.retail_squad == stem)
            .count()
    }

    /// Whether `key`'s recharge stands still because its heavy tank is in the field.
    pub(crate) fn m72_recharge_waits(&self, player: PlayerId, key: &str) -> bool {
        RECHARGE_WAITS
            .iter()
            .any(|(k, stem)| *k == key && self.m72_fielded(player, stem) > 0)
    }

    /// Whether the card may not be used now although it is recharged: its unit is in the
    /// field, or three blitzes already run.
    pub(crate) fn m72_card_capped(&self, player: PlayerId, key: &str) -> bool {
        FIELD_CAPS
            .iter()
            .any(|(k, stem, cap)| *k == key && self.m72_fielded(player, stem) >= *cap)
            || (key.ends_with("_blitz")
                && self
                    .m72
                    .cards
                    .running
                    .iter()
                    .filter(|c| c.player == player && c.key == key)
                    .count()
                    >= 3)
    }

    /// The own vehicle nearest the click, for Designate Command Vehicle.
    fn m72_command_target(&self, player: PlayerId, x: f32, z: f32) -> Option<SquadId> {
        self.squads
            .values()
            .filter(|s| s.owner == player && s.models > 0 && s.role.is_vehicle())
            .filter(|s| !s.retail_squad.contains("carrier"))
            .map(|s| (dist_sq(s.x, s.z, x, z), s.id))
            .filter(|(d, _)| *d <= 100.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id)| id)
    }

    /// The fuel or munitions point under the click that the player's side owns.
    fn m72_drop_zone(&self, player: PlayerId, x: f32, z: f32) -> Option<(f32, f32, PointKind)> {
        let team = self.players.get(player as usize)?.team;
        self.points
            .iter()
            .filter(|p| {
                p.owner_team == Some(team)
                    && matches!(p.kind, PointKind::Fuel | PointKind::Munition)
            })
            .map(|p| (dist_sq(p.x, p.z, x, z), p))
            .filter(|(d, _)| *d <= 15.0 * 15.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| (p.x, p.z, p.kind))
    }

    /// Why `row` cannot be used at `(x, z)`, before its price is paid.
    pub(crate) fn m72_card_refusal(
        &self,
        player: PlayerId,
        row: &DoctrineAbility,
        x: f32,
        z: f32,
    ) -> Option<&'static str> {
        match row.key() {
            "command_vehicle" if self.m72_command_target(player, x, z).is_none() => {
                Some("NEEDS ONE OF YOUR VEHICLES!")
            }
            "air_drop_resources" if self.m72_drop_zone(player, x, z).is_none() => {
                Some("NEEDS YOUR FUEL OR MUNITIONS POINT!")
            }
            _ => None,
        }
    }

    /// Carry out `row` when it is one of this module's. Costs are already paid.
    pub(crate) fn m72_use_card(
        &mut self,
        player: PlayerId,
        row: &DoctrineAbility,
        name: &str,
        (x, z): (f32, f32),
        duration: f32,
    ) -> bool {
        let key = row.key();
        let Some((team, hq)) = self
            .players
            .get(player as usize)
            .map(|p| (p.team, (p.hq_x, p.hq_z)))
        else {
            return false;
        };
        if let Some(e) = army_effect(key) {
            self.m72_start_card(player, key, e.secs * duration);
            self.push_ticker(hq.0, hq.1, name.to_uppercase(), TickerKind::Xp);
            return true;
        }
        if let Some(plan) = air_plan(key) {
            self.m72_fly(player, team, plan, name, x, z);
            return true;
        }
        match key {
            // `-0.0833` manpower a tick is -40 a minute.
            "manpower_blitz" | "munition_blitz" => {
                let secs = if key == "manpower_blitz" {
                    300.0
                } else {
                    240.0
                };
                if let Some(p) = self.players.get_mut(player as usize) {
                    let (mp, mun) = if key == "manpower_blitz" {
                        (500.0, 0.0)
                    } else {
                        (0.0, 75.0)
                    };
                    p.resources.manpower += mp;
                    p.resources.munitions += mun;
                    self.match_stats.note_gathered(player, mp, mun, 0.0);
                }
                self.m72_start_card(player, key, secs);
                self.push_ticker(hq.0, hq.1, name.to_uppercase(), TickerKind::Xp);
            }
            "command_vehicle" => {
                if let Some(id) = self.m72_command_target(player, x, z) {
                    self.m72.cards.command_vehicles.insert(player, id);
                    self.push_ticker(x, z, "COMMAND VEHICLE", TickerKind::Xp);
                }
            }
            "mark_vehicle" => self.m72_mark_vehicle(team, x, z),
            "forward_repair_station" | "command_hq" | "glider_headquarters" => {
                self.m72_raise_post(player, key, x, z);
                self.push_ticker(x, z, name.to_uppercase(), TickerKind::Xp);
            }
            "air_drop_resources"
            | "air_drop_supply_run"
            | "air_drop_medical_supplies"
            | "reinforce_the_front"
            | "weapon_crate_drop" => {
                self.m72_airdrop(player, team, key, x, z);
                self.push_ticker(x, z, name.to_uppercase(), TickerKind::Xp);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn m72_start_card(&mut self, player: PlayerId, key: &str, secs: f32) {
        // A second cast of an order renews it; only the blitzes stack.
        if !key.ends_with("_blitz") {
            self.m72
                .cards
                .running
                .retain(|c| c.player != player || c.key != key);
        }
        let members = self
            .squads
            .values()
            .filter(|s| s.owner == player)
            .map(|s| s.id)
            .collect();
        self.m72.cards.running.push(RunningCard {
            player,
            key: key.to_string(),
            left: secs,
            age: 0.0,
            members,
            fallen: 0,
            relieved: false,
            answer_in: 20.0,
        });
    }

    /// `mark_vehicle`: after 3 s the enemy vehicle takes 35% more damage for a minute, and
    /// the spotter plane keeps it in sight.
    fn m72_mark_vehicle(&mut self, team: TeamId, x: f32, z: f32) {
        let target = self
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0 && s.role.is_vehicle())
            .map(|s| (dist_sq(s.x, s.z, x, z), s.id, s.x, s.z))
            .filter(|t| t.0 <= 28.0 * 28.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((_, id, tx, tz)) = target else {
            return;
        };
        if let Some(parts) = crate::abilities::ability_effects::ability_parts("mark_vehicle") {
            self.m72_start_parts(id, "mark_vehicle", parts);
        }
        self.m23.marked.insert(id, 60.0);
        self.recon_reveals.push(ReconReveal {
            team,
            x: tx,
            z: tz,
            radius: 30.0,
            remaining_secs: 60.0,
        });
        self.push_ticker(tx, tz, "VEHICLE MARKED!", TickerKind::Critical);
    }

    /// The three forward posts (BUG-371). Retail turns a garrisoned ambient building into one,
    /// or lands a glider; here it stands where the player points.
    pub(crate) fn m72_raise_post(&mut self, owner: PlayerId, key: &str, x: f32, z: f32) {
        use crate::construction::retail_constructions::{
            ConstructionCategory, ConstructionRuntime, PlacedRetailConstruction,
        };
        let Some((team, faction)) = self
            .players
            .get(owner as usize)
            .map(|p| (p.team, p.faction))
        else {
            return;
        };
        let (x, z) = self.clamp_to_playable(x, z);
        let (ebp, runtime) = match key {
            "forward_repair_station" => (FORWARD_STATION, ConstructionRuntime::Repair),
            "glider_headquarters" => (
                GLIDER_HQ,
                ConstructionRuntime::ForwardHq {
                    reinforce_m: STATION_REACH_M,
                },
            ),
            _ => (
                "command_hq",
                ConstructionRuntime::ForwardHq {
                    reinforce_m: STATION_REACH_M,
                },
            ),
        };
        let kind = crate::FieldDefenseKind::Bunker;
        let id = self.next_defense_id;
        self.next_defense_id += 1;
        self.field_defenses.push(crate::FieldDefense {
            id,
            owner,
            team,
            faction,
            kind,
            x,
            z,
            yaw: 0.0,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: crate::BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        self.retail_placed.insert(
            id,
            PlacedRetailConstruction {
                ebp: ebp.to_string(),
                category: ConstructionCategory::ForwardHq,
                runtime,
                armed_at: None,
                fire_cd: 0.0,
                paid: (0.0, 0.0, 0.0),
            },
        );
    }

    /// Where `player`'s infantry may retreat to besides its base: landed glider headquarters.
    pub(crate) fn m72_retreat_posts(
        &self,
        player: PlayerId,
    ) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.field_defenses
            .iter()
            .filter(move |d| d.owner == player && !d.destroyed && d.hp > 0.0)
            .filter(|d| {
                self.retail_placed
                    .get(&d.id)
                    .is_some_and(|p| p.ebp == GLIDER_HQ)
            })
            .map(|d| (d.x, d.z))
    }

    /// Advanced Assembly: Forward Assembly `id` researches a Royal Engineer repair team
    /// instead of its medics or retreat point. Returns whether it started.
    pub(crate) fn m72_start_assembly_repair(&mut self, player: PlayerId, id: u32) -> bool {
        let free = self.owns_card(player, "advanced_assembly")
            && !self.m72.cards.assemblies.contains_key(&id)
            && self.forward_assembly_status(id).upgrade.is_none();
        let spot = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == id
                    && d.owner == player
                    && !d.destroyed
                    && d.hp > 0.0
                    && d.build_progress >= 0.999
            })
            .map(|d| (d.x, d.z));
        let (Some((x, z)), true) = (spot, free) else {
            return false;
        };
        let (mp, mun, secs) = ADVANCED_ASSEMBLY;
        let purse = &mut self.players[player as usize].resources;
        if purse.manpower < mp || purse.munitions < mun {
            self.note_resource_denied(player, mp, mun, 0.0, 0);
            return false;
        }
        purse.manpower -= mp;
        purse.munitions -= mun;
        self.m72.cards.assemblies.insert(id, secs);
        self.push_ticker(x, z, "RESEARCHING", TickerKind::Xp);
        true
    }

    fn m72_step_assemblies(&mut self) {
        if self.m72.cards.assemblies.is_empty() {
            return;
        }
        let standing: BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        self.m72
            .cards
            .assemblies
            .retain(|id, _| standing.contains(id));
        for secs in self.m72.cards.assemblies.values_mut() {
            *secs = (*secs - SIM_DT).max(0.0);
        }
    }

    /// Whether Forward Assembly `id` keeps Royal Engineers.
    pub(crate) fn m72_assembly_repairs(&self, id: u32) -> bool {
        self.m72
            .cards
            .assemblies
            .get(&id)
            .is_some_and(|s| *s <= 0.0)
    }

    /// Radio Intercept (`enable_decryption`): the player's headquarters hears of every squad
    /// the enemy brings into the field.
    fn m72_listen(&mut self) {
        let newest = self.squads.keys().next_back().copied().unwrap_or(0);
        let heard = self.m72.cards.heard;
        self.m72.cards.heard = newest.max(heard);
        if newest <= heard {
            return;
        }
        let ears: Vec<(TeamId, f32, f32)> = (0..self.players.len() as PlayerId)
            .filter(|p| self.owns_card(*p, "radio_intercept"))
            .map(|p| &self.players[p as usize])
            .map(|p| (p.team, p.hq_x, p.hq_z))
            .collect();
        for (team, x, z) in ears {
            let news: Vec<String> = self
                .squads
                .range(heard + 1..)
                .filter(|(_, s)| s.team != team && s.models > 0)
                .map(|(_, s)| format!("INTERCEPT: {}", s.display_name.to_uppercase()))
                .collect();
            for text in news {
                self.push_ticker(x, z, text, TickerKind::Critical);
            }
        }
    }

    // ---- airdrops (BUG-367) ------------------------------------------------------------

    fn m72_airdrop(&mut self, owner: PlayerId, team: TeamId, key: &str, x: f32, z: f32) {
        let parachute = |w: &mut Self, act: Act, secs: f32, dx: f32, dz: f32| {
            w.m72.acts.push(DelayedAct {
                act,
                owner,
                team,
                x: x + dx,
                z: z + dz,
                secs,
                by: None,
            });
        };
        match key {
            // Five planes, twelve seconds apart, each with 30 munitions or 10 fuel.
            "air_drop_resources" => {
                let Some((px, pz, kind)) = self.m72_drop_zone(owner, x, z) else {
                    return;
                };
                let (munitions, fuel) = if kind == PointKind::Fuel {
                    (0.0, 10.0)
                } else {
                    (30.0, 0.0)
                };
                for i in 0..5u8 {
                    let a = f32::from(i) * 1.257;
                    let act = Act::Crate { munitions, fuel };
                    parachute(
                        self,
                        act,
                        3.0 + 12.0 * f32::from(i),
                        px - x + 5.0 * a.psin(),
                        pz - z + 5.0 * a.pcos(),
                    );
                }
            }
            // `cargo_plane_supply_drop`: a PaK 40, an MG 34 and a crate.
            "air_drop_supply_run" => {
                parachute(
                    self,
                    Act::Gun("pak40_75mm_at_gun_squad_mp".into()),
                    3.0,
                    -5.0,
                    0.0,
                );
                parachute(
                    self,
                    Act::Gun("mg34_heavy_machine_gun_squad_mp".into()),
                    3.0,
                    5.0,
                    0.0,
                );
                parachute(
                    self,
                    Act::Crate {
                        munitions: 25.0,
                        fuel: 10.0,
                    },
                    3.0,
                    0.0,
                    5.0,
                );
            }
            "air_drop_medical_supplies" => {
                for (dx, dz) in [(-6.0, 0.0), (6.0, 0.0), (0.0, 6.0)] {
                    parachute(self, Act::CardCrate(CrateKind::Medical), 3.0, dx, dz);
                }
            }
            "reinforce_the_front" => {
                parachute(
                    self,
                    Act::Gun("brit_6_pounder_at_gun_squad_mp".into()),
                    3.0,
                    -6.0,
                    0.0,
                );
                parachute(
                    self,
                    Act::Gun("m1_81mm_mortar_british_squad_mp".into()),
                    3.0,
                    6.0,
                    0.0,
                );
                for (dx, dz) in [(-6.0, 7.0), (6.0, 7.0), (0.0, 9.0)] {
                    parachute(self, Act::CardCrate(CrateKind::Medical), 5.0, dx, dz);
                }
                self.m72_start_card(owner, "reinforce_the_front", 40.0);
            }
            "weapon_crate_drop" => {
                parachute(self, Act::CardCrate(CrateKind::SvtRifles), 9.0, 0.0, 0.0)
            }
            _ => {}
        }
    }

    /// A crate leaves the plane.
    pub(crate) fn m72_drop_crate(
        &mut self,
        team: TeamId,
        x: f32,
        z: f32,
        munitions: f32,
        fuel: f32,
        kind: Option<CrateKind>,
    ) {
        let (x, z) = self.clamp_to_playable(x, z);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.supply_crates.push(SupplyCrate {
            id,
            owner_team: team,
            x,
            z,
            fall_remaining: 3.0,
            manpower: 0.0,
            fuel,
            munitions,
        });
        if let Some(kind) = kind {
            self.m72.cards.crates.insert(id, kind);
        }
    }

    /// The blueprint behind a retail squad stem, roster or commander unit.
    fn m72_blueprint(&self, stem: &str) -> Option<UnitBlueprintStats> {
        let commander = self
            .stats
            .doctrine_units
            .iter()
            .filter(|(p, _)| crate::doctrine::sbps_stem(p) == stem)
            .min_by(|a, b| a.0.cmp(b.0));
        if let Some((_, bp)) = commander {
            return Some(bp.clone());
        }
        if let Some(bp) = self.stats.retail_unit_blueprint(stem) {
            return Some(bp.clone());
        }
        let unit = crate::roster_unit(stem)?;
        Some(self.stats.roster_blueprint(unit))
    }

    /// An abandoned crew-served weapon comes down for anyone to man.
    pub(crate) fn m72_drop_gun(&mut self, owner: PlayerId, stem: &str, x: f32, z: f32) {
        let Some(bp) = self.m72_blueprint(stem) else {
            return;
        };
        let (x, z) = self.clamp_to_playable(x, z);
        let faction = crate::roster_unit(stem)
            .map(|u| u.faction)
            .or_else(|| self.players.get(owner as usize).map(|p| p.faction))
            .unwrap_or(crate::Faction::Wehrmacht);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let hp = crate::combat::team_weapon_crews::decrewed_weapon_max_hp(stem);
        self.dropped_weapons.push(DroppedWeapon {
            id,
            role: bp.role,
            faction,
            x,
            z,
            hp,
            max_hp: hp,
            yaw: 0.0,
            display_name: bp.display_name.clone(),
            weapon: Some(bp.weapon.clone()),
            retail_squad: stem.to_string(),
        });
        self.push_ticker(x, z, "SUPPLIES LANDED!", TickerKind::Xp);
    }

    /// `squad` opened crate `id`. Returns the munitions a weapon crate turns into when the
    /// squad cannot use the rifles; `None` when the crate holds only resources.
    pub(crate) fn m72_open_crate(&mut self, id: u32, squad: SquadId) -> Option<f32> {
        match self.m72.cards.crates.remove(&id)? {
            CrateKind::Medical => {
                self.m72.cards.auras.push(MedicalAura {
                    on: squad,
                    secs: MEDICAL_AURA.1,
                    healed: BTreeSet::new(),
                });
                Some(0.0)
            }
            CrateKind::SvtRifles => {
                let Some(sq) = self.squads.get_mut(&squad) else {
                    return Some(0.0);
                };
                if !sq.retail_squad.starts_with("conscript") || !sq.has_free_weapon_slot() {
                    return Some(60.0);
                }
                crate::push_slot_weapon(sq, "conscript_svt_rifle_mp", 4, None, None);
                if let Some(w) = sq.slot_weapons.last_mut() {
                    w.item_slots = 1;
                }
                sq.weapon_slots_used = sq.weapon_slots_used.saturating_add(1);
                Some(0.0)
            }
        }
    }

    // ---- air strikes -------------------------------------------------------------------

    fn m72_fly(
        &mut self,
        player: PlayerId,
        team: TeamId,
        plan: &AirPlan,
        name: &str,
        x: f32,
        z: f32,
    ) {
        let id = self.m57.next_loiter_id;
        self.m57.next_loiter_id += 1;
        let planes = plan
            .sorties
            .iter()
            .enumerate()
            .map(|(i, s)| crate::commanders::loiter_strikes::LoiterPlane {
                arrive_secs: s.arrive,
                leave_secs: s.arrive + s.loiter.max(s.gun.run[0] + 1.0),
                attacks_left: s.attacks,
                next_attack_secs: s.arrive,
                orbit: i as f32 * std::f32::consts::TAU / plan.sorties.len() as f32,
            })
            .collect();
        self.m57.loiters.push(crate::commanders::loiter_strikes::LoiterStrike {
            id,
            owner: player,
            team,
            ability: plan.key.to_string(),
            name: name.to_string(),
            x,
            z,
            elapsed_secs: 0.0,
            planes,
        });
        if plan.key == "allied_strategic_bombing" {
            // `recon_hawker_typhoon_assault_mp` flies ahead.
            self.launch_recon(player, (x, z), TYPHOON_RECON_SIGHT_M, 0.0, None, name.to_string());
        }
        self.push_ticker(x, z, name.to_uppercase(), TickerKind::Critical);
    }

    /// Plane `pi` of strike `li` is due an attack.
    pub(crate) fn m72_air_pass(&mut self, li: usize, pi: usize, plan: &'static AirPlan) {
        let (owner, team, name, cx, cz, orbit) = {
            let l = &self.m57.loiters[li];
            (
                l.owner,
                l.team,
                l.name.clone(),
                l.x,
                l.z,
                l.planes[pi].orbit,
            )
        };
        let Some(s) = plan.sorties.get(pi) else {
            return;
        };
        let target = match s.hunts {
            Hunts::Point => Some((cx, cz)),
            hunts => self
                .squads
                .values()
                .filter(|t| t.team != team && t.models > 0 && t.boarded_in.is_none())
                .filter(|t| match hunts {
                    Hunts::Infantry => !t.role.is_vehicle(),
                    Hunts::Vehicles => t.role.is_vehicle(),
                    _ => true,
                })
                .filter(|t| dist_sq(t.x, t.z, cx, cz) <= plan.radius * plan.radius)
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, cx, cz)
                        .total_cmp(&dist_sq(b.x, b.z, cx, cz))
                        .then(a.id.cmp(&b.id))
                })
                .map(|t| (t.x, t.z)),
        };
        let plane = &mut self.m57.loiters[li].planes[pi];
        let Some((tx, tz)) = target else {
            plane.next_attack_secs += 1.0;
            return;
        };
        plane.attacks_left = plane.attacks_left.saturating_sub(1);
        plane.next_attack_secs += s.gap;
        let r = plan.radius * 0.8;
        let (px, pz) = (cx + r * orbit.psin(), cz + r * orbit.pcos());
        let heading = (tx - px).patan2(tz - pz);
        let first = self.grenades.len();
        self.m55_lay_rounds(owner, &s.pass(plan.ability), &name, (tx, tz), heading);
        self.load_loiter_rounds(
            li,
            pi,
            first,
            crate::commanders::aircraft_in_flight::STRIKE_ROUND_FLIGHT_SECS,
        );
    }

    // ---- per tick ----------------------------------------------------------------------

    /// A soldier of `owner` fell.
    pub(crate) fn m72_count_fallen(&mut self, owner: PlayerId, n: u32) {
        for c in self
            .m72
            .cards
            .running
            .iter_mut()
            .filter(|c| c.player == owner)
        {
            c.fallen += n;
        }
    }

    /// How much faster `player` trains a unit: Rapid Conscription and Relief Infantry.
    /// `squad_build_time_modifier` 0.75 for crewed weapons and 0.5 for vehicles,
    /// `cost_ticks_modifier` 0.5 for soldiers.
    pub(crate) fn m72_training_speed(&self, player: PlayerId, role: SquadRole) -> f32 {
        let hurried = self.m72.cards.running.iter().any(|c| {
            c.player == player && matches!(c.key.as_str(), "rapid_conscription" | "relief_infantry")
        });
        match hurried {
            false => 1.0,
            true if !role.is_vehicle() && role.is_team_weapon() => 1.0 / 0.75,
            true => 2.0,
        }
    }

    /// How much faster squad `s` gets its replacements.
    pub(crate) fn m72_reinforce_speed(&self, s: &Squad) -> f32 {
        let resupplied = self
            .m72
            .cards
            .running
            .iter()
            .any(|c| c.player == s.owner && c.key == "reinforce_the_front")
            && self.point_in_team_supply(s.team, s.x, s.z);
        self.m72_training_speed(s.owner, SquadRole::LineInfantry)
            * if resupplied { 2.0 } else { 1.0 }
    }

    pub(crate) fn step_m72_cards(&mut self) {
        self.m72_step_truck_income();
        self.m72_step_card_income();
        let mut running = std::mem::take(&mut self.m72.cards.running);
        for c in &mut running {
            c.left -= SIM_DT;
            c.age += SIM_DT;
            self.m72_step_card(c);
        }
        running.retain(|c| c.left > 0.0);
        // A squad called while the list was out may have added nothing: cards only start
        // from commands.
        self.m72.cards.running = running;
        self.m72_step_auras();
        self.m72_step_assemblies();
        self.m72_listen();
        let squads = &self.squads;
        self.m72
            .cards
            .command_vehicles
            .retain(|_, id| squads.get(id).is_some_and(|s| s.models > 0));
        let crates = &self.supply_crates;
        self.m72
            .cards
            .crates
            .retain(|id, _| crates.iter().any(|c| c.id == *id));
        self.m72_sync_army_parts();
    }

    /// The orders that do more than change numbers.
    fn m72_step_card(&mut self, c: &mut RunningCard) {
        let Some(team) = self.players.get(c.player as usize).map(|p| p.team) else {
            return;
        };
        match c.key.as_str() {
            "spy_network" => {
                let seen: Vec<(f32, f32)> = self
                    .squads
                    .values()
                    .filter(|s| s.team != team && s.models > 0)
                    .map(|s| (s.x, s.z))
                    .collect();
                self.recon_reveals
                    .extend(seen.into_iter().map(|(x, z)| ReconReveal {
                        team,
                        x,
                        z,
                        radius: 2.0,
                        remaining_secs: SIM_DT * 1.5,
                    }));
            }
            "tank_detection" => {
                let eyes: Vec<(f32, f32)> = self
                    .squads
                    .values()
                    .filter(|s| {
                        s.owner == c.player
                            && s.models > 0
                            && s.role.is_infantry()
                            && !s.role.is_vehicle()
                    })
                    .map(|s| (s.x, s.z))
                    .collect();
                let seen: Vec<(f32, f32)> = self
                    .squads
                    .values()
                    .filter(|t| t.team != team && t.models > 0 && t.role.is_vehicle())
                    .filter(|t| {
                        eyes.iter().any(|e| {
                            dist_sq(e.0, e.1, t.x, t.z) <= TANK_DETECTION_M * TANK_DETECTION_M
                        })
                    })
                    .map(|t| (t.x, t.z))
                    .collect();
                self.recon_reveals
                    .extend(seen.into_iter().map(|(x, z)| ReconReveal {
                        team,
                        x,
                        z,
                        radius: 2.0,
                        remaining_secs: SIM_DT * 1.5,
                    }));
            }
            // `self_replacement_squad_action`: enough losses bring one squad for free.
            "rapid_conscription" | "relief_infantry" if !c.relieved => {
                let (losses, stem) = if c.key == "rapid_conscription" {
                    (6, "conscript_squad_mp")
                } else {
                    (5, "ostruppen_squad_mp")
                };
                if c.fallen >= losses {
                    c.relieved = true;
                    // Retail's `ostruppen_squad_reserves_mp` is the Ostruppen squad again.
                    if let Some(bp) = self.m72_blueprint(stem) {
                        self.m72_relief(c.player, bp);
                    }
                }
            }
            // For 40 s, 20 s after the call, Typhoons meet whoever enters own territory.
            "british_hold_the_line" => {
                c.answer_in -= SIM_DT;
                if c.answer_in <= 0.0 && c.age < 60.0 {
                    let intruder = self
                        .squads
                        .values()
                        .filter(|s| s.team != team && s.models > 0 && !s.stealthed)
                        .find(|s| self.m72_own_ground(team, s.x, s.z))
                        .map(|s| (s.x, s.z));
                    if let (Some((x, z)), Some(plan)) = (intruder, air_plan(HOLD_THE_LINE_AIR)) {
                        self.m72_fly(c.player, team, plan, "Hold The Line!", x, z);
                        c.answer_in = 20.0;
                    } else {
                        c.answer_in = 1.0;
                    }
                }
            }
            _ => {}
        }
    }

    fn m72_relief(&mut self, player: PlayerId, bp: UnitBlueprintStats) {
        let (x, z) = self
            .players
            .get(player as usize)
            .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
        self.deploy_call_in(player, bp, "REINFORCEMENTS", (x, z));
    }

    /// Own territory for an order that only counts there. A map without territory is nobody's.
    fn m72_own_ground(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.point_in_hq_sector(x, z, Some(team))
            || self.map.territory.as_ref().is_some_and(|t| {
                let sector = t.sector_at_world(x, z, self.playable_width, self.playable_height);
                sector != 0
                    && self.sector_owner(sector) == Some(team)
                    && self.is_sector_supplied(team, sector)
            })
    }

    fn m72_step_card_income(&mut self) {
        let mut per_min: BTreeMap<PlayerId, f32> = BTreeMap::new();
        for c in self
            .m72
            .cards
            .running
            .iter()
            .filter(|c| c.key.ends_with("_blitz"))
        {
            *per_min.entry(c.player).or_default() -= 40.0;
        }
        let orders: Vec<PlayerId> = (0..self.players.len() as PlayerId)
            .filter(|p| self.m72_may_not_retreat(*p))
            .collect();
        for p in orders {
            *per_min.entry(p).or_default() += 50.0;
        }
        for (id, mp) in per_min {
            if let Some(p) = self.players.get_mut(id as usize) {
                p.resources.manpower = (p.resources.manpower + mp * SIM_DT / 60.0).max(0.0);
            }
            self.match_stats
                .note_gathered(id, mp * SIM_DT / 60.0, 0.0, 0.0);
        }
    }

    /// Cargo Trucks and ZIS-6s locked down on an own point earn what the point gives, five
    /// seconds after they stop; one truck a sector.
    fn m72_step_truck_income(&mut self) {
        let locked: BTreeSet<SquadId> = self
            .m23
            .squads
            .iter()
            .filter(|(_, s)| {
                s.active_buffs
                    .contains_key("supply_truck_lockdown_soviet_mp")
            })
            .map(|(id, _)| *id)
            .filter(|id| self.squads.get(id).is_some_and(|s| s.models > 0))
            .collect();
        if locked.is_empty() {
            self.m72.cards.trucks.clear();
            return;
        }
        self.m72.cards.trucks.retain(|id, _| locked.contains(id));
        let mut served = BTreeSet::new();
        let mut paid = Vec::new();
        for id in locked {
            let t = self.m72.cards.trucks.entry(id).or_default();
            *t += SIM_DT;
            if *t < 5.0 {
                continue;
            }
            let Some((owner, team, x, z)) =
                self.squads.get(&id).map(|s| (s.owner, s.team, s.x, s.z))
            else {
                continue;
            };
            let Some((sector, kind)) = self.m72_point_of_sector(team, x, z) else {
                continue;
            };
            if served.insert(sector) {
                paid.push((owner, kind));
            }
        }
        for (owner, kind) in paid {
            // Income a tick x 480 ticks a minute.
            let (fuel, munitions) = match kind {
                PointKind::Fuel => (7.0, 0.0),
                PointKind::Munition => (0.0, 11.0),
                PointKind::Strategic => (3.0, 5.0),
                PointKind::Victory => continue,
            };
            if let Some(p) = self.players.get_mut(owner as usize) {
                p.resources.fuel += fuel * SIM_DT / 60.0;
                p.resources.munitions += munitions * SIM_DT / 60.0;
            }
            self.match_stats.note_gathered(
                owner,
                0.0,
                munitions * SIM_DT / 60.0,
                fuel * SIM_DT / 60.0,
            );
        }
    }

    /// The own resource point of the sector `(x, z)` lies in (without territory, within 25 m).
    fn m72_point_of_sector(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
    ) -> Option<(crate::PointId, PointKind)> {
        let own =
            |p: &&crate::CapturePoint| p.owner_team == Some(team) && p.kind != PointKind::Victory;
        let sector = self
            .map
            .territory
            .as_ref()
            .map(|t| t.sector_at_world(x, z, self.playable_width, self.playable_height));
        match sector {
            Some(s) if s != 0 => self.points.iter().filter(own).find(|p| p.sector_id == s),
            _ => self
                .points
                .iter()
                .filter(own)
                .find(|p| dist_sq(p.x, p.z, x, z) <= 625.0),
        }
        .map(|p| (p.id, p.kind))
    }

    fn m72_step_auras(&mut self) {
        let tick = self.tick;
        let mut auras = std::mem::take(&mut self.m72.cards.auras);
        auras.retain_mut(|a| {
            a.secs -= SIM_DT;
            let Some((x, z, team)) = self
                .squads
                .get(&a.on)
                .filter(|s| s.models > 0)
                .map(|s| (s.x, s.z, s.team))
            else {
                return false;
            };
            for s in self
                .squads
                .values_mut()
                .filter(|s| s.team == team && s.models > 0 && !s.role.is_vehicle())
            {
                if dist_sq(s.x, s.z, x, z) <= MEDICAL_AURA.0 * MEDICAL_AURA.0
                    && calm_for(s, tick, 3.0)
                    && a.healed.insert(s.id)
                {
                    for hp in &mut s.model_hps {
                        *hp = (*hp + MEDICAL_AURA.2).min(s.hp_per_model).max(*hp);
                    }
                    s.current_model_hp = s.model_hps.last().copied().unwrap_or(0.0);
                }
            }
            a.secs > 0.0
        });
        self.m72.cards.auras = auras;
    }

    /// Start and end the `army:` parts each squad should hold now.
    fn m72_sync_army_parts(&mut self) {
        let standing = (0..self.players.len() as PlayerId)
            .filter(|p| self.owns_card(*p, "elite_vehicle_crews"))
            .collect::<Vec<_>>();
        let stations: Vec<(TeamId, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .filter(|d| {
                self.retail_placed
                    .get(&d.id)
                    .is_some_and(|p| p.ebp == FORWARD_STATION)
            })
            .map(|d| (d.team, d.x, d.z))
            .collect();
        // BUG-682: Command Tank, Command Panther, Commissar and Radio Net.
        let given = self.command_auras_in_force();
        let cards = &self.m72.cards;
        if stations.is_empty()
            && given.is_empty()
            && cards.running.is_empty()
            && cards.command_vehicles.is_empty()
            && cards.auras.is_empty()
            && standing.is_empty()
            && !cards.active
        {
            return;
        }
        let mut want: BTreeMap<SquadId, BTreeSet<String>> = BTreeMap::new();
        for (id, aura, i) in given {
            want.entry(id)
                .or_default()
                .insert(format!("{ARMY_PREFIX}{aura}#{i}"));
        }
        for s in self.squads.values().filter(|s| s.models > 0) {
            let mut add = |name: &str, i: usize| {
                want.entry(s.id)
                    .or_default()
                    .insert(format!("{ARMY_PREFIX}{name}#{i}"));
            };
            for c in cards.running.iter().filter(|c| c.player == s.owner) {
                for (i, p) in army_parts(&c.key).unwrap_or_default().iter().enumerate() {
                    if p.who.holds(s)
                        && (p.future || c.members.contains(&s.id))
                        && self.m72_when_holds(p.when, s)
                    {
                        add(&c.key, i);
                    }
                }
            }
            if s.role.is_vehicle()
                && stations.iter().any(|(t, x, z)| {
                    *t == s.team && dist_sq(*x, *z, s.x, s.z) <= STATION_REACH_M * STATION_REACH_M
                })
            {
                add(FORWARD_STATION, 0);
            }
            if standing.contains(&s.owner) && Who::Crews.holds(s) {
                add("elite_vehicle_crews", 0);
            }
            if let Some(v) = cards
                .command_vehicles
                .get(&s.owner)
                .and_then(|id| self.squads.get(id))
            {
                let vehicle = s.role.is_vehicle();
                let reach = if vehicle {
                    COMMAND_AURA_M.1
                } else {
                    COMMAND_AURA_M.0
                };
                if v.id == s.id {
                    add("command_vehicle", 2);
                } else if dist_sq(v.x, v.z, s.x, s.z) <= reach * reach {
                    add("command_vehicle", usize::from(vehicle));
                }
            }
            if !s.role.is_vehicle()
                && cards
                    .auras
                    .iter()
                    .filter_map(|a| self.squads.get(&a.on))
                    .any(|on| {
                        on.team == s.team
                            && dist_sq(on.x, on.z, s.x, s.z) <= MEDICAL_AURA.0 * MEDICAL_AURA.0
                    })
            {
                add("medical_supplies", usize::from(is_gun(s)));
            }
        }
        let mut stop = Vec::new();
        for (id, state) in &self.m23.squads {
            let wanted = want.get_mut(id);
            let mut held: Vec<&String> = state
                .active_buffs
                .keys()
                .filter(|k| is_army_key(k))
                .collect();
            if let Some(wanted) = wanted {
                held.retain(|k| !wanted.remove(*k));
            }
            stop.extend(held.into_iter().map(|k| (*id, k.clone())));
        }
        for (id, key) in stop {
            self.end_kit_buff(id, &key);
        }
        for (id, keys) in want {
            for key in keys {
                if let Some(p) = crate::abilities::ability_effects::part_of_key(&key) {
                    self.m72_start_part(id, &key, p);
                }
            }
        }
        self.m72.cards.active = self
            .m23
            .squads
            .values()
            .any(|s| s.active_buffs.keys().any(|k| is_army_key(k)));
    }

    fn m72_when_holds(&self, when: When, s: &Squad) -> bool {
        let near = |vehicle: bool, r: f32| {
            self.squads.values().any(|o| {
                o.id != s.id
                    && o.owner == s.owner
                    && o.models > 0
                    && o.role.is_vehicle() == vehicle
                    && dist_sq(o.x, o.z, s.x, s.z) <= r * r
            })
        };
        match when {
            When::Always => true,
            When::Calm(secs) => calm_for(s, self.tick, secs),
            When::Quiet(secs) => !s.retreating && calm_for(s, self.tick, secs),
            When::OwnGround => self.m72_own_ground(s.team, s.x, s.z),
            When::OwnGroundCalm(secs) => {
                calm_for(s, self.tick, secs) && self.m72_own_ground(s.team, s.x, s.z)
            }
            When::NearVehicle(r) => near(true, r),
            When::NearInfantry(r) => near(false, r),
        }
    }

    pub(crate) fn hash_m72_cards(&self, h: &mut u64) {
        use crate::match_play::queued_orders::mix_u64;
        let c = &self.m72.cards;
        let f = |v: f32| u64::from(v.to_bits());
        for r in &c.running {
            mix_u64(h, crate::fnv1a(r.key.as_bytes()) ^ u64::from(r.player));
            mix_u64(h, f(r.left) ^ f(r.answer_in) << 32);
            mix_u64(
                h,
                u64::from(r.fallen) ^ u64::from(r.relieved) << 32 ^ (r.members.len() as u64) << 40,
            );
        }
        for (p, s) in &c.command_vehicles {
            mix_u64(h, 0x72c0_0000_0000 ^ u64::from(*p) << 32 ^ u64::from(*s));
        }
        for (id, kind) in &c.crates {
            mix_u64(h, u64::from(*id) ^ (*kind as u64 + 1) << 40);
        }
        for a in &c.auras {
            mix_u64(h, u64::from(a.on) ^ f(a.secs) << 32);
            mix_u64(h, a.healed.len() as u64);
        }
        mix_u64(h, u64::from(c.heard));
        for (id, secs) in &c.assemblies {
            mix_u64(h, 0x72a5_0000 ^ u64::from(*id) ^ f(*secs) << 32);
        }
        for (id, secs) in &c.trucks {
            mix_u64(h, u64::from(*id) ^ f(*secs) << 32);
        }
    }
}
