//! Milestone 59: the rank 16 to 20 competitive AI.
//!
//! Ranks 16 to 20 play with exactly what a human has (same resources, income, popcap, unit
//! stats and fog of war; the controller only reads a [`PlayerObservation`] and returns
//! [`SimCommand`]s). What they add on top of rank 15 is:
//!
//! * **A strategy.** Each army has four named build orders ([`strategies_for`]). One is
//!   picked from `(strategy seed, player id, army)` ([`pick_strategy`]), so two matches
//!   against the same army do not open the same way. The ladder of rank 10 (riflemen first,
//!   then medics, weapons, the next tier and its tanks, with the bank saved for them) stays
//!   the backbone; the units that make the strategy what it is come in its order after the
//!   fourth rifle squad, one for each squad more ([`TacticalAiController::elite_pick`]), and
//!   its light vehicle in place of the army's usual one.
//!   A host that passes the match seed ([`TacticalAiController::with_strategy_seed`]) gets
//!   the pick on the first think. A host that does not (the observation carries no seed)
//!   gets riflemen first and the pick a few seconds after first contact, seeded by what the
//!   AI has seen by then ([`play_seed`]): different from match to match, identical in a
//!   replay.
//! * **Micro** ([`EliteTuning`] scales it per rank): snipers that stay behind a screen,
//!   shoot, step back and run from vehicles; grenade dodges on a human reaction time, also
//!   between two thinks; a squad on the march that turns off for better ground; raids on
//!   undefended enemy points; own MGs and AT guns turned onto the enemy they are not
//!   shooting; squads that leave an MG arc sideways and go round the gun.
//!
//! Until Milestone 85 (BUG-552) these ranks also had a macro of their own, a want list in
//! the order of the strategy, with crewed weapons, snipers and scout cars that take no
//! ground before the riflemen, and they went home early from every even fight: rank 20 won
//! 23% of its matches against rank 10 once that had learnt to use cover, medics and racks.
//!
//! Nothing here reads anything but the observation.

use poz2_map::portable_math::PortableMath;
use super::{
    TacticalAiController, TechStep, count_with_queue, fallback_toward_hq, is_anti_tank, pop_ok,
    role_unlocked_by_buildings, unit_cost,
};
use crate::ai_objectives::LightPlan;
use crate::ai_spending::own_path;
use crate::ai_tactics::{ThreatKind, angle_diff, best_dodge, kite_point};
use crate::{
    BuildingKind, BuildingTech, Faction, FactionTech, ObservedEnemy, ObservedHazard, ObservedSquad,
    PlayerObservation, PointKind, SIM_TICK_HZ, SimCommand, SimWorld, SquadRole, UnitVariant,
    dist_sq,
};

/// First rank that plays with a strategy and the micro in this module.
pub const ELITE_MIN_LEVEL: u8 = 16;

// ---------------------------------------------------------------------------------------
// Per-rank tuning.

/// What changes from rank 16 to rank 20. Every field is reaction, precision or attention;
/// none is a resource, a stat or vision.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EliteTuning {
    pub level: u8,
    /// Ticks between the think that first sees a grenade land and the dodge order.
    pub dodge_reaction_ticks: u64,
    /// The reaction time those ticks stand for, thrown grenade to dodge order (s).
    pub dodge_reaction_secs: f32,
    /// Snipers shoot from inside this distance band to their target (m).
    pub sniper_band_m: (f32, f32),
    /// Step back after a shot (m).
    pub sniper_scoot_m: f32,
    /// A vehicle or flanker this close sends the sniper home (m).
    pub sniper_flee_m: f32,
    /// Extra angle kept outside a remembered MG or AT gun arc (rad).
    pub arc_margin: f32,
    /// Squads sent to raid undefended enemy points at once.
    pub raiders: usize,
    /// Squads sent around a pinning MG at once (one per side).
    pub flankers: usize,
    /// A squad on the march turns off for ground worth this many times the ground it was
    /// sent to (BUG-552, M85).
    pub second_thoughts: f32,
    /// The opening race: how many metres closer a victory point nobody holds yet counts
    /// when a squad picks its next flag, so the first squads go for the victory points
    /// instead of the safe points behind them.
    pub vp_race_m: f32,
    /// How many of every six squads play that race (attention): the others pick their
    /// flag as rank 15 does.
    pub vp_race_share: u32,
}

impl EliteTuning {
    /// The pull of a free victory point on squad `squad_id`, in metres (0: no race).
    pub fn race_for(&self, squad_id: u32) -> f32 {
        // Squad ids 0, 3, 1, 4, 2, 5 (modulo six) join in that order, so a share of four
        // is two squads of every three consecutive ones.
        let r = squad_id % 6;
        if (r % 3) * 2 + r / 3 < self.vp_race_share {
            self.vp_race_m
        } else {
            0.0
        }
    }

    /// The tuning of `level`, or `None` below rank 16.
    pub fn for_level(level: u8) -> Option<Self> {
        if level < ELITE_MIN_LEVEL {
            return None;
        }
        let i = usize::from(level.min(20) - ELITE_MIN_LEVEL);
        Some(Self {
            level: level.min(20),
            dodge_reaction_ticks: [3, 2, 2, 1, 0][i],
            dodge_reaction_secs: [0.65, 0.54, 0.43, 0.31, 0.20][i],
            sniper_band_m: [
                (28.0, 44.0),
                (29.0, 43.0),
                (30.0, 43.0),
                (31.0, 42.0),
                (32.0, 42.0),
            ][i],
            sniper_scoot_m: [6.0, 7.0, 8.0, 9.0, 10.0][i],
            sniper_flee_m: [18.0, 19.0, 20.0, 21.0, 22.0][i],
            arc_margin: [0.15, 0.20, 0.25, 0.30, 0.35][i],
            raiders: [1, 1, 1, 2, 2][i],
            flankers: [1, 1, 2, 2, 2][i],
            second_thoughts: [4.0, 3.5, 3.0, 2.5, 2.5][i],
            vp_race_m: [0.0, 20.0, 20.0, 20.0, 25.0][i],
            vp_race_share: [0, 4, 5, 6, 6][i],
        })
    }
}

// ---------------------------------------------------------------------------------------
// Strategies.

/// Something a strategy trains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// The army's default unit of a role ([`SimCommand::Produce`]).
    Role(SquadRole),
    /// A role variant ([`SimCommand::ProduceVariant`]): the Soviet T-70.
    Variant(UnitVariant),
    /// A retail roster unit by squad blueprint stem ([`SimCommand::ProduceRetail`]).
    Retail(&'static str),
}

impl Unit {
    /// The role it fights (and is counted) as.
    pub fn role(self) -> SquadRole {
        match self {
            Self::Role(role) => role,
            Self::Variant(v) => v.role(),
            Self::Retail(sbps) => {
                crate::roster_unit(sbps).map_or(SquadRole::LineInfantry, |u| u.role)
            }
        }
    }

    /// The building that trains it for `faction`.
    pub fn building(self, faction: Faction) -> BuildingKind {
        match self {
            Self::Role(role) => SimWorld::required_building_for_role(faction, role),
            Self::Variant(v) => v.building(),
            Self::Retail(sbps) => crate::roster_unit(sbps).map_or(BuildingKind::Hq, |u| u.building),
        }
    }

    /// `(manpower, munitions, fuel)` on the build menu.
    pub fn cost(self, obs: &PlayerObservation) -> (f32, f32, f32) {
        match self {
            Self::Role(role) => unit_cost(obs, role),
            Self::Variant(UnitVariant::T70) => (260.0, 0.0, 70.0),
            Self::Retail(sbps) => crate::roster_unit(sbps)
                .map_or((0.0, 0.0, 0.0), |u| (u.manpower, u.munitions, u.fuel)),
        }
    }

    /// Whether the observing army can queue it now.
    pub fn unlocked(self, obs: &PlayerObservation) -> bool {
        let built =
            |kind: BuildingKind| kind == BuildingKind::Hq || obs.built_structures.contains(&kind);
        match self {
            Self::Role(role) => role_unlocked_by_buildings(obs, role),
            Self::Variant(v) => obs.faction == Some(v.faction()) && built(v.building()),
            Self::Retail(sbps) => crate::roster_unit(sbps).is_some_and(|u| {
                obs.faction == Some(u.faction)
                    && built(u.building)
                    && u.requires
                        .is_none_or(|tech| obs.faction_techs.contains(&tech))
                    && crate::roster_unit_building_tech(sbps)
                        .is_none_or(|t| obs.building_techs.contains(&t))
            }),
        }
    }

    pub(crate) fn command(self) -> SimCommand {
        match self {
            Self::Role(role) => SimCommand::Produce { role },
            Self::Variant(variant) => SimCommand::ProduceVariant { variant },
            Self::Retail(sbps) => SimCommand::ProduceRetail {
                sbps: sbps.to_string(),
            },
        }
    }
}

/// One step of a strategy's opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Train a unit.
    U(Unit),
    /// Raise a tier building (the HQ research that raises it for US Forces and the British).
    T(BuildingKind),
    /// Research an HQ faction tech (Wehrmacht Battle Phases, US Forces packages).
    R(FactionTech),
    /// Research a base-building upgrade (grenade packages, medics, AEC requisition...).
    B(BuildingTech),
}

/// How a strategy leans in the field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Raid squads on top of the rank's own ([`EliteTuning::raiders`]).
    pub raiders: usize,
    /// Mines and sandbags: `0` few, `2` many.
    pub fortify: u8,
    /// Multiplier on the strength a combined-arms push needs over the defence it saw
    /// (under 1: pushes earlier).
    pub push_caution: f32,
}

/// A named build order and playstyle for one army.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strategy {
    /// Stable id for logs and tests (`sov-sniper-maxim-t70`).
    pub key: &'static str,
    /// What a player would call it.
    pub name: &'static str,
    pub faction: Faction,
    /// The opening as a player would call it. Its units other than riflemen take their turn in
    /// this order on the army's own ladder ([`TacticalAiController::elite_due`]); the tiers
    /// follow the army's own path ([`TacticalAiController::elite_path`]).
    pub opening: &'static [Step],
    /// After the opening: keep at least `n` squads of each unit's role alive, first rows first.
    pub late: &'static [(Unit, u8)],
    /// Words that mark the fitting commander among the army's three (squad or ability stems).
    pub commander: &'static [&'static str],
    pub style: Style,
}

const fn u(role: SquadRole) -> Step {
    Step::U(Unit::Role(role))
}
const fn x(sbps: &'static str) -> Step {
    Step::U(Unit::Retail(sbps))
}
const fn t(kind: BuildingKind) -> Step {
    Step::T(kind)
}
const fn keep(role: SquadRole, n: u8) -> (Unit, u8) {
    (Unit::Role(role), n)
}
const T70: Step = Step::U(Unit::Variant(UnitVariant::T70));

use BuildingKind as B;
use SquadRole as R;

const STEADY: Style = Style {
    raiders: 0,
    fortify: 1,
    push_caution: 1.0,
};
const RAIDING: Style = Style {
    raiders: 1,
    fortify: 0,
    push_caution: 0.85,
};
const DUG_IN: Style = Style {
    raiders: 0,
    fortify: 2,
    push_caution: 1.15,
};

static SOVIET: [Strategy; 4] = [
    Strategy {
        key: "sov-sniper-maxim-t70",
        name: "Sniper + Maxim + T-70 Timing",
        faction: Faction::Soviet,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::Sniper),
            t(B::SupportDepot),
            u(R::MachineGun),
            u(R::LineInfantry),
            Step::B(BuildingTech::SovietGrenadePackage),
            t(B::MotorPool),
            T70,
            u(R::Sniper),
            u(R::AtGun),
            t(B::TankDepot),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::Sniper, 1),
            keep(R::MachineGun, 1),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::Sniper, 2),
            keep(R::MachineGun, 2),
            keep(R::Mortar, 1),
            keep(R::LightTank, 3),
            keep(R::TankDestroyer, 1),
            keep(R::LineInfantry, 4),
        ],
        commander: &["sniper", "t34_85", "guard"],
        style: STEADY,
    },
    Strategy {
        key: "sov-penal-scoutcar-t34",
        name: "Penal + Scout Car Aggression into T-34 Wolfpack",
        faction: Faction::Soviet,
        opening: &[
            t(B::Barracks),
            u(R::EliteInfantry),
            u(R::ScoutVehicle),
            u(R::EliteInfantry),
            u(R::LineInfantry),
            u(R::EliteInfantry),
            t(B::MotorPool),
            t(B::TankDepot),
            u(R::LightTank),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::EliteInfantry, 2),
            keep(R::LineInfantry, 2),
            keep(R::LightTank, 2),
            keep(R::EliteInfantry, 3),
            keep(R::LightTank, 4),
            keep(R::LineInfantry, 3),
            keep(R::TankDestroyer, 1),
        ],
        commander: &["t34_85", "t-34-85", "guard"],
        style: RAIDING,
    },
    Strategy {
        key: "sov-conscript-zis-su85",
        name: "Double Conscript + Mortar + ZiS-3 into SU-85 Grind",
        faction: Faction::Soviet,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::SupportDepot),
            u(R::Mortar),
            u(R::MachineGun),
            u(R::LineInfantry),
            Step::B(BuildingTech::SovietGrenadePackage),
            u(R::AtGun),
            t(B::MotorPool),
            u(R::AssaultGun),
            t(B::TankDepot),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::Mortar, 1),
            keep(R::MachineGun, 1),
            keep(R::AtGun, 1),
            keep(R::TankDestroyer, 2),
            keep(R::AtGun, 2),
            keep(R::LineInfantry, 4),
            keep(R::RocketArtillery, 1),
            keep(R::LightTank, 1),
            keep(R::Mortar, 2),
        ],
        commander: &["zis", "howitzer", "ml20", "kv"],
        style: DUG_IN,
    },
    Strategy {
        key: "sov-guards-shock-katyusha",
        name: "Guards / Shock + Katyusha Combined Arms",
        faction: Faction::Soviet,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::SupportDepot),
            u(R::MachineGun),
            Step::B(BuildingTech::SovietGrenadePackage),
            u(R::AtGun),
            t(B::MotorPool),
            t(B::TankDepot),
            u(R::RocketArtillery),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 4),
            keep(R::MachineGun, 1),
            keep(R::AtGun, 1),
            keep(R::RocketArtillery, 1),
            keep(R::LightTank, 2),
            keep(R::Mortar, 1),
            keep(R::RocketArtillery, 2),
            keep(R::LightTank, 3),
        ],
        commander: &["shock", "guard"],
        style: STEADY,
    },
];

static WEHRMACHT: [Strategy; 4] = [
    Strategy {
        key: "ost-mg42-sniper-222-p4",
        name: "MG42 + Sniper + 222 Lockdown into Panzer IV",
        faction: Faction::Wehrmacht,
        opening: &[
            t(B::Barracks),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::MachineGun),
            Step::R(FactionTech::BattlePhase1),
            u(R::Sniper),
            t(B::SupportDepot),
            u(R::ScoutVehicle),
            u(R::LineInfantry),
            Step::R(FactionTech::BattlePhase2),
            t(B::MotorPool),
            x("panzer_iv_squad_mp"),
            u(R::MachineGun),
            u(R::AtGun),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::MachineGun, 2),
            keep(R::Sniper, 1),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::Mortar, 1),
            keep(R::LightTank, 3),
            keep(R::EliteInfantry, 1),
            keep(R::TankDestroyer, 1),
        ],
        commander: &["sniper", "mg42", "tiger"],
        style: DUG_IN,
    },
    Strategy {
        key: "ost-grenadier-pak-panther",
        name: "Double Grenadier + Mortar + PaK 40 into Fast Panther",
        faction: Faction::Wehrmacht,
        opening: &[
            t(B::Barracks),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::Mortar),
            Step::R(FactionTech::BattlePhase1),
            u(R::MachineGun),
            t(B::SupportDepot),
            u(R::AtGun),
            Step::R(FactionTech::BattlePhase2),
            t(B::MotorPool),
            // BUG-454 (M79): a Panzer IV, not a StuG III G, is the first armor.
            x("panzer_iv_squad_mp"),
            Step::R(FactionTech::BattlePhase3),
            t(B::TankDepot),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::Mortar, 1),
            keep(R::MachineGun, 1),
            keep(R::AtGun, 1),
            keep(R::AssaultGun, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LineInfantry, 4),
            keep(R::EliteInfantry, 1),
            keep(R::AtGun, 2),
            keep(R::TankDestroyer, 2),
        ],
        commander: &["panther", "tiger", "stug"],
        style: STEADY,
    },
    Strategy {
        key: "ost-pgren-ostwind-brummbar",
        name: "Panzergrenadier Flank Blitz + Ostwind / Brummbar",
        faction: Faction::Wehrmacht,
        opening: &[
            t(B::Barracks),
            u(R::LineInfantry),
            u(R::LineInfantry),
            Step::R(FactionTech::BattlePhase1),
            u(R::EliteInfantry),
            u(R::MachineGun),
            u(R::EliteInfantry),
            Step::R(FactionTech::BattlePhase2),
            t(B::MotorPool),
            x("ostwind_squad_mp"),
            Step::R(FactionTech::BattlePhase3),
            t(B::TankDepot),
            x("brummbar_squad_mp"),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 2),
            keep(R::EliteInfantry, 2),
            keep(R::MachineGun, 1),
            (Unit::Retail("ostwind_squad_mp"), 1),
            (Unit::Retail("brummbar_squad_mp"), 1),
            keep(R::EliteInfantry, 3),
            (Unit::Retail("panzer_iv_squad_mp"), 2),
            (Unit::Retail("brummbar_squad_mp"), 2),
            keep(R::LineInfantry, 3),
        ],
        commander: &["assault", "stormtrooper", "tiger"],
        style: RAIDING,
    },
    Strategy {
        key: "ost-bunker-control-heavy",
        name: "Combined-Arms Bunker / Sandbag Control into Heavy Armor",
        faction: Faction::Wehrmacht,
        opening: &[
            t(B::Barracks),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::MachineGun),
            u(R::LineInfantry),
            Step::R(FactionTech::BattlePhase1),
            u(R::Pioneer),
            u(R::Mortar),
            t(B::SupportDepot),
            u(R::AtGun),
            Step::R(FactionTech::BattlePhase2),
            t(B::MotorPool),
            // BUG-454 (M79): an Ostwind screens the bunkers before any StuG.
            x("ostwind_squad_mp"),
            Step::R(FactionTech::BattlePhase3),
            t(B::TankDepot),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::MachineGun, 2),
            keep(R::Mortar, 1),
            keep(R::AtGun, 2),
            keep(R::AssaultGun, 1),
            keep(R::TankDestroyer, 2),
            (Unit::Retail("brummbar_squad_mp"), 2),
            keep(R::RocketArtillery, 1),
        ],
        commander: &["tiger", "elefant", "pak43", "bunker"],
        style: DUG_IN,
    },
];

static OKW: [Strategy; 4] = [
    Strategy {
        key: "okw-volks-kubel-luchs",
        name: "Volks + Kubel Early Cutoff into Fast Luchs",
        faction: Faction::Okw,
        opening: &[
            u(R::ScoutVehicle),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::SupportDepot),
            x("panzer_ii_luchs_squad_mp"),
            u(R::AtGun),
            t(B::Barracks),
            Step::B(BuildingTech::OkwBattlegroupMedics),
            t(B::MotorPool),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 4),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::MachineGun, 1),
            keep(R::EliteInfantry, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 3),
        ],
        commander: &["sturm", "jaeger", "panzerfusilier"],
        style: RAIDING,
    },
    Strategy {
        key: "okw-raketen-flak-jagdpanzer",
        name: "Sturmpioneer + Raketen + Flak Half-Track into Jagdpanzer IV / Panther",
        faction: Faction::Okw,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::Pioneer),
            u(R::AtGun),
            t(B::Barracks),
            x("sdkfz_251_17_flak_halftrack_squad_mp"),
            Step::B(BuildingTech::OkwBattlegroupMedics),
            u(R::LineInfantry),
            t(B::MotorPool),
            u(R::AssaultGun),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::AtGun, 1),
            keep(R::AssaultGun, 1),
            keep(R::TankDestroyer, 1),
            keep(R::MachineGun, 1),
            keep(R::Mortar, 1),
            keep(R::TankDestroyer, 2),
            keep(R::EliteInfantry, 1),
            keep(R::LineInfantry, 4),
        ],
        commander: &["jagd", "panther", "flak"],
        style: STEADY,
    },
    Strategy {
        key: "okw-obers-stuka-grind",
        name: "Obersoldaten + Walking Stuka Grind",
        faction: Faction::Okw,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::MachineGun),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::Mortar),
            Step::B(BuildingTech::OkwBattlegroupMedics),
            t(B::SupportDepot),
            u(R::RocketArtillery),
            u(R::AtGun),
            t(B::MotorPool),
            u(R::EliteInfantry),
            u(R::EliteInfantry),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::MachineGun, 1),
            keep(R::Mortar, 1),
            keep(R::AtGun, 1),
            keep(R::RocketArtillery, 1),
            keep(R::EliteInfantry, 2),
            keep(R::TankDestroyer, 1),
            keep(R::EliteInfantry, 3),
            keep(R::LightTank, 1),
        ],
        commander: &["artillery", "howitzer", "stuka", "fortif"],
        style: DUG_IN,
    },
    Strategy {
        key: "okw-volks-flank-schwerer",
        name: "Aggressive Double-Volks Flank into Schwerer Armor",
        faction: Faction::Okw,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::AtGun),
            t(B::Barracks),
            Step::B(BuildingTech::OkwBattlegroupMedics),
            t(B::MotorPool),
            u(R::LightTank),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 4),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::TankDestroyer, 1),
            keep(R::EliteInfantry, 1),
            keep(R::LightTank, 3),
            keep(R::MachineGun, 1),
        ],
        commander: &["king_tiger", "kingtiger", "tiger", "panzer"],
        style: RAIDING,
    },
];

static USF: [Strategy; 4] = [
    Strategy {
        key: "usf-rifles-lieutenant-stuart",
        name: "Riflemen + Ambulance + Lieutenant Stuart Timing",
        faction: Faction::UsForces,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            x("dodge_wc51_ambulance_squad_mp"),
            x("m5a1_stuart_squad_mp"),
            u(R::MachineGun),
            Step::R(FactionTech::UsfGrenades),
            t(B::SupportDepot),
            u(R::AtGun),
            t(B::MotorPool),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::MachineGun, 1),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::LineInfantry, 4),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 3),
        ],
        commander: &["rifle", "infantry", "ranger"],
        style: RAIDING,
    },
    Strategy {
        key: "usf-captain-at-scott-jackson",
        name: "Captain AT Gun / AA Half-Track + M8 Scott Bleed into Jackson / Sherman",
        faction: Faction::UsForces,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::SupportDepot),
            u(R::AtGun),
            x("m15a1_aa_halftrack_squad_mp"),
            Step::R(FactionTech::UsfGrenades),
            x("m1_75mm_pack_howitzer_squad_mp"),
            t(B::MotorPool),
            x("m8a1_hmc_squad_mp"),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::AtGun, 1),
            keep(R::Mortar, 1),
            keep(R::AssaultGun, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 1),
            keep(R::TankDestroyer, 2),
            keep(R::LineInfantry, 4),
            keep(R::LightTank, 2),
        ],
        commander: &["priest", "howitzer", "mechanized", "armor"],
        style: DUG_IN,
    },
    Strategy {
        key: "usf-airborne-sherman-wolfpack",
        name: "Paratrooper / Pathfinder Airborne Pressure into Sherman Wolfpack",
        faction: Faction::UsForces,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::Sniper),
            u(R::MachineGun),
            Step::R(FactionTech::UsfGrenades),
            t(B::MotorPool),
            u(R::LightTank),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::Sniper, 1),
            keep(R::MachineGun, 1),
            keep(R::LightTank, 2),
            keep(R::AtGun, 1),
            keep(R::LightTank, 4),
            keep(R::TankDestroyer, 1),
        ],
        commander: &["paratrooper", "pathfinder", "airborne"],
        style: RAIDING,
    },
    Strategy {
        key: "usf-triple-rifle-bar-blitz",
        name: "Triple-Riflemen BAR / Weapon-Rack Flank Blitz",
        faction: Faction::UsForces,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            Step::R(FactionTech::UsfGrenades),
            Step::R(FactionTech::UsfWeaponRacks),
            t(B::Barracks),
            x("m20_utility_car_squad_mp"),
            t(B::SupportDepot),
            u(R::AtGun),
            t(B::MotorPool),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 4),
            keep(R::AtGun, 1),
            keep(R::LightTank, 2),
            keep(R::MachineGun, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LineInfantry, 5),
            keep(R::LightTank, 3),
        ],
        commander: &["rifle", "infantry", "assault"],
        style: RAIDING,
    },
];

static BRITISH: [Strategy; 4] = [
    Strategy {
        key: "ukf-carrier-vickers-aec-cromwell",
        name: "Universal Carrier / Vickers Harass + Sections into Fast AEC / Cromwell",
        faction: Faction::British,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::ScoutVehicle),
            u(R::MachineGun),
            u(R::LineInfantry),
            Step::B(BuildingTech::BritishAecRequisition),
            u(R::AssaultGun),
            t(B::TankDepot),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 1),
            keep(R::LineInfantry, 3),
            keep(R::MachineGun, 1),
            keep(R::AssaultGun, 1),
            keep(R::LightTank, 2),
            keep(R::AtGun, 1),
            keep(R::LineInfantry, 4),
            keep(R::LightTank, 3),
            keep(R::TankDestroyer, 1),
        ],
        commander: &["commando", "vanguard", "mobile"],
        style: RAIDING,
    },
    Strategy {
        key: "ukf-sniper-vickers-mortar-firefly",
        name: "Sniper + Vickers + Mortar Control into Firefly / Cromwell",
        faction: Faction::British,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::MachineGun),
            u(R::Sniper),
            u(R::LineInfantry),
            Step::B(BuildingTech::BritishBolsterSquads),
            u(R::Mortar),
            t(B::TankDepot),
            u(R::TankDestroyer),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 1),
            keep(R::LineInfantry, 3),
            keep(R::Sniper, 1),
            keep(R::MachineGun, 1),
            keep(R::Mortar, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 1),
            keep(R::AtGun, 1),
            keep(R::TankDestroyer, 2),
            keep(R::LightTank, 2),
        ],
        commander: &["artillery", "sexton", "bofors", "emplacement"],
        style: DUG_IN,
    },
    Strategy {
        key: "ukf-section-sapper-6pdr-churchill",
        name: "Double Section + Sapper + 6-Pounder into Churchill Push",
        faction: Faction::British,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            Step::B(BuildingTech::BritishBolsterSquads),
            u(R::Pioneer),
            u(R::AtGun),
            u(R::MachineGun),
            t(B::TankDepot),
            Step::B(BuildingTech::BritishAnvilSpec),
            u(R::LightTank),
        ],
        late: &[
            keep(R::Pioneer, 2),
            keep(R::LineInfantry, 3),
            keep(R::AtGun, 1),
            keep(R::MachineGun, 1),
            keep(R::LightTank, 2),
            keep(R::LineInfantry, 4),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 3),
        ],
        commander: &["churchill", "crocodile", "avre", "engineer"],
        style: STEADY,
    },
    Strategy {
        key: "ukf-pyrotechnics-artillery-heavy",
        name: "Pyrotechnics + Artillery Flare Bleed into Heavy Armor",
        faction: Faction::British,
        opening: &[
            u(R::LineInfantry),
            u(R::LineInfantry),
            t(B::Barracks),
            u(R::ScoutVehicle),
            u(R::LineInfantry),
            u(R::Mortar),
            u(R::MachineGun),
            Step::B(BuildingTech::BritishMillsBomb),
            t(B::TankDepot),
            u(R::RocketArtillery),
            u(R::TankDestroyer),
        ],
        late: &[
            keep(R::Pioneer, 1),
            keep(R::LineInfantry, 3),
            keep(R::Mortar, 1),
            keep(R::MachineGun, 1),
            keep(R::RocketArtillery, 1),
            keep(R::TankDestroyer, 1),
            keep(R::LightTank, 1),
            keep(R::AtGun, 1),
            keep(R::LightTank, 3),
            keep(R::LineInfantry, 4),
        ],
        commander: &["artillery", "sexton", "flare", "churchill"],
        style: DUG_IN,
    },
];

/// The four strategies an army picks from.
pub fn strategies_for(faction: Faction) -> &'static [Strategy] {
    match faction {
        Faction::Soviet => &SOVIET,
        Faction::Wehrmacht => &WEHRMACHT,
        Faction::Okw => &OKW,
        Faction::UsForces => &USF,
        Faction::British => &BRITISH,
    }
}

fn faction_code(faction: Faction) -> u64 {
    match faction {
        Faction::Soviet => 1,
        Faction::Wehrmacht => 2,
        Faction::Okw => 3,
        Faction::UsForces => 4,
        Faction::British => 5,
    }
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The strategy `(seed, player, army)` plays: a pure function, so a replay or a lockstep
/// peer picks the same one.
pub fn pick_strategy(seed: u64, player_id: u8, faction: Faction) -> &'static Strategy {
    let list = strategies_for(faction);
    let h = mix(mix(seed) ^ mix(u64::from(player_id) << 8 | faction_code(faction)));
    &list[(h % list.len() as u64) as usize]
}

/// The seed an AI that was given none plays with: a fingerprint of what every player sees
/// at the start (the map, its points and the own start position), so the pick is still
/// deterministic and still differs by map and seat.
pub fn observation_seed(obs: &PlayerObservation) -> u64 {
    let mut h = 0x4d35_395f_454c_4954u64; // "M59_ELIT"
    let mut feed = |v: u64| h = mix(h ^ v);
    feed(u64::from(obs.map_half_extent.0.to_bits()));
    feed(u64::from(obs.map_half_extent.1.to_bits()));
    feed(u64::from(obs.hq.0.to_bits()));
    feed(u64::from(obs.hq.1.to_bits()));
    feed(obs.points.len() as u64);
    for p in &obs.points {
        feed(u64::from(p.id) << 32 | u64::from(p.x.to_bits()));
        feed(u64::from(p.z.to_bits()));
    }
    h
}

/// Latest tick an AI without a host seed waits for first contact before it commits.
pub const PRELUDE_MAX_SECS: f32 = 150.0;
/// Seconds between the first shots at the AI's squads and the commitment (the dice rolled
/// by then make the match its own).
pub const PRELUDE_CONTACT_SECS: f32 = 3.0;
/// Seconds between the first enemy sighting and the commitment when no shot has landed.
pub const PRELUDE_SIGHTING_SECS: f32 = 20.0;

/// The seed an AI without a host seed commits with: [`observation_seed`] mixed with what
/// this match alone has shown it by now (its own squads' places and wounds, the enemies in
/// sight, its bank). Two matches on one map differ here from first contact on; a replay of
/// one match does not.
pub fn play_seed(obs: &PlayerObservation) -> u64 {
    let mut h = observation_seed(obs);
    let mut feed = |v: u64| h = mix(h ^ v);
    let cell = |v: f32| (v * 2.0).round() as i64 as u64;
    feed(obs.tick);
    feed(u64::from(obs.resources.manpower.to_bits()));
    let mut own: Vec<&ObservedSquad> = obs.own_squads.iter().collect();
    own.sort_by_key(|s| s.id);
    for s in own {
        feed(u64::from(s.id) << 32 | u64::from(s.models) << 8 | u64::from(s.in_combat));
        feed(cell(s.x) << 32 ^ cell(s.z));
        feed(u64::from(s.hp_ratio.to_bits()) << 32 | u64::from(s.suppression.to_bits()));
    }
    let mut foes: Vec<&ObservedEnemy> = obs.enemies.iter().collect();
    foes.sort_by_key(|f| f.squad_id);
    for f in foes {
        feed(
            u64::from(f.squad_id) << 32
                | u64::from(f.models) << 16
                | f.ticks_since_seen.min(0xffff),
        );
        feed(cell(f.x) << 32 ^ cell(f.z));
    }
    h
}

// ---------------------------------------------------------------------------------------
// The rank 16-20 state one controller keeps.

/// What a sniper is doing between two thinks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SniperPhase {
    /// Walking to (or waiting at) a firing spot.
    Stalk,
    /// At the firing spot since this tick.
    Aim(u64),
    /// Stepped back after a shot until this tick.
    Scoot(u64),
}

/// Tanks, tank destroyers and assault guns.
const ARMOR: [SquadRole; 3] = [R::LightTank, R::AssaultGun, R::TankDestroyer];
/// Rifle squads an army of any strategy fields before the first unit that is the strategy's
/// own. With three of them rank 16 won 54% of 600 matches against rank 15, with four 57%.
const RIFLEMEN_FIRST: usize = 4;
/// A vehicle that costs this much fuel is saved for as the army's light vehicle.
const LIGHT_FUEL: f32 = 25.0;
/// The bank is saved for a unit of the opening when it lacks no more than this (MP) ...
const OWN_UNIT_SHORT_MP: f32 = 160.0;
/// ... and for no longer than this.
const OWN_UNIT_SAVING_SECS: f32 = 45.0;

/// Everything rank 16-20 remembers between thinks. All of it comes from observations.
#[derive(Debug, Clone)]
pub struct EliteBrain {
    pub tuning: EliteTuning,
    /// Seed given by the host ([`TacticalAiController::set_strategy_seed`]).
    pub seed: Option<u64>,
    pub strategy: Option<&'static Strategy>,
    /// Squads per role at the first think (the starting engineers).
    base: Vec<(SquadRole, usize)>,
    /// Most squads of a role fielded or queued at once so far.
    high: Vec<(SquadRole, usize)>,
    /// Hazards in sight: `(x key, z key, first tick seen)`.
    hazards: Vec<(i32, i32, u64)>,
    /// A dodge that falls due between two thinks.
    pub(super) reflex_at: Option<u64>,
    /// Squads already running from a hazard: `(squad, x key, z key)`.
    dodging: Vec<(u32, i32, i32)>,
    snipers: Vec<(u32, SniperPhase)>,
    /// Last order of a kind per squad, for cooldowns: `(squad, kind, tick)`.
    stamps: Vec<(u32, u8, u64)>,
    /// No host seed: the tick the first shot landed on an own squad, and the tick of the
    /// first enemy sighting; the commitment is counted from these.
    contact_tick: Option<u64>,
    sighting_tick: Option<u64>,
    /// Raid squads and the point each goes for.
    pub(super) raids: Vec<(u32, u32)>,
    /// Team weapons ordered to face a way: `(squad, yaw)`.
    refaced: Vec<(u32, f32)>,
    /// Since when the bank is saved for a unit of the strategy's opening, and what it costs.
    saving: Option<(u64, f32)>,
}

impl EliteBrain {
    pub fn new(tuning: EliteTuning, seed: Option<u64>) -> Self {
        Self {
            tuning,
            seed,
            strategy: None,
            base: Vec::new(),
            high: Vec::new(),
            contact_tick: None,
            sighting_tick: None,
            hazards: Vec::new(),
            reflex_at: None,
            dodging: Vec::new(),
            snipers: Vec::new(),
            stamps: Vec::new(),
            raids: Vec::new(),
            refaced: Vec::new(),
            saving: None,
        }
    }

    fn high(&self, role: SquadRole) -> usize {
        self.high.iter().find(|h| h.0 == role).map_or(0, |h| h.1)
    }

    fn base(&self, role: SquadRole) -> usize {
        self.base.iter().find(|h| h.0 == role).map_or(0, |h| h.1)
    }

    /// Whether `squad` got no order of `kind` in the last `gap` ticks.
    fn ready(&self, squad: u32, kind: u8, tick: u64, gap: u64) -> bool {
        !self
            .stamps
            .iter()
            .any(|s| s.0 == squad && s.1 == kind && tick.saturating_sub(s.2) < gap)
    }

    fn stamp(&mut self, squad: u32, kind: u8, tick: u64) {
        match self.stamps.iter_mut().find(|s| s.0 == squad && s.1 == kind) {
            Some(s) => s.2 = tick,
            None => self.stamps.push((squad, kind, tick)),
        }
    }
}

const STAMP_REFACE: u8 = 1;
const STAMP_ARC_EXIT: u8 = 2;
const STAMP_FLANK: u8 = 3;
const STAMP_SNIPER: u8 = 4;
const STAMP_RAID: u8 = 5;

pub(super) const ALL_ROLES: [SquadRole; 13] = [
    R::Pioneer,
    R::LineInfantry,
    R::EliteInfantry,
    R::Sniper,
    R::ScoutVehicle,
    R::MachineGun,
    R::AtGun,
    R::Mortar,
    R::Halftrack,
    R::AssaultGun,
    R::LightTank,
    R::TankDestroyer,
    R::RocketArtillery,
];

fn ticks(secs: f32) -> u64 {
    (secs * SIM_TICK_HZ as f32).round() as u64
}

fn hazard_key(h: &ObservedHazard) -> (i32, i32) {
    ((h.x * 4.0).round() as i32, (h.z * 4.0).round() as i32)
}

fn fresh(e: &ObservedEnemy, max_age: u64) -> bool {
    e.ticks_since_seen <= max_age
}

fn nearest(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    radius: f32,
    max_age: u64,
    pred: impl Fn(&ObservedEnemy) -> bool,
) -> Option<&ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| fresh(e, max_age) && pred(e) && dist_sq(x, z, e.x, e.z) <= radius * radius)
        .min_by(|a, b| {
            dist_sq(x, z, a.x, a.z)
                .total_cmp(&dist_sq(x, z, b.x, b.z))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

fn dist(ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    dist_sq(ax, az, bx, bz).sqrt()
}

/// Clamp a point inside the playable map with a margin.
fn inside(obs: &PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    obs.kept_on_map((x, z), 6.0)
}

// ---------------------------------------------------------------------------------------
// Strategy pick, and what a strategy adds to the ladder.

impl TacticalAiController {
    /// The rank 16-20 strategy this AI plays (`None` below rank 16 or before its first
    /// think, when the army is not known yet).
    pub fn strategy(&self) -> Option<&'static Strategy> {
        self.elite.as_ref().and_then(|e| e.strategy)
    }

    /// Name of the strategy this AI plays, for logs and the HUD.
    pub fn strategy_name(&self) -> Option<&'static str> {
        self.strategy().map(|s| s.name)
    }

    /// Seed the strategy pick (builder form). Hosts pass the match seed, so the same army
    /// opens differently from match to match and identically in a replay of one match.
    pub fn with_strategy_seed(mut self, seed: u64) -> Self {
        self.set_strategy_seed(seed);
        self
    }

    /// Seed the strategy pick. Without a seed the AI uses [`observation_seed`].
    pub fn set_strategy_seed(&mut self, seed: u64) {
        self.strategy_seed = Some(seed);
        if let Some(e) = self.elite.as_mut() {
            e.seed = Some(seed);
            e.strategy = None;
        }
    }

    /// The rank 16-20 tuning in force (`None` below rank 16).
    pub fn elite_tuning(&self) -> Option<EliteTuning> {
        self.elite.as_ref().map(|e| e.tuning)
    }

    /// `(mines, garrisoned houses)` the AI keeps at once: two of each, plus one per fortify
    /// step of its strategy's style (rank 15 keeps three and three). Mines cost the munitions
    /// squad weapons are bought with, so no rank lays more than four.
    pub(super) fn elite_field_caps(&self) -> Option<(usize, usize)> {
        let e = self.elite.as_ref()?;
        let fortify = usize::from(e.strategy.map_or(1, |s| s.style.fortify));
        Some((2 + fortify, 2 + fortify))
    }

    /// Whether the generic side-tech rule may research `tech` at rank 16+: not the rival of a
    /// research the strategy plans, and not a requisition the strategy never uses.
    pub(super) fn elite_side_tech_ok(&self, tech: BuildingTech) -> bool {
        let Some(strategy) = self.strategy() else {
            return true;
        };
        let planned = |t: BuildingTech| strategy.opening.contains(&Step::B(t));
        if tech.exclusive_with().is_some_and(planned) {
            return false;
        }
        match tech {
            BuildingTech::BritishAecRequisition | BuildingTech::BritishBoforsRequisition => {
                planned(tech)
            }
            _ => true,
        }
    }

    /// The raids under way, as `(squad, point)` pairs (for logs, the HUD and tests).
    pub fn elite_raid_list(&self) -> Vec<(u32, u32)> {
        self.elite
            .as_ref()
            .map(|e| e.raids.clone())
            .unwrap_or_default()
    }

    /// How much more than the defenders a push must bring, relative to rank 15 (1.0).
    pub(super) fn elite_push_caution(&self) -> f32 {
        self.strategy().map_or(1.0, |s| s.style.push_caution)
    }

    /// Pick the strategy. With a host seed ([`Self::with_strategy_seed`]): on the first think,
    /// a pure function of seed, seat and army. Without one: the AI opens with rifle squads
    /// (every strategy wants them) and commits three seconds after the first shots land on
    /// it, twenty seconds after its first enemy sighting, or at [`PRELUDE_MAX_SECS`],
    /// whichever comes first, seeded by what the match has shown it ([`play_seed`]). The
    /// same seat on the same map then does not play the same strategy every match.
    pub(super) fn elite_begin(&mut self, obs: &PlayerObservation) {
        let faction = self.obs_faction(obs);
        let label = self.label.clone();
        let asked = self.m86.strategy;
        let Some(e) = self.elite.as_mut() else {
            return;
        };
        if e.strategy.is_some_and(|s| s.faction == faction) {
            return;
        }
        if e.base.is_empty() || e.strategy.is_some() {
            // First think (or the army changed under the controller): what it starts with.
            e.base = ALL_ROLES
                .iter()
                .map(|&r| (r, obs.own_squads.iter().filter(|s| s.role == r).count()))
                .collect();
            e.high = e.base.clone();
            e.strategy = None;
        }
        let seed = match e.seed {
            Some(seed) => seed,
            None => {
                let seen = obs.enemies.iter().any(|f| f.ticks_since_seen == 0);
                let shot = obs
                    .own_squads
                    .iter()
                    .any(|s| s.hp_ratio < 0.999 || s.suppression > 0.0);
                if seen && e.sighting_tick.is_none() {
                    e.sighting_tick = Some(obs.tick);
                }
                if shot && e.contact_tick.is_none() {
                    e.contact_tick = Some(obs.tick);
                }
                let due = e
                    .contact_tick
                    .is_some_and(|t| obs.tick >= t + ticks(PRELUDE_CONTACT_SECS))
                    || e.sighting_tick
                        .is_some_and(|t| obs.tick >= t + ticks(PRELUDE_SIGHTING_SECS))
                    || obs.tick >= ticks(PRELUDE_MAX_SECS);
                if !due {
                    return;
                }
                play_seed(obs)
            }
        };
        let strategy = asked
            .and_then(|key| strategies_for(faction).iter().find(|s| s.key == key))
            .or_else(|| {
                let by_mode = self.m86.has(crate::ai_ladder::Rule::ModeStrategy);
                let fresh = self.m86.has(crate::ai_ladder::Rule::FreshBooks);
                by_mode
                    .then(|| crate::ai_meta::strategy(obs, faction, seed, fresh))
                    .flatten()
            })
            .unwrap_or_else(|| pick_strategy(seed, obs.player_id, faction));
        e.strategy = Some(strategy);
        if std::env::var_os("POZ2_AI_LOG").is_some() {
            eprintln!(
                "[ai] {label} P{} {faction:?} strategy: {} ({}) seed {seed:#x} at {:.0} s",
                obs.player_id,
                strategy.name,
                strategy.key,
                obs.tick as f32 / SIM_TICK_HZ as f32
            );
        }
    }

    /// Track the most squads of each role fielded at once.
    pub(super) fn elite_census(&mut self, obs: &PlayerObservation) {
        let Some(e) = self.elite.as_mut() else {
            return;
        };
        for &role in &ALL_ROLES {
            let n = count_with_queue(obs, role);
            match e.high.iter_mut().find(|h| h.0 == role) {
                Some(h) => h.1 = h.1.max(n),
                None => e.high.push((role, n)),
            }
        }
    }

    /// The army's own tech path with the early buildings of the strategy's opening in the
    /// opening's order: the US Captain before the Lieutenant for his pack howitzer. (The
    /// Wehrmacht's tiers hang on its Battle Phases. The Oberkommando West keeps its own path,
    /// BUG-609, unless the strategy's light vehicle comes out of the Battlegroup headquarters.)
    ///
    /// A building only the strategy needs, the Soviet Barracks for a sniper, Penals or a scout
    /// car, is raised once [`RIFLEMEN_FIRST`] squads stand. Raised in the first minutes it and
    /// its first unit cost two rifle squads, and those two strategies won 21 of 80 matches
    /// against rank 15; raised then, 41.
    pub(crate) fn elite_path(
        &self,
        obs: &PlayerObservation,
        faction: Faction,
    ) -> Option<Vec<TechStep>> {
        let strategy = self.strategy()?;
        let lean = (self.m86.has(crate::ai_ladder::Rule::LeanTech))
            .then(|| crate::ai_spending::lean_path(faction))
            .flatten();
        if lean.is_none()
            && let Some(path) = self.okw_guns_first(faction)
        {
            return Some(path);
        }
        let path = lean.unwrap_or_else(|| own_path(faction));
        let own_order = match faction {
            Faction::Wehrmacht | Faction::British => true,
            Faction::Okw => self
                .elite_light(obs)
                .is_none_or(|l| l.building != B::Barracks),
            _ => false,
        };
        if own_order {
            return Some(path);
        }
        let opening = strategy.opening.iter().filter_map(|s| match s {
            Step::T(kind @ (B::Barracks | B::SupportDepot)) => Some(TechStep::Build(*kind)),
            _ => None,
        });
        let (mut own, extra): (Vec<TechStep>, Vec<TechStep>) =
            opening.partition(|step| path.contains(step));
        for step in path {
            if !own.contains(&step) {
                own.push(step);
            }
        }
        if !extra.is_empty() && self.elite_line(obs) >= RIFLEMEN_FIRST {
            own.splice(1..1, extra);
        }
        Some(own)
    }

    /// BUG-625 (M86): the first truck of the Oberkommando West goes for the Battlegroup
    /// headquarters after all, for the infantry guns, not only for the medics BUG-609 weighed
    /// it by.
    pub(super) fn okw_guns_first(&self, faction: Faction) -> Option<Vec<TechStep>> {
        let rule = self.m86.has(crate::ai_ladder::Rule::ModeStrategy);
        (faction == Faction::Okw && rule).then(|| crate::ai::tech_path(faction))
    }

    /// The light vehicle the strategy goes for in place of the army's usual one.
    pub(crate) fn elite_light(&self, obs: &PlayerObservation) -> Option<LightPlan> {
        let strategy = self.strategy()?;
        strategy.opening.iter().find_map(|step| {
            let Step::U(unit) = *step else { return None };
            let light = matches!(unit.role(), R::ScoutVehicle | R::Halftrack)
                || unit == Unit::Variant(UnitVariant::T70)
                || (strategy.faction == Faction::British && unit.role() == R::AssaultGun);
            let (mp, _, fuel) = unit.cost(obs);
            (light && fuel >= LIGHT_FUEL).then(|| LightPlan {
                order: unit.command(),
                building: unit.building(strategy.faction),
                tech: match unit {
                    Unit::Role(role) => {
                        SimWorld::required_building_tech_for_role(strategy.faction, role)
                    }
                    Unit::Variant(_) => None,
                    Unit::Retail(sbps) => crate::roster_unit_building_tech(sbps),
                },
                mp,
                fuel,
                line: crate::ai_vehicle_tactics::LINE_BEFORE_LIGHT,
            })
        })
    }

    /// Squads that hold the line: riflemen, Penals, Panzergrenadiers, Obersoldaten. (The US
    /// "elite infantry" are its officers.)
    fn elite_line(&self, obs: &PlayerObservation) -> usize {
        let elite = match self.obs_faction(obs) {
            // Milestone 86: they fight like riflemen and come with the tiers. Not counted, the
            // army never had the squads its mortars and machine guns waited for.
            Faction::UsForces if !self.m86.has(crate::ai_ladder::Rule::Officers) => 0,
            _ => count_with_queue(obs, R::EliteInfantry),
        };
        count_with_queue(obs, R::LineInfantry) + elite
    }

    /// The unit of the strategy's opening whose turn has come: the first that was not fielded
    /// yet and can be, once [`RIFLEMEN_FIRST`] squads stand, and one for each squad more.
    /// Tanks come from [`Self::elite_pick`], light vehicles from [`AiM85::light_vehicle`],
    /// and an anti-tank gun waits for something to shoot at.
    pub(super) fn elite_due(&self, obs: &PlayerObservation) -> Option<Unit> {
        let strategy = self.strategy()?;
        let e = self.elite.as_ref()?;
        let line = self.elite_line(obs);
        let no_carrier = self.m86.has(crate::ai_ladder::Rule::EarlyCarrier)
            && crate::ai_meta::no_carrier(obs, strategy.faction);
        let mut fielded = 0usize;
        let mut seen: Vec<SquadRole> = Vec::new();
        for step in strategy.opening {
            let Step::U(unit) = *step else { continue };
            let role = unit.role();
            if role == R::LineInfantry {
                continue;
            }
            seen.push(role);
            let mut n = seen.iter().filter(|r| **r == role).count();
            // The early 81 mm mortar of BUG-624 is not the Captain's pack howitzer.
            if self.m86.has(crate::ai_ladder::Rule::ModeStrategy)
                && matches!(unit, Unit::Retail(s) if s == "m1_75mm_pack_howitzer_squad_mp")
            {
                n += 1;
            }
            if e.high(role).saturating_sub(e.base(role)) >= n {
                // Every army has a machine gun early.
                fielded += usize::from(!matches!(role, R::MachineGun | R::EliteInfantry));
                continue;
            }
            if ARMOR.contains(&role)
                || role == R::AtGun
                || role == R::ScoutVehicle && no_carrier
                || unit.cost(obs).2 >= LIGHT_FUEL
                || !unit.unlocked(obs)
                || !pop_ok(obs, role)
            {
                continue;
            }
            return (line >= RIFLEMEN_FIRST + fielded).then_some(unit);
        }
        None
    }

    /// The strategy's own armor that can be built now: that of its opening, then of its late
    /// army.
    fn elite_armor(&self, obs: &PlayerObservation) -> Option<Unit> {
        let strategy = self.strategy()?;
        let e = self.elite.as_ref()?;
        let mut seen: Vec<SquadRole> = Vec::new();
        for step in strategy.opening {
            let Step::U(unit) = *step else { continue };
            let role = unit.role();
            if !ARMOR.contains(&role) {
                continue;
            }
            seen.push(role);
            let n = seen.iter().filter(|r| **r == role).count();
            if e.high(role).saturating_sub(e.base(role)) < n && unit.unlocked(obs) {
                return Some(unit);
            }
        }
        self.elite_late(obs, |role| ARMOR.contains(&role))
    }

    /// The first unit of the strategy's late army the army is short of.
    fn elite_late(
        &self,
        obs: &PlayerObservation,
        kind: impl Fn(SquadRole) -> bool,
    ) -> Option<Unit> {
        self.strategy()?
            .late
            .iter()
            .filter(|(unit, _)| kind(unit.role()))
            .find(|(unit, n)| {
                count_with_queue(obs, unit.role()) < usize::from(*n)
                    && unit.unlocked(obs)
                    && pop_ok(obs, unit.role())
            })
            .map(|l| l.0)
    }

    /// What the army buys next: the backbone's pick, or the strategy's own unit.
    ///
    /// The units of the opening take their turn between the rifle squads ([`Self::elite_due`]),
    /// and the bank is saved for them for a while; those of the late army come from what is
    /// left over. (Where they only came from what was left over, too, two of the Wehrmacht's
    /// strategies played the same match, and the two Soviet ones that raise the Barracks never
    /// trained the sniper and the Penals it was raised for: they won 5 of 20 matches against
    /// rank 15.)
    pub(super) fn elite_pick(
        &mut self,
        obs: &PlayerObservation,
        pick: Option<SquadRole>,
        goal: (f32, f32, f32),
        held: bool,
    ) -> Option<SimCommand> {
        let count = |role: SquadRole| count_with_queue(obs, role);
        let line = count(R::LineInfantry);
        let produce = |role: SquadRole| SimCommand::Produce { role };
        let r = &obs.resources;
        let pays = |unit: Unit| {
            let (mp, mun, fuel) = unit.cost(obs);
            r.manpower >= mp + 20.0 && r.munitions >= mun && r.fuel >= fuel
        };
        if pick == Some(R::TankDestroyer) && self.m86.saves_for_heavy(obs) {
            return None;
        }
        if let Some(p) = pick.filter(|p| ARMOR.contains(p)) {
            return Some(
                self.elite_armor(obs)
                    .filter(|u| pays(*u))
                    .map_or(produce(p), Unit::command),
            );
        }
        let first = match pick {
            Some(R::LineInfantry) => line < 2,
            Some(R::Pioneer) => count(R::Pioneer) < 1,
            Some(R::MachineGun) => count(R::MachineGun) < 1,
            Some(R::AtGun) => true,
            _ => false,
        };
        if !held
            && !first
            && let Some(unit) = self.elite_due(obs)
        {
            if pays(unit) {
                return Some(unit.command());
            }
            let (mp, mun, fuel) = unit.cost(obs);
            let short = mp + 20.0 - r.manpower;
            if short <= OWN_UNIT_SHORT_MP
                && r.munitions >= mun
                && r.fuel >= fuel
                && let Some(e) = self.elite.as_mut()
            {
                let since = e.saving.map_or(obs.tick, |s| s.0);
                if obs.tick.saturating_sub(since) <= ticks(OWN_UNIT_SAVING_SECS) {
                    e.saving = Some((since, mp));
                    return None;
                }
            }
        }
        if let Some(e) = self.elite.as_mut() {
            e.saving = None;
        }
        let core = |role: SquadRole| matches!(role, R::LineInfantry | R::Pioneer);
        let late = (line >= 4)
            .then(|| self.elite_late(obs, |role| !core(role) && !ARMOR.contains(&role)))
            .flatten()
            .filter(|unit| {
                // The goal stays whole.
                let (mp, mun, fuel) = unit.cost(obs);
                pays(*unit)
                    && !held
                    && r.manpower >= mp + goal.0 + 50.0
                    && (mun <= 0.0 || r.munitions >= mun + goal.1)
                    && (fuel <= 0.0 || r.fuel >= fuel + goal.2)
            });
        match (pick, late) {
            (Some(R::LineInfantry) | None, Some(unit)) => Some(unit.command()),
            _ => pick.map(produce),
        }
    }

    /// Manpower [`Self::elite_pick`] just set aside for a unit of the opening: no research
    /// and no call-in takes it.
    pub(super) fn elite_saving(&self) -> f32 {
        self.elite
            .as_ref()
            .and_then(|e| e.saving)
            .map_or(0.0, |s| s.1)
    }

    /// The commander among the army's three that fits the strategy (most keyword hits in
    /// its doctrine), or `None` to leave the pick to the default rule.
    pub(super) fn elite_commander(&self, faction: Faction) -> Option<u32> {
        let strategy = self.strategy()?;
        let score = |id: u32| -> usize {
            let Some(row) = crate::RetailCommander::by_server_id(id) else {
                return 0;
            };
            let name = row.name.to_ascii_lowercase();
            row.doctrine()
                .iter()
                .map(|d| {
                    let blob = format!(
                        "{} {} {} {} {name}",
                        d.name.to_ascii_lowercase(),
                        d.squads.join(" "),
                        d.abilities.join(" "),
                        d.upgrade
                    );
                    strategy
                        .commander
                        .iter()
                        .enumerate()
                        .filter(|(_, k)| blob.contains(*k))
                        .map(|(i, _)| strategy.commander.len() - i)
                        .sum::<usize>()
                })
                .sum()
        };
        faction
            .default_retail_commanders()
            .into_iter()
            .map(|id| (score(id), id))
            .filter(|(s, _)| *s > 0)
            .max_by_key(|&(s, id)| (s, std::cmp::Reverse(id)))
            .map(|(_, id)| id)
    }
}

// ---------------------------------------------------------------------------------------
// Micro.

/// The shortest step out of every blast in sight, trying `dirs` directions. A step toward
/// the enemy costs extra.
pub fn dodge_exit(obs: &PlayerObservation, sq: &ObservedSquad, dirs: usize) -> Option<(f32, f32)> {
    let hazards = &obs.incoming_hazards;
    let clear = |x: f32, z: f32| {
        hazards
            .iter()
            .all(|h| dist_sq(x, z, h.x, h.z) > (h.radius + 2.0).powi(2))
    };
    let foe = nearest(obs, sq.x, sq.z, 45.0, 16, |_| true);
    let mut best: Option<(f32, f32, f32)> = None;
    for k in 0..dirs.max(4) {
        let a = k as f32 * std::f32::consts::TAU / dirs.max(4) as f32;
        let (dx, dz) = (a.psin(), a.pcos());
        for step in [4.0f32, 6.0, 8.0, 10.0, 13.0, 16.0] {
            let (x, z) = (sq.x + dx * step, sq.z + dz * step);
            if inside(obs, x, z) != (x, z) {
                break;
            }
            if !clear(x, z) {
                continue;
            }
            let mut cost = step;
            if let Some(f) = foe {
                let closer = dist(sq.x, sq.z, f.x, f.z) - dist(x, z, f.x, f.z);
                if closer > 0.0 {
                    cost += closer * 0.8;
                }
            }
            if best.is_none_or(|b| cost < b.2 - 1e-4) {
                best = Some((x, z, cost));
            }
            break;
        }
    }
    best.map(|b| (b.0, b.1))
}

/// The enemy a sniper shoots first: weapon crews and snipers, then small elite squads,
/// then the nearest infantry. Only squads in sight now.
fn sniper_target<'a>(obs: &'a PlayerObservation, sq: &ObservedSquad) -> Option<&'a ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| {
            fresh(e, 16) && !e.role.is_vehicle() && dist_sq(sq.x, sq.z, e.x, e.z) <= 70.0 * 70.0
        })
        .max_by(|a, b| {
            let key = |e: &ObservedEnemy| {
                let class = match e.role {
                    SquadRole::MachineGun
                    | SquadRole::Mortar
                    | SquadRole::AtGun
                    | SquadRole::Sniper => 3.0,
                    SquadRole::EliteInfantry if e.models <= 4 => 2.0,
                    _ => 1.0,
                };
                let housed = if e.garrisoned { 30.0 } else { 0.0 };
                class * 22.0 - dist(sq.x, sq.z, e.x, e.z) - housed
            };
            key(a).total_cmp(&key(b)).then(b.squad_id.cmp(&a.squad_id))
        })
}

/// The own foot squad that screens a sniper against `(tx, tz)`: the fighting squad nearest
/// the target.
fn sniper_screen(obs: &PlayerObservation, sniper: u32, tx: f32, tz: f32) -> Option<&ObservedSquad> {
    obs.own_squads
        .iter()
        .filter(|s| {
            s.id != sniper
                && !s.retreating
                && s.models > 0
                && matches!(
                    s.role,
                    SquadRole::LineInfantry
                        | SquadRole::EliteInfantry
                        | SquadRole::Pioneer
                        | SquadRole::MachineGun
                )
        })
        .min_by(|a, b| {
            dist_sq(a.x, a.z, tx, tz)
                .total_cmp(&dist_sq(b.x, b.z, tx, tz))
                .then(a.id.cmp(&b.id))
        })
}

impl TacticalAiController {
    /// Whether a dodge falls due at `tick`, between two regular thinks.
    pub(super) fn elite_reflex_due(&self, tick: u64) -> bool {
        self.elite
            .as_ref()
            .and_then(|e| e.reflex_at)
            .is_some_and(|at| tick >= at)
    }

    /// Rank 16+: step out of grenades, satchels and shells, a reaction time after the think
    /// that first saw them ([`EliteTuning::dodge_reaction_ticks`]). Squads already stepping
    /// out are left alone until the blast is over. Vehicles move for satchels only.
    pub(super) fn elite_dodge(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        let Some(mut e) = self.elite.take() else {
            return;
        };
        self.elite_step_out(&mut e, obs, cmds, handled);
        self.elite = Some(e);
    }

    fn elite_step_out(
        &self,
        e: &mut EliteBrain,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        let tick = obs.tick;
        let live: Vec<(i32, i32)> = obs.incoming_hazards.iter().map(hazard_key).collect();
        e.hazards.retain(|h| live.contains(&(h.0, h.1)));
        e.dodging.retain(|d| live.contains(&(d.1, d.2)));
        for key in &live {
            if !e.hazards.iter().any(|h| (h.0, h.1) == *key) {
                e.hazards.push((key.0, key.1, tick));
            }
        }
        e.reflex_at = None;
        if live.is_empty() {
            return;
        }
        let react = e.tuning.dodge_reaction_ticks;
        let dirs = [6usize, 8, 8, 12, 16][usize::from(e.tuning.level - ELITE_MIN_LEVEL)];
        let mut due: Vec<&ObservedHazard> = Vec::new();
        for hz in &obs.incoming_hazards {
            let key = hazard_key(hz);
            let first = e
                .hazards
                .iter()
                .find(|h| (h.0, h.1) == key)
                .map_or(tick, |h| h.2);
            if tick >= first + react {
                due.push(hz);
            } else {
                let at = first + react;
                e.reflex_at = Some(e.reflex_at.map_or(at, |r| r.min(at)));
            }
        }
        let mut squads: Vec<&ObservedSquad> = obs.own_squads.iter().collect();
        squads.sort_by_key(|s| s.id);
        for sq in squads {
            if sq.garrisoned || sq.retreating || handled.contains(&sq.id) {
                continue;
            }
            if e.dodging.iter().any(|d| d.0 == sq.id) {
                handled.push(sq.id);
                continue;
            }
            let vehicle = sq.role.is_vehicle();
            let set_up = crate::ai_infantry_contact::set_up(obs, sq.id);
            let inside_blast: Vec<(i32, i32)> = due
                .iter()
                .filter(|h| !(vehicle || set_up) || h.satchel)
                .filter(|h| {
                    h.secs_left >= 0.1 && dist_sq(sq.x, sq.z, h.x, h.z) <= (h.radius + 1.5).powi(2)
                })
                .map(|h| hazard_key(h))
                .collect();
            if inside_blast.is_empty() {
                continue;
            }
            let exit = if vehicle {
                None
            } else {
                best_dodge(sq.x, sq.z, &obs.incoming_hazards)
            };
            // BUG-610: not out of the blast into the flames, which do nothing to a tank.
            let cool = |p: &(f32, f32)| vehicle || !crate::ai_infantry_contact::in_a_fire(obs, *p);
            let exit = exit
                .filter(cool)
                .or_else(|| dodge_exit(obs, sq, dirs).filter(cool))
                .or_else(|| self.m85_way_out(obs, sq).filter(|_| !vehicle));
            if let Some((x, z)) = exit {
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: None,
                });
                handled.push(sq.id);
                for key in inside_blast {
                    e.dodging.push((sq.id, key.0, key.1));
                }
            }
        }
    }

    /// Rank 16+ snipers: never in front of the infantry, shoot from inside the rank's range
    /// band, step back after the shot, and go home the moment a vehicle or a flanker closes.
    pub(super) fn elite_snipers(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        let Some(e) = self.elite.as_mut() else {
            return;
        };
        let t = e.tuning;
        let tick = obs.tick;
        e.snipers
            .retain(|s| obs.own_squads.iter().any(|o| o.id == s.0));
        let mut snipers: Vec<&ObservedSquad> = obs
            .own_squads
            .iter()
            .filter(|s| s.role == SquadRole::Sniper && s.max_models <= 2)
            .collect();
        snipers.sort_by_key(|s| s.id);
        for sq in snipers {
            if sq.retreating || sq.garrisoned || handled.contains(&sq.id) {
                continue;
            }
            // A sniper never falls through to the rifle-squad logic (capture, close cover).
            handled.push(sq.id);
            let at_base = dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 30.0 * 30.0;
            let diver = nearest(obs, sq.x, sq.z, t.sniper_flee_m + 8.0, 12, |f| {
                f.role.is_vehicle()
            });
            let flanker = nearest(obs, sq.x, sq.z, t.sniper_flee_m, 12, |f| {
                !f.role.is_vehicle() && !f.garrisoned
            });
            let hurt = sq.in_combat && (sq.hp_ratio < 0.55 || sq.models * 2 < sq.max_models);
            if diver.is_some() || flanker.is_some() || hurt {
                if !at_base {
                    cmds.push(SimCommand::Retreat { squad_id: sq.id });
                }
                e.snipers.retain(|s| s.0 != sq.id);
                continue;
            }
            let phase = e
                .snipers
                .iter()
                .find(|s| s.0 == sq.id)
                .map_or(SniperPhase::Stalk, |s| s.1);
            let set = |e: &mut EliteBrain, phase: SniperPhase| match e
                .snipers
                .iter_mut()
                .find(|s| s.0 == sq.id)
            {
                Some(s) => s.1 = phase,
                None => e.snipers.push((sq.id, phase)),
            };
            if let SniperPhase::Scoot(until) = phase
                && tick < until
            {
                continue;
            }
            let Some(target) = sniper_target(obs, sq) else {
                // Nothing to shoot: follow the infantry at a distance, never lead.
                set(e, SniperPhase::Stalk);
                let lead = obs
                    .own_squads
                    .iter()
                    .filter(|s| {
                        !s.retreating
                            && matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                            && dist_sq(s.x, s.z, obs.hq.0, obs.hq.1) > 40.0 * 40.0
                    })
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, sq.x, sq.z)
                            .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                            .then(a.id.cmp(&b.id))
                    });
                if let Some(lead) = lead {
                    let gap = dist(sq.x, sq.z, lead.x, lead.z);
                    if gap > 22.0 && e.ready(sq.id, STAMP_SNIPER, tick, ticks(3.0)) {
                        let (x, z) = fallback_toward_hq(lead.x, lead.z, obs.hq.0, obs.hq.1, 12.0);
                        cmds.push(SimCommand::Move {
                            squad_id: sq.id,
                            x,
                            z,
                            facing: None,
                        });
                        e.stamp(sq.id, STAMP_SNIPER, tick);
                    }
                }
                continue;
            };
            let d = dist(sq.x, sq.z, target.x, target.z);
            let (lo, hi) = t.sniper_band_m;
            // Milestone 62 (BUG-186): a sniper already walking to the spot it was last sent
            // to finishes that walk (or eight seconds of it) before it is sent to the next.
            // Each spot is a point on the line from the target, wherever that lands; sent a
            // new one every second, a sniper beside a city block was ordered in turn to a
            // spot on its own side (straight south) and one just behind the block (a 60 m
            // walk that starts north), and paced up and down the wall for good.
            let walking = !sq.idle && matches!(sq.order, crate::OrderKind::None);
            let again = |secs: f32| if walking { ticks(8.0) } else { ticks(secs) };
            let screen = sniper_screen(obs, sq.id, target.x, target.z);
            // The screen must stand nearer the target than the sniper will.
            let screened =
                screen.is_some_and(|s| dist(s.x, s.z, target.x, target.z) + 6.0 <= (lo + hi) * 0.5);
            if !screened {
                // No infantry in front: hold outside the band, behind whoever is nearest.
                set(e, SniperPhase::Stalk);
                if d < hi + 6.0 && e.ready(sq.id, STAMP_SNIPER, tick, again(1.5)) {
                    let (x, z) = inside(
                        obs,
                        sq.x + (sq.x - target.x) / d.max(0.1) * 12.0,
                        sq.z + (sq.z - target.z) / d.max(0.1) * 12.0,
                    );
                    cmds.push(SimCommand::Move {
                        squad_id: sq.id,
                        x,
                        z,
                        facing: None,
                    });
                    e.stamp(sq.id, STAMP_SNIPER, tick);
                }
                continue;
            }
            match phase {
                SniperPhase::Aim(since) if d >= lo && d <= hi + 2.0 => {
                    // Shot fired (or long enough on the scope): step back.
                    let shot = sq.in_combat && tick.saturating_sub(since) >= ticks(1.0);
                    if shot || tick.saturating_sub(since) >= ticks(6.0) {
                        let back = t.sniper_scoot_m;
                        let (x, z) = inside(
                            obs,
                            sq.x + (sq.x - target.x) / d.max(0.1) * back,
                            sq.z + (sq.z - target.z) / d.max(0.1) * back,
                        );
                        cmds.push(SimCommand::Move {
                            squad_id: sq.id,
                            x,
                            z,
                            facing: None,
                        });
                        set(e, SniperPhase::Scoot(tick + ticks(1.5)));
                    }
                }
                _ => {
                    if d >= lo && d <= hi {
                        // In the band: stand and shoot.
                        if !matches!(phase, SniperPhase::Aim(_)) {
                            cmds.push(SimCommand::AttackSquad {
                                squad_id: sq.id,
                                target_id: target.squad_id,
                            });
                            set(e, SniperPhase::Aim(tick));
                        }
                    } else if e.ready(sq.id, STAMP_SNIPER, tick, again(1.0)) {
                        // Walk to the middle of the band, on the far side of the screen.
                        let want = (lo + hi) * 0.5;
                        let (x, z) = inside(
                            obs,
                            target.x + (sq.x - target.x) / d.max(0.1) * want,
                            target.z + (sq.z - target.z) / d.max(0.1) * want,
                        );
                        cmds.push(SimCommand::Move {
                            squad_id: sq.id,
                            x,
                            z,
                            facing: None,
                        });
                        e.stamp(sq.id, STAMP_SNIPER, tick);
                        set(e, SniperPhase::Stalk);
                    }
                }
            }
        }
    }

    /// Rank 16+: whether a hurt squad that cannot hurt the vehicle on top of it, with no own
    /// anti-tank weapon near, had better go home.
    pub(super) fn elite_overrun(&self, sq: &ObservedSquad, obs: &PlayerObservation) -> bool {
        self.elite.is_some()
            && !sq.role.is_vehicle()
            && !sq.can_snare
            && sq.hp_ratio < 0.7
            && dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) > 26.0 * 26.0
            && nearest(obs, sq.x, sq.z, 16.0, 8, |f| {
                f.role.is_vehicle() && f.role != SquadRole::RocketArtillery
            })
            .is_some()
            && !obs.own_squads.iter().any(|s| {
                is_anti_tank(s.role)
                    && !s.retreating
                    && dist_sq(s.x, s.z, sq.x, sq.z) <= 40.0 * 40.0
            })
    }

    /// Rank 16+ raids: while the army holds the line, a few fresh rifle squads go for enemy
    /// points nobody was seen near (fuel first, then the cutoff, then munitions).
    pub(super) fn elite_raids(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let Some(e) = self.elite.as_ref() else {
            return;
        };
        let quota = e.tuning.raiders + e.strategy.map_or(0, |s| s.style.raiders);
        let tick = obs.tick;
        let quiet = |x: f32, z: f32, radius: f32| {
            !obs.enemies
                .iter()
                .any(|f| fresh(f, 120) && dist_sq(f.x, f.z, x, z) <= radius * radius)
        };
        let enemy_owned =
            |p: &crate::ObservedPoint| p.owner_team.is_some_and(|team| team != obs.team);
        let mut raids = e.raids.clone();
        raids.retain(|&(sid, pid)| {
            let squad = obs.own_squads.iter().find(|s| s.id == sid);
            let point = obs.points.iter().find(|p| p.id == pid);
            match (squad, point) {
                (Some(s), Some(p)) => {
                    !s.retreating
                        && s.hp_ratio >= 0.55
                        && s.models * 2 > s.max_models
                        && p.owner_team != Some(obs.team)
                        && quiet(p.x, p.z, 26.0)
                        && !handled.contains(&sid)
                }
                _ => false,
            }
        });
        let fighters = obs
            .own_squads
            .iter()
            .filter(|s| {
                !s.retreating
                    && matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
            })
            .count();
        let mut new: Vec<u32> = Vec::new();
        // The line keeps its weight: one raider once five squads fight, a second at seven, a
        // third at nine, and none in the first three minutes (every squad is taking ground).
        let room = if tick < ticks(180.0) {
            0
        } else {
            fighters.saturating_sub(3) / 2
        };
        // v0.89.0: most of the enemy is in one place, so nobody is anywhere else. One more
        // goes round him, for a point his army does not cover.
        let mass = self.m86.overcommitted(obs);
        let flank = |p: &crate::ObservedPoint| {
            mass.is_some_and(|m| dist(p.x, p.z, m.0, m.1) >= crate::ai_pincer::FLANK_M)
        };
        let usual = quota.min(room);
        let most = if mass.is_some() && tick >= ticks(180.0) {
            (quota + 1).min(fighters.saturating_sub(2) / 2)
        } else {
            usual
        };
        let mut round = false;
        while raids.len() < most {
            let extra = raids.len() >= usual;
            let weight = |p: &crate::ObservedPoint| -> f32 {
                let base = match p.kind {
                    PointKind::Fuel => 3.0,
                    PointKind::Munition => 2.0,
                    PointKind::Victory if flank(p) => 2.0,
                    PointKind::Victory => 0.0,
                    _ => 1.0,
                };
                if self.cutoff_focus == Some(p.id) {
                    base + if flank(p) { 3.0 } else { 1.5 }
                } else {
                    base
                }
            };
            let point = obs
                .points
                .iter()
                .filter(|p| enemy_owned(p) && weight(p) > 0.0 && !raids.iter().any(|r| r.1 == p.id))
                .filter(|p| !extra || flank(p))
                .filter(|p| quiet(p.x, p.z, 34.0) && self.influence.infantry_danger(p.x, p.z) < 0.5)
                .max_by(|a, b| {
                    let key = |p: &crate::ObservedPoint| {
                        weight(p) * 60.0
                            - dist(p.x, p.z, obs.hq.0, obs.hq.1) * 0.25
                            - self.lanes.penalty(p.id, false)
                    };
                    key(a).total_cmp(&key(b)).then(b.id.cmp(&a.id))
                });
            let Some(point) = point else {
                break;
            };
            let squad = obs
                .own_squads
                .iter()
                .filter(|s| {
                    s.role == SquadRole::LineInfantry
                        && s.idle
                        && !s.retreating
                        && !s.garrisoned
                        && !s.in_combat
                        && quiet(s.x, s.z, 45.0)
                        && s.suppression < 0.1
                        && s.hp_ratio >= 0.8
                        && s.models + 1 >= s.max_models
                        && !handled.contains(&s.id)
                        && !reserved.contains(&s.id)
                        && !raids.iter().any(|r| r.0 == s.id)
                        && dist_sq(s.x, s.z, obs.hq.0, obs.hq.1) > 26.0 * 26.0
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, point.x, point.z)
                        .total_cmp(&dist_sq(b.x, b.z, point.x, point.z))
                        .then(a.id.cmp(&b.id))
                });
            let Some(squad) = squad else {
                break;
            };
            round |= flank(point);
            raids.push((squad.id, point.id));
            new.push(squad.id);
        }
        if round {
            self.m86.count(crate::ai_ladder::Rule::Pincer);
        }
        for &(sid, pid) in &raids {
            let (Some(sq), Some(pt)) = (
                obs.own_squads.iter().find(|s| s.id == sid),
                obs.points.iter().find(|p| p.id == pid),
            ) else {
                continue;
            };
            reserved.push(sid);
            let ready = self
                .elite
                .as_ref()
                .is_some_and(|e| e.ready(sid, STAMP_RAID, tick, ticks(4.0)));
            if new.contains(&sid) || (sq.idle && ready) {
                let cap = SimCommand::Capture {
                    squad_id: sid,
                    point_id: pid,
                };
                cmds.extend(self.routed(sq, pt.x, pt.z, cap));
                if let Some(e) = self.elite.as_mut() {
                    e.stamp(sid, STAMP_RAID, tick);
                }
            }
        }
        if let Some(e) = self.elite.as_mut() {
            e.raids = raids;
        }
    }

    /// Rank 16+ team weapons and MG arcs: an own MG or AT gun whose enemy is outside the way
    /// it was set up turns onto it (or falls back first when the enemy is on top of it);
    /// rifle squads caught in a remembered MG arc step out of it sideways; from rank 18 two
    /// squads go round the gun, one per side.
    pub(super) fn elite_team_weapons(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
        reserved: &[u32],
    ) {
        let Some(t) = self.elite_tuning() else {
            return;
        };
        let tick = obs.tick;
        let mut squads: Vec<&ObservedSquad> = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && !s.garrisoned && !s.role.is_vehicle())
            .collect();
        squads.sort_by_key(|s| s.id);

        // 1. Own guns face the real threat.
        for sq in squads.iter().copied() {
            if handled.contains(&sq.id) || reserved.contains(&sq.id) {
                continue;
            }
            let (reach, arc, foe) = match sq.role {
                SquadRole::MachineGun => (
                    44.0,
                    0.75,
                    nearest(obs, sq.x, sq.z, 44.0, 8, |f| !f.role.is_vehicle()),
                ),
                SquadRole::AtGun => (
                    58.0,
                    0.45,
                    nearest(obs, sq.x, sq.z, 58.0, 8, |f| f.role.is_vehicle()),
                ),
                _ => continue,
            };
            let Some(foe) = foe else {
                continue;
            };
            let Some(e) = self.elite.as_mut() else {
                return;
            };
            let want = (foe.x - sq.x).patan2(foe.z - sq.z);
            let d = dist(sq.x, sq.z, foe.x, foe.z);
            let known = e.refaced.iter().find(|r| r.0 == sq.id).map(|r| r.1);
            // A gun set up some way this AI did not order: it is on target if it is in a
            // fight and not being suppressed; it is facing wrong when an enemy well inside
            // its reach is not being shot at, or is suppressing it unanswered.
            let silent = !sq.in_combat && d <= reach * 0.75;
            let flanked = sq.in_combat && sq.suppression >= 0.3 && d <= 20.0;
            let off = match known {
                Some(yaw) => angle_diff(want, yaw).abs(),
                None if silent || flanked => f32::MAX,
                None => 0.0,
            };
            if off <= arc || !(silent || flanked) || !e.ready(sq.id, STAMP_REFACE, tick, ticks(8.0))
            {
                continue;
            }
            let (x, z) = if sq.role == SquadRole::MachineGun && d < 14.0 && sq.suppression < 0.6 {
                let (bx, bz) = kite_point(sq.x, sq.z, foe.x, foe.z, Some(obs.hq), 16.0, 0.6);
                inside(obs, bx, bz)
            } else {
                (sq.x, sq.z)
            };
            let facing = (foe.x - x).patan2(foe.z - z);
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: Some(facing),
            });
            e.stamp(sq.id, STAMP_REFACE, tick);
            match e.refaced.iter_mut().find(|r| r.0 == sq.id) {
                Some(r) => r.1 = facing,
                None => e.refaced.push((sq.id, facing)),
            }
            handled.push(sq.id);
        }

        // 2. Rifle squads caught in a remembered MG arc step out of it sideways.
        for sq in squads.iter().copied() {
            if handled.contains(&sq.id)
                || reserved.contains(&sq.id)
                || !matches!(
                    sq.role,
                    SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
                )
                || sq.suppression < 0.35
                || sq.suppression >= 0.9
            {
                continue;
            }
            let Some(mark) = self.influence.nearest_threat(
                sq.x,
                sq.z,
                48.0,
                &[ThreatKind::MachineGun, ThreatKind::Garrison],
            ) else {
                continue;
            };
            if !mark.covers(sq.x, sq.z) || mark.kind.half_arc() >= 3.0 {
                continue;
            }
            let Some(e) = self.elite.as_mut() else {
                return;
            };
            if !e.ready(sq.id, STAMP_ARC_EXIT, tick, ticks(5.0)) {
                handled.push(sq.id);
                continue;
            }
            let bearing = (sq.x - mark.x).patan2(sq.z - mark.z);
            let off = angle_diff(bearing, mark.aim);
            let side = if off >= 0.0 { 1.0 } else { -1.0 };
            let a = mark.aim + side * (mark.kind.half_arc() + t.arc_margin + 0.15);
            let r = dist(sq.x, sq.z, mark.x, mark.z).max(20.0);
            let (x, z) = inside(obs, mark.x + a.psin() * r, mark.z + a.pcos() * r);
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: None,
            });
            e.stamp(sq.id, STAMP_ARC_EXIT, tick);
            handled.push(sq.id);
        }

        // 3. Rank 18+: two flankers, one round each side of the gun that pins a squad.
        if t.flankers < 2 {
            return;
        }
        let pinned = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && s.suppression >= 0.45 && !s.role.is_vehicle())
            .min_by_key(|s| s.id);
        let Some(pinned) = pinned else {
            return;
        };
        let Some(mark) = self
            .influence
            .nearest_threat(
                pinned.x,
                pinned.z,
                48.0,
                &[ThreatKind::MachineGun, ThreatKind::Garrison],
            )
            .copied()
        else {
            return;
        };
        if mark.kind.half_arc() >= 3.0 {
            return;
        }
        let ready = self
            .elite
            .as_ref()
            .is_some_and(|e| e.ready(mark.squad_id, STAMP_FLANK, tick, ticks(8.0)));
        if !ready {
            return;
        }
        let mut pool: Vec<&ObservedSquad> = squads
            .iter()
            .copied()
            .filter(|s| {
                matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                    && s.suppression < 0.3
                    && s.hp_ratio >= 0.6
                    && !handled.contains(&s.id)
                    && !reserved.contains(&s.id)
                    && !mark.covers(s.x, s.z)
                    && dist_sq(s.x, s.z, mark.x, mark.z) <= 60.0 * 60.0
            })
            .collect();
        pool.sort_by(|a, b| {
            dist_sq(a.x, a.z, mark.x, mark.z)
                .total_cmp(&dist_sq(b.x, b.z, mark.x, mark.z))
                .then(a.id.cmp(&b.id))
        });
        let spot = |side: f32| {
            let a = mark.aim + side * (mark.kind.half_arc() + t.arc_margin + 0.5);
            inside(obs, mark.x + a.psin() * 17.0, mark.z + a.pcos() * 17.0)
        };
        let mut sides: Vec<f32> = vec![1.0, -1.0];
        let mut sent = 0;
        for sq in pool.into_iter().take(t.flankers) {
            // Nearest free side first.
            sides.sort_by(|a, b| {
                let (pa, pb) = (spot(*a), spot(*b));
                dist_sq(sq.x, sq.z, pa.0, pa.1).total_cmp(&dist_sq(sq.x, sq.z, pb.0, pb.1))
            });
            let side = sides.remove(0);
            let (x, z) = spot(side);
            let attack = SimCommand::AttackMove {
                squad_id: sq.id,
                x,
                z,
            };
            cmds.extend(self.routed(sq, x, z, attack));
            handled.push(sq.id);
            sent += 1;
        }
        if sent > 0
            && let Some(e) = self.elite.as_mut()
        {
            e.stamp(mark.squad_id, STAMP_FLANK, tick);
        }
    }
}
