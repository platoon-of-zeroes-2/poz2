use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::{CoverLevel, PlayerId, PointId, PointKind, Resources, SquadId, TeamId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BuildingKind {
    Hq,           // Main Headquarters (destructible — losing it means defeat!)
    BaseBunker,   // Automatic base-defense MG bunker protecting HQ
    Barracks,     // T1: Special Rifle Command / Infanterie Kompanie
    SupportDepot, // T2: Support Weapon Kampaneya / Leichte Mechanisierte Kompanie
    MotorPool,    // T3: Tankoviy Battalion Command / Support Armor Korps
    TankDepot,    // T4: Mechanized Armor Kampaneya / Heavy Panzer Korps
}

/// The five official Company of Heroes 2 armies.
///
/// `code()` matches the race folder in `AttribArchive.sga` (`soviet`, `german`,
/// `aef`, `west_german`, `british`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Faction {
    Soviet,
    Wehrmacht,
    UsForces,
    Okw,
    British,
}

impl Faction {
    pub fn code(self) -> &'static str {
        match self {
            Self::Soviet => "soviet",
            Self::Wehrmacht => "german",
            Self::UsForces => "aef",
            Self::Okw => "west_german",
            Self::British => "british",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Self::all()
            .into_iter()
            .find(|faction| faction.code().eq_ignore_ascii_case(s.trim()))
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Soviet => "Soviet",
            Self::Wehrmacht => "Wehrmacht",
            Self::UsForces => "US Forces",
            Self::Okw => "Oberkommando West",
            Self::British => "British Forces",
        }
    }

    pub fn is_allies(self) -> bool {
        matches!(self, Self::Soviet | Self::UsForces | Self::British)
    }

    /// The three commanders shipped with the faction in the base game.
    pub fn default_commanders(self) -> [CommanderId; 3] {
        match self {
            Self::Soviet => [
                CommanderId::GuardMotor,
                CommanderId::ShockRifle,
                CommanderId::CombinedArms,
            ],
            Self::Wehrmacht => [
                CommanderId::FestungArmor,
                CommanderId::FestungSupport,
                CommanderId::JaegerArmor,
            ],
            Self::UsForces => [
                CommanderId::AirborneCompany,
                CommanderId::InfantryCompany,
                CommanderId::ArmorCompany,
            ],
            Self::Okw => [
                CommanderId::SpecialOperations,
                CommanderId::LuftwaffeGround,
                CommanderId::Breakthrough,
            ],
            Self::British => [
                CommanderId::RoyalArtillery,
                CommanderId::CommandoRegiment,
                CommanderId::RoyalEngineer,
            ],
        }
    }

    pub fn all() -> [Faction; 5] {
        [
            Self::Soviet,
            Self::Wehrmacht,
            Self::UsForces,
            Self::Okw,
            Self::British,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CommanderId {
    /// Base-game Soviet Commander: Guard Motor Coordination Tactics (5 authentic abilities)
    GuardMotor,
    /// Base-game Soviet Commander: Shock Rifle Frontline Tactics (5 authentic abilities)
    ShockRifle,
    /// Base-game Soviet Commander: Guard Rifle Combined Arms Tactics (5 authentic abilities)
    CombinedArms,
    /// Wehrmacht: Festung Armor Doctrine.
    FestungArmor,
    /// Wehrmacht: Festung Support Doctrine.
    FestungSupport,
    /// Wehrmacht: Jaeger Armor Doctrine. Heavy call-in is the Tiger I.
    JaegerArmor,
    /// US Forces: Airborne Company.
    AirborneCompany,
    /// US Forces: Infantry Company.
    InfantryCompany,
    /// US Forces: Armor Company. Heavy call-in is the M26 Pershing.
    ArmorCompany,
    /// OKW: Special Operations Doctrine.
    SpecialOperations,
    /// OKW: Luftwaffe Ground Forces Doctrine.
    LuftwaffeGround,
    /// OKW: Breakthrough Doctrine. Heavy call-in is the Königstiger.
    Breakthrough,
    /// British: Royal Artillery Regiment.
    RoyalArtillery,
    /// British: Commando Regiment.
    CommandoRegiment,
    /// British: Royal Engineer Regiment. Heavy call-in is the Churchill.
    RoyalEngineer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CommanderAbilityKind {
    // Guard Motor Coordination Tactics
    CallInGuards,
    HeavyMortarBarrage,
    VehicleCrewRepair,
    MarkVehicle,
    CallInT3485,
    // Shock Rifle Frontline Tactics
    CallInShocks,
    AtAmbushTactics,
    IncendiaryBarrage,
    CallInKv8,
    CallInIs2,
    // Guard Rifle Combined Arms Tactics
    SupplyDrop,
    Il2ReconSmoke,
    CallInKv1,
    Il2SturmovikRun,
    // Wehrmacht — Festung Armor / Festung Support / Jaeger Armor
    PanzerTactician,
    Pak43Emplacement,
    HullDown,
    PanzerIvJ,
    RailwayArtillery,
    ForwardRepairStation,
    MortarHalftrack,
    ReliefInfantry,
    SectorArtillery,
    ArmorCommander,
    MobileObservation,
    ReconPlane,
    StationaryLos,
    BreakthroughEquipment,
    CallInTiger,
    // US Forces — Airborne / Infantry / Armor
    CallInParatroopers,
    ParadropAtGun,
    ParadropMg,
    P47RocketAttack,
    CallInPathfinders,
    PriestDispatch,
    TimeOnTarget,
    MortarHalftrackUs,
    RiflemenLmg,
    RiflemenDefenses,
    ShermanBulldozer,
    AssaultEngineers,
    Siege240mm,
    EliteVehicleCrews,
    CallInPershing,
    // OKW — Special Operations / Luftwaffe Ground / Breakthrough
    TerrorOfficer,
    InfiltrationTactics,
    RadioSilence,
    CommandPanther,
    InfraredStg44,
    Fallschirmjager,
    StukaSmoke,
    ValiantAssault,
    HeavyFortifications,
    AirborneAssault,
    AssaultArtillery,
    BreakthroughTactics,
    PanzerfusilierDispatch,
    CallInKingTiger,
    // British — Royal Artillery / Commando / Royal Engineer
    EarlyWarning,
    DirectBarrage,
    ObservationValentine,
    SextonDispatch,
    Overwatch,
    MortarArtillery,
    CallInCommandos,
    SmokeAssault,
    CommandoAssault,
    StrategicBombing,
    CallInChurchill,
    FieldRecovery,
    MortarFireArtillery,
    CommandVehicle,
    CrewRepair,
}

/// How a non-Soviet doctrinal ability resolves inside the sim.
/// Soviet abilities keep their original handlers and return `None` from
/// [`CommanderAbilityKind::resolution`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbilityResolution {
    Passive,
    HeavyTank,
    EliteInfantry,
    MediumVehicle,
    TeamWeapon,
    Artillery { shells: u32 },
    ReconSmoke,
    SupplyDrop,
    FieldRepair,
}

impl CommanderId {
    /// Army that fields this commander in the base game.
    pub fn faction(self) -> Faction {
        match self {
            Self::GuardMotor | Self::ShockRifle | Self::CombinedArms => Faction::Soviet,
            Self::FestungArmor | Self::FestungSupport | Self::JaegerArmor => Faction::Wehrmacht,
            Self::AirborneCompany | Self::InfantryCompany | Self::ArmorCompany => Faction::UsForces,
            Self::SpecialOperations | Self::LuftwaffeGround | Self::Breakthrough => Faction::Okw,
            Self::RoyalArtillery | Self::CommandoRegiment | Self::RoyalEngineer => Faction::British,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::GuardMotor => "Guard Motor Coordination",
            Self::ShockRifle => "Shock Rifle Frontline",
            Self::CombinedArms => "Guard Rifle Combined Arms",
            Self::FestungArmor => "Festung Armor",
            Self::FestungSupport => "Festung Support",
            Self::JaegerArmor => "Jaeger Armor",
            Self::AirborneCompany => "Airborne Company",
            Self::InfantryCompany => "Infantry Company",
            Self::ArmorCompany => "Armor Company",
            Self::SpecialOperations => "Special Operations",
            Self::LuftwaffeGround => "Luftwaffe Ground Forces",
            Self::Breakthrough => "Breakthrough",
            Self::RoyalArtillery => "Royal Artillery",
            Self::CommandoRegiment => "Commando Regiment",
            Self::RoyalEngineer => "Royal Engineer",
        }
    }

    /// Portrait icon stem from the commander RGD (`commander_bag.icon`).
    pub fn portrait_icon(self) -> &'static str {
        match self {
            Self::GuardMotor => "Icons_commander_portrait_soviets_commander_03_small",
            Self::ShockRifle => "Icons_commander_portrait_soviets_commander_08_small",
            Self::CombinedArms => "Icons_commander_portrait_soviets_commander_04_small",
            Self::FestungArmor => "Icons_commander_portrait_ostheer_commander_03_small",
            Self::FestungSupport => "Icons_commander_portrait_ostheer_commander_04_small",
            Self::JaegerArmor => "Icons_commander_portrait_ostheer_commander_05_small",
            Self::AirborneCompany => "Icons_commander_portrait_aef_commander_01_small",
            Self::InfantryCompany => "Icons_commander_portrait_aef_commander_09_small",
            Self::ArmorCompany => "Icons_commander_portrait_aef_commander_03_small",
            Self::SpecialOperations => "Icons_commander_portrait_west_german_commander_01_small",
            Self::LuftwaffeGround => "Icons_commander_portrait_west_german_commander_02_small",
            Self::Breakthrough => "Icons_commander_portrait_west_german_commander_03_small",
            Self::RoyalArtillery => "Icons_commander_portrait_british_commander_05",
            Self::CommandoRegiment => "Icons_commander_portrait_british_commander_01",
            Self::RoyalEngineer => "Icons_commander_portrait_british_commander_04",
        }
    }

    pub fn abilities(self) -> [CommanderAbilityKind; 5] {
        match self {
            Self::GuardMotor => [
                CommanderAbilityKind::CallInGuards,
                CommanderAbilityKind::HeavyMortarBarrage,
                CommanderAbilityKind::VehicleCrewRepair,
                CommanderAbilityKind::MarkVehicle,
                CommanderAbilityKind::CallInT3485,
            ],
            Self::ShockRifle => [
                CommanderAbilityKind::CallInShocks,
                CommanderAbilityKind::AtAmbushTactics,
                CommanderAbilityKind::IncendiaryBarrage,
                CommanderAbilityKind::CallInKv8,
                CommanderAbilityKind::CallInIs2,
            ],
            Self::CombinedArms => [
                CommanderAbilityKind::SupplyDrop,
                CommanderAbilityKind::CallInGuards,
                CommanderAbilityKind::Il2ReconSmoke,
                CommanderAbilityKind::CallInKv1,
                CommanderAbilityKind::Il2SturmovikRun,
            ],
            Self::FestungArmor => [
                CommanderAbilityKind::PanzerTactician,
                CommanderAbilityKind::Pak43Emplacement,
                CommanderAbilityKind::HullDown,
                CommanderAbilityKind::PanzerIvJ,
                CommanderAbilityKind::RailwayArtillery,
            ],
            Self::FestungSupport => [
                CommanderAbilityKind::ForwardRepairStation,
                CommanderAbilityKind::MortarHalftrack,
                CommanderAbilityKind::ReliefInfantry,
                CommanderAbilityKind::SectorArtillery,
                CommanderAbilityKind::ArmorCommander,
            ],
            Self::JaegerArmor => [
                CommanderAbilityKind::MobileObservation,
                CommanderAbilityKind::ReconPlane,
                CommanderAbilityKind::StationaryLos,
                CommanderAbilityKind::BreakthroughEquipment,
                CommanderAbilityKind::CallInTiger,
            ],
            Self::AirborneCompany => [
                CommanderAbilityKind::CallInParatroopers,
                CommanderAbilityKind::ParadropAtGun,
                CommanderAbilityKind::ParadropMg,
                CommanderAbilityKind::P47RocketAttack,
                CommanderAbilityKind::CallInPathfinders,
            ],
            Self::InfantryCompany => [
                CommanderAbilityKind::PriestDispatch,
                CommanderAbilityKind::TimeOnTarget,
                CommanderAbilityKind::MortarHalftrackUs,
                CommanderAbilityKind::RiflemenLmg,
                CommanderAbilityKind::RiflemenDefenses,
            ],
            Self::ArmorCompany => [
                CommanderAbilityKind::ShermanBulldozer,
                CommanderAbilityKind::AssaultEngineers,
                CommanderAbilityKind::Siege240mm,
                CommanderAbilityKind::EliteVehicleCrews,
                CommanderAbilityKind::CallInPershing,
            ],
            Self::SpecialOperations => [
                CommanderAbilityKind::TerrorOfficer,
                CommanderAbilityKind::InfiltrationTactics,
                CommanderAbilityKind::RadioSilence,
                CommanderAbilityKind::CommandPanther,
                CommanderAbilityKind::InfraredStg44,
            ],
            Self::LuftwaffeGround => [
                CommanderAbilityKind::Fallschirmjager,
                CommanderAbilityKind::StukaSmoke,
                CommanderAbilityKind::ValiantAssault,
                CommanderAbilityKind::HeavyFortifications,
                CommanderAbilityKind::AirborneAssault,
            ],
            Self::Breakthrough => [
                CommanderAbilityKind::AssaultArtillery,
                CommanderAbilityKind::BreakthroughTactics,
                CommanderAbilityKind::PanzerfusilierDispatch,
                CommanderAbilityKind::CallInKingTiger,
                CommanderAbilityKind::TerrorOfficer,
            ],
            Self::RoyalArtillery => [
                CommanderAbilityKind::EarlyWarning,
                CommanderAbilityKind::DirectBarrage,
                CommanderAbilityKind::ObservationValentine,
                CommanderAbilityKind::SextonDispatch,
                CommanderAbilityKind::Overwatch,
            ],
            Self::CommandoRegiment => [
                CommanderAbilityKind::MortarArtillery,
                CommanderAbilityKind::CallInCommandos,
                CommanderAbilityKind::SmokeAssault,
                CommanderAbilityKind::CommandoAssault,
                CommanderAbilityKind::StrategicBombing,
            ],
            Self::RoyalEngineer => [
                CommanderAbilityKind::CallInChurchill,
                CommanderAbilityKind::FieldRecovery,
                CommanderAbilityKind::MortarFireArtillery,
                CommanderAbilityKind::CommandVehicle,
                CommanderAbilityKind::CrewRepair,
            ],
        }
    }
}

impl CommanderAbilityKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::CallInGuards => "Guards Rifle Infantry",
            Self::HeavyMortarBarrage => "HM-38 120mm Mortar Squad",
            Self::VehicleCrewRepair => "Vehicle Crew Repair",
            Self::MarkVehicle => "Mark Vehicle",
            Self::CallInT3485 => "T-34/85 Medium Tank",
            Self::CallInShocks => "Shock Troops",
            Self::AtAmbushTactics => "AT Ambush Tactics",
            Self::IncendiaryBarrage => "Incendiary Barrage",
            Self::CallInKv8 => "KV-8 Flame Tank",
            Self::CallInIs2 => "IS-2 Heavy Tank",
            Self::SupplyDrop => "Allied Supply Drop",
            Self::Il2ReconSmoke => "IL-2 Recon & Smoke",
            Self::CallInKv1 => "KV-1 Heavy Tank",
            Self::Il2SturmovikRun => "IL-2 Sturmovik Run",
            Self::PanzerTactician => "Panzer Tactician",
            Self::Pak43Emplacement => "Pak 43 88mm Emplacement",
            Self::HullDown => "Hull Down",
            Self::PanzerIvJ => "Panzer IV Ausf. J",
            Self::RailwayArtillery => "Railway Artillery",
            Self::ForwardRepairStation => "Forward Repair Station",
            Self::MortarHalftrack => "Mortar Halftrack",
            Self::ReliefInfantry => "Relief Infantry",
            Self::SectorArtillery => "Sector Artillery",
            Self::ArmorCommander => "Assault Officer",
            Self::MobileObservation => "251/20 Observation Halftrack",
            Self::ReconPlane => "Reconnaissance Flight",
            Self::StationaryLos => "Ambush Camouflage",
            Self::BreakthroughEquipment => "Breakthrough Equipment",
            Self::CallInTiger => "Tiger I Heavy Tank",
            Self::CallInParatroopers => "Paratroopers",
            Self::ParadropAtGun => "Paradrop Anti-Tank Gun",
            Self::ParadropMg => "Paradrop Machine Gun",
            Self::P47RocketAttack => "P-47 Rocket Strafe",
            Self::CallInPathfinders => "Pathfinders",
            Self::PriestDispatch => "M7 Priest",
            Self::TimeOnTarget => "Time On Target",
            Self::MortarHalftrackUs => "M21 Mortar Halftrack",
            Self::RiflemenLmg => "Riflemen M1919 LMG",
            Self::RiflemenDefenses => "Riflemen Defensive Structures",
            Self::ShermanBulldozer => "Sherman Bulldozer",
            Self::AssaultEngineers => "Assault Engineers",
            Self::Siege240mm => "240mm Siege Artillery",
            Self::EliteVehicleCrews => "Elite Vehicle Crews",
            Self::CallInPershing => "M26 Pershing Heavy Tank",
            Self::TerrorOfficer => "Storm Officer",
            Self::InfiltrationTactics => "Infiltration Tactics",
            Self::RadioSilence => "Radio Silence",
            Self::CommandPanther => "Command Panther",
            Self::InfraredStg44 => "Infrared StG 44",
            Self::Fallschirmjager => "Fallschirmjäger",
            Self::StukaSmoke => "Stuka Smoke Bomb",
            Self::ValiantAssault => "Valiant Assault",
            Self::HeavyFortifications => "Heavy Fortifications",
            Self::AirborneAssault => "Airborne Assault",
            Self::AssaultArtillery => "Assault Artillery",
            Self::BreakthroughTactics => "Breakthrough Tactics",
            Self::PanzerfusilierDispatch => "Panzerfüsilier",
            Self::CallInKingTiger => "Königstiger Heavy Tank",
            Self::EarlyWarning => "Early Warning",
            Self::DirectBarrage => "Concentrated Barrage",
            Self::ObservationValentine => "Valentine Observation",
            Self::SextonDispatch => "Sexton SP Artillery",
            Self::Overwatch => "Overwatch Barrage",
            Self::MortarArtillery => "Commando Mortar Barrage",
            Self::CallInCommandos => "Glider Commandos",
            Self::SmokeAssault => "Smoke Assault",
            Self::CommandoAssault => "Commando Assault",
            Self::StrategicBombing => "Allied Strategic Bombing",
            Self::CallInChurchill => "Churchill Mk. VII",
            Self::FieldRecovery => "Field Recovery",
            Self::MortarFireArtillery => "Mortar Emplacement Barrage",
            Self::CommandVehicle => "Command Vehicle",
            Self::CrewRepair => "Vehicle Crew Repairs",
        }
    }

    pub fn is_passive(self) -> bool {
        matches!(
            self,
            Self::VehicleCrewRepair
                | Self::AtAmbushTactics
                | Self::PanzerTactician
                | Self::HullDown
                | Self::StationaryLos
                | Self::BreakthroughEquipment
                | Self::BreakthroughTactics
                | Self::HeavyFortifications
                | Self::InfiltrationTactics
                | Self::RadioSilence
                | Self::InfraredStg44
                | Self::RiflemenLmg
                | Self::RiflemenDefenses
                | Self::EliteVehicleCrews
                | Self::CommandVehicle
                | Self::CrewRepair
        )
    }

    /// Authentic CoH2 MP values from AttribArchive.sga:
    /// (cp_required, mp_cost, mun_cost, fuel_cost, needs_map_target)
    ///
    /// `cp_required` is the installed game's gate for the ability's bound retail file
    /// (`stats::commander_ability_file`): the highest `required_resource.command` of its
    /// unlock upgrade, cast ability and call-in squads (milestone 19 audit, 59 rows fixed;
    /// `commander_cp_matches_the_installed_game` checks it).
    pub fn spec(self) -> (u32, f32, f32, f32, bool) {
        match self {
            Self::SupplyDrop => (1, 0.0, 100.0, 0.0, true),
            Self::CallInGuards => (2, 360.0, 0.0, 0.0, false),
            Self::HeavyMortarBarrage => (2, 340.0, 0.0, 0.0, false),
            Self::VehicleCrewRepair => (7, 0.0, 0.0, 0.0, false),
            Self::CallInShocks => (2, 360.0, 0.0, 0.0, false),
            Self::AtAmbushTactics => (2, 0.0, 0.0, 0.0, false),
            Self::Il2ReconSmoke => (4, 0.0, 60.0, 0.0, true),
            Self::MarkVehicle => (8, 0.0, 60.0, 0.0, true),
            Self::IncendiaryBarrage => (7, 0.0, 120.0, 0.0, true),
            Self::CallInKv8 => (0, 380.0, 0.0, 145.0, false),
            Self::CallInKv1 => (0, 390.0, 0.0, 145.0, false),
            Self::CallInT3485 => (0, 380.0, 0.0, 130.0, false),
            Self::Il2SturmovikRun => (8, 0.0, 200.0, 0.0, true),
            Self::CallInIs2 => (11, 640.0, 0.0, 230.0, false),
            // Wehrmacht
            Self::ReconPlane => (4, 0.0, 60.0, 0.0, true),
            Self::PanzerTactician => (2, 0.0, 0.0, 0.0, false),
            Self::ForwardRepairStation => (5, 200.0, 0.0, 0.0, true),
            Self::HullDown => (5, 0.0, 0.0, 0.0, false),
            Self::MortarHalftrack => (2, 280.0, 0.0, 30.0, false),
            Self::MobileObservation => (2, 260.0, 0.0, 20.0, false),
            Self::ReliefInfantry => (5, 280.0, 0.0, 0.0, false),
            Self::Pak43Emplacement => (8, 450.0, 0.0, 0.0, true),
            Self::StationaryLos => (5, 0.0, 0.0, 0.0, false),
            Self::BreakthroughEquipment => (2, 0.0, 0.0, 0.0, false),
            Self::PanzerIvJ => (0, 360.0, 0.0, 110.0, false),
            Self::SectorArtillery => (12, 0.0, 120.0, 0.0, true),
            Self::ArmorCommander => (0, 200.0, 0.0, 0.0, false),
            Self::RailwayArtillery => (12, 0.0, 200.0, 0.0, true),
            Self::CallInTiger => (14, 640.0, 0.0, 230.0, false),
            // US Forces
            Self::RiflemenDefenses => (0, 0.0, 0.0, 0.0, false),
            Self::EliteVehicleCrews => (0, 0.0, 0.0, 0.0, false),
            Self::CallInPathfinders => (0, 280.0, 0.0, 0.0, true),
            Self::ParadropMg => (2, 260.0, 0.0, 0.0, true),
            Self::RiflemenLmg => (3, 0.0, 0.0, 0.0, false),
            Self::AssaultEngineers => (0, 280.0, 0.0, 0.0, false),
            Self::CallInParatroopers => (3, 340.0, 0.0, 0.0, true),
            Self::MortarHalftrackUs => (2, 300.0, 0.0, 35.0, false),
            Self::ShermanBulldozer => (6, 400.0, 0.0, 100.0, false),
            Self::ParadropAtGun => (3, 300.0, 0.0, 0.0, true),
            Self::PriestDispatch => (9, 380.0, 0.0, 70.0, false),
            Self::P47RocketAttack => (12, 0.0, 150.0, 0.0, true),
            Self::TimeOnTarget => (8, 0.0, 180.0, 0.0, true),
            Self::Siege240mm => (12, 0.0, 220.0, 0.0, true),
            Self::CallInPershing => (11, 680.0, 0.0, 200.0, false),
            // OKW
            Self::TerrorOfficer => (2, 200.0, 0.0, 0.0, false),
            Self::Fallschirmjager => (2, 340.0, 0.0, 0.0, true),
            Self::InfiltrationTactics => (3, 0.0, 0.0, 0.0, false),
            Self::BreakthroughTactics => (0, 0.0, 0.0, 0.0, false),
            Self::HeavyFortifications => (2, 0.0, 0.0, 0.0, false),
            Self::PanzerfusilierDispatch => (0, 340.0, 0.0, 0.0, false),
            Self::StukaSmoke => (2, 0.0, 60.0, 0.0, true),
            Self::RadioSilence => (0, 0.0, 0.0, 0.0, false),
            Self::ValiantAssault => (6, 0.0, 40.0, 0.0, true),
            Self::InfraredStg44 => (3, 0.0, 0.0, 0.0, false),
            Self::AssaultArtillery => (12, 0.0, 140.0, 0.0, true),
            Self::AirborneAssault => (12, 0.0, 100.0, 0.0, true),
            Self::CommandPanther => (9, 480.0, 0.0, 160.0, false),
            Self::CallInKingTiger => (14, 720.0, 0.0, 220.0, false),
            // British
            Self::CrewRepair => (6, 0.0, 0.0, 0.0, false),
            Self::EarlyWarning => (3, 0.0, 30.0, 0.0, true),
            Self::FieldRecovery => (0, 0.0, 50.0, 0.0, true),
            Self::MortarArtillery => (8, 0.0, 80.0, 0.0, true),
            Self::CallInCommandos => (3, 390.0, 0.0, 0.0, true),
            Self::ObservationValentine => (5, 280.0, 0.0, 40.0, false),
            Self::CommandVehicle => (2, 0.0, 0.0, 0.0, false),
            Self::SmokeAssault => (3, 0.0, 40.0, 0.0, true),
            Self::CommandoAssault => (6, 0.0, 30.0, 0.0, true),
            Self::DirectBarrage => (4, 0.0, 100.0, 0.0, true),
            Self::MortarFireArtillery => (8, 0.0, 110.0, 0.0, true),
            Self::SextonDispatch => (9, 360.0, 0.0, 80.0, false),
            Self::CallInChurchill => (9, 440.0, 0.0, 145.0, false),
            Self::Overwatch => (10, 0.0, 160.0, 0.0, true),
            Self::StrategicBombing => (12, 0.0, 250.0, 0.0, true),
        }
    }

    /// Sim resolution for the Western Front and extra Ostheer abilities.
    /// The original Soviet abilities return `None` and keep their dedicated handler.
    pub fn resolution(self) -> Option<AbilityResolution> {
        match self {
            Self::CallInGuards
            | Self::HeavyMortarBarrage
            | Self::VehicleCrewRepair
            | Self::MarkVehicle
            | Self::CallInT3485
            | Self::CallInShocks
            | Self::AtAmbushTactics
            | Self::IncendiaryBarrage
            | Self::CallInKv8
            | Self::CallInIs2
            | Self::SupplyDrop
            | Self::Il2ReconSmoke
            | Self::CallInKv1
            | Self::Il2SturmovikRun => None,
            Self::PanzerTactician
            | Self::HullDown
            | Self::StationaryLos
            | Self::BreakthroughEquipment
            | Self::BreakthroughTactics
            | Self::HeavyFortifications
            | Self::InfiltrationTactics
            | Self::RadioSilence
            | Self::InfraredStg44
            | Self::RiflemenLmg
            | Self::RiflemenDefenses
            | Self::EliteVehicleCrews
            | Self::CommandVehicle
            | Self::CrewRepair => Some(AbilityResolution::Passive),
            Self::CallInTiger
            | Self::CallInPershing
            | Self::CallInKingTiger
            | Self::CallInChurchill => Some(AbilityResolution::HeavyTank),
            Self::ReliefInfantry
            | Self::CallInParatroopers
            | Self::CallInPathfinders
            | Self::AssaultEngineers
            | Self::Fallschirmjager
            | Self::PanzerfusilierDispatch
            | Self::CallInCommandos
            | Self::TerrorOfficer
            | Self::ArmorCommander => Some(AbilityResolution::EliteInfantry),
            Self::PanzerIvJ
            | Self::MortarHalftrack
            | Self::MobileObservation
            | Self::PriestDispatch
            | Self::MortarHalftrackUs
            | Self::ShermanBulldozer
            | Self::CommandPanther
            | Self::ObservationValentine
            | Self::SextonDispatch => Some(AbilityResolution::MediumVehicle),
            Self::Pak43Emplacement | Self::ParadropAtGun | Self::ParadropMg => {
                Some(AbilityResolution::TeamWeapon)
            }
            Self::RailwayArtillery | Self::StrategicBombing | Self::Siege240mm => {
                Some(AbilityResolution::Artillery { shells: 7 })
            }
            Self::SectorArtillery
            | Self::P47RocketAttack
            | Self::TimeOnTarget
            | Self::AssaultArtillery
            | Self::DirectBarrage
            | Self::Overwatch
            | Self::MortarArtillery
            | Self::MortarFireArtillery
            | Self::ValiantAssault => Some(AbilityResolution::Artillery { shells: 5 }),
            Self::CommandoAssault => Some(AbilityResolution::Artillery { shells: 3 }),
            Self::ReconPlane | Self::StukaSmoke | Self::EarlyWarning | Self::SmokeAssault => {
                Some(AbilityResolution::ReconSmoke)
            }
            Self::AirborneAssault => Some(AbilityResolution::SupplyDrop),
            Self::ForwardRepairStation | Self::FieldRecovery => {
                Some(AbilityResolution::FieldRepair)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SquadRole {
    Pioneer,
    LineInfantry,
    /// T1 elite infantry (Penal Battalion / Panzergrenadier / Obersoldaten / Commandos).
    EliteInfantry,
    /// T1 precision sniper (Soviet/Ostheer/UKF Sniper, USF Pathfinder, OKW Jaeger).
    Sniper,
    /// T1 light scout vehicle (M3A1 Scout Car / SdKfz 222 / M20 / Kubelwagen / UC).
    ScoutVehicle,
    MachineGun,
    /// Crewed anti-tank gun (ZiS-3 / PaK 40). Unlocked by `BuildingKind::SupportDepot`.
    AtGun,
    /// T2 crewed 81/82mm mortar team (PM-41 / GrW 34 / M1 / leIG 18 / 3-inch).
    Mortar,
    /// T3 armored half-track with mobile reinforce aura (M5 Half-Track / SdKfz 251).
    Halftrack,
    /// T3 light assault gun / light armor (SU-76M / StuG III G / M10 / Jagdpanzer / AEC).
    AssaultGun,
    /// T4 medium tank (T-34/76 / Panzer IV / Sherman / Cromwell) or heavy call-in.
    LightTank,
    /// T4 heavy tank destroyer (SU-85 / Panther / M36 Jackson / Firefly).
    TankDestroyer,
    /// T4 mobile rocket artillery (BM-13 Katyusha / Panzerwerfer 42 / Calliope / Stuka / Land Mattress).
    RocketArtillery,
}

impl SquadRole {
    /// Any armored or motorized vehicle (cannot reinforce, repairs via engineers, uses vehicle physics).
    pub fn is_vehicle(self) -> bool {
        matches!(
            self,
            Self::ScoutVehicle
                | Self::Halftrack
                | Self::AssaultGun
                | Self::LightTank
                | Self::TankDestroyer
                | Self::RocketArtillery
        )
    }

    /// Tracked armored vehicles heavy enough to crush infantry, wrecks, walls, and fences.
    pub fn is_heavy_armor(self) -> bool {
        matches!(
            self,
            Self::AssaultGun | Self::LightTank | Self::TankDestroyer
        )
    }

    /// Crewed team weapons (pack up before retreat, leave recrewable weapon on crew loss).
    pub fn is_team_weapon(self) -> bool {
        matches!(self, Self::MachineGun | Self::AtGun | Self::Mortar)
    }

    /// Foot infantry that can capture points, take cover, reinforce, and garrison buildings.
    pub fn is_infantry(self) -> bool {
        !self.is_vehicle()
    }
}

/// Faction-wide base/HQ upgrades (Soviet Conscript Grenade Package, HQ Field Medics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TechUpgrade {
    /// Soviet "Conscript Grenade Package": one HQ research (150 MP / 15 fuel, 25 s) that
    /// unlocks Molotov Cocktails AND RPG-43 anti-tank grenades together.
    Molotov,
    /// Legacy alias of [`TechUpgrade::Molotov`]: researching it buys the same combined package.
    AtGrenades,
    /// Soviet HQ "Field Infirmary" (`hq_healing_aura_mp`, 200 MP, 25 s): heals out-of-combat
    /// friendly infantry within 26 m of the completed Regimental HQ. Only the Soviet HQ
    /// offers it ([`faction_has_hq_medics`]); the other four HQs list no medical research
    /// in retail (OKW heal at the Battlegroup HQ, [`BuildingTech::OkwBattlegroupMedics`]).
    FieldMedics,
    /// British HQ "Platoon Command Post" (`tech_structure_1_mp`, 180 MP / 30 fuel, 17.5 s). Researched at the HQ, not
    /// placed by Royal Engineers: it raises the Platoon Command Post beside the HQ and unlocks
    /// the T1 British units (Royal Engineers, Vickers HMG, Universal Carrier, AEC) and the
    /// Bofors emplacement.
    BritishPlatoonPost,
    /// British "Company Command Post" (`tech_structure_2_mp`, 280 MP / 115 fuel, 45 s). It
    /// needs a finished Platoon Command Post (retail `required_structure british_building_1_mp`)
    /// and is researched from the Platoon Command Post card (the HQ path still works):
    /// raises the Company Command Post beside the HQ and unlocks Cromwell, Centaur, Sherman
    /// Firefly and the 17-pounder emplacement.
    BritishCompanyPost,
    /// British base "Weapon Racks" (`weapon_rack_unlock_mp`, 100 MP / 15 fuel, 30 s): Infantry Sections and Royal
    /// Engineers within 28 m of the HQ may equip the Bren LMG (45 mun) and PIAT (50 mun).
    BritishWeaponRacks,
}

impl TechUpgrade {
    /// Retail `(manpower, munitions, fuel)` cost for the Soviet player (legacy, faction-agnostic).
    pub fn cost(self) -> (f32, f32, f32) {
        self.cost_for_faction(Faction::Soviet)
    }

    /// Retail `(manpower, munitions, fuel)` cost for `faction`'s HQ.
    pub fn cost_for_faction(self, faction: Faction) -> (f32, f32, f32) {
        match self {
            Self::Molotov | Self::AtGrenades => (150.0, 0.0, 15.0),
            // Retail `hq_healing_aura_mp`: 200 MP. Other armies have no HQ medics; their
            // price only matters for old callers and is refused by the sim.
            Self::FieldMedics => match faction {
                Faction::Soviet => (200.0, 0.0, 0.0),
                Faction::Wehrmacht | Faction::UsForces => (200.0, 0.0, 0.0),
                Faction::Okw => (50.0, 0.0, 10.0),
                Faction::British => (150.0, 0.0, 0.0),
            },
            Self::BritishPlatoonPost => (180.0, 0.0, 30.0),
            Self::BritishCompanyPost => (280.0, 0.0, 115.0),
            Self::BritishWeaponRacks => (100.0, 0.0, 15.0),
        }
    }

    /// True for the three British-only HQ researches.
    pub fn is_british_only(self) -> bool {
        matches!(
            self,
            Self::BritishPlatoonPost | Self::BritishCompanyPost | Self::BritishWeaponRacks
        )
    }

    /// The upgrade this one stands for: the AT-grenade alias is the combined package.
    pub fn canonical(self) -> Self {
        match self {
            Self::AtGrenades => Self::Molotov,
            other => other,
        }
    }

    /// Research time in seconds.
    pub fn research_secs(self) -> f32 {
        match self {
            Self::Molotov | Self::AtGrenades => 25.0,
            Self::FieldMedics => 25.0,
            Self::BritishPlatoonPost => 17.5,
            Self::BritishCompanyPost => 45.0,
            Self::BritishWeaponRacks => 30.0,
        }
    }

    pub fn label(self, faction: Faction) -> &'static str {
        match self {
            Self::Molotov | Self::AtGrenades => "Conscript Grenade Package (Molotov + AT)",
            Self::FieldMedics => match faction {
                Faction::Soviet => "Field Infirmary",
                Faction::Okw => "Field Medics (Battlegroup HQ)",
                Faction::Wehrmacht | Faction::UsForces | Faction::British => {
                    "No HQ medical research"
                }
            },
            Self::BritishPlatoonPost => "Platoon Command Post",
            Self::BritishCompanyPost => "Company Command Post",
            Self::BritishWeaponRacks => "Weapon Racks (Bren / PIAT)",
        }
    }
}

/// Yellow / red suppression band of an infantry squad, by its raw suppression level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SuppressionState {
    #[default]
    None,
    /// Yellow: `0.20..0.60` (retail `suppressed_activate_threshold` 0.20). Soldiers lie
    /// down and crawl at 40% speed; incoming fire hits them at about half its accuracy.
    Suppressed,
    /// Red: `>= 0.60` (retail `pin_down_activate_threshold`). Soldiers lie prone and crawl
    /// at 8% speed; incoming fire hits them at about a quarter of its accuracy.
    Pinned,
}

impl SuppressionState {
    /// Band of a raw suppression level in `0.0..=1.0`.
    pub fn from_level(level: f32) -> Self {
        if level >= 0.60 {
            Self::Pinned
        } else if level >= 0.20 {
            Self::Suppressed
        } else {
            Self::None
        }
    }
}

/// Per-squad field upgrades across all 5 factions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SquadUpgrade {
    SevenMan,
    /// M5 Half-track M17 "Quad .50" AA package (munitions). The bare M5 is an unarmed transport.
    QuadFifty,
    /// Engineer "Hazard Removal Package" / Minesweeper (30 munitions):
    /// clears enemy mines, cuts enemy wire and repairs faster, at the cost of one rifle.
    MineSweeper,
    /// Engineer flamethrower package (60 munitions). Mutually exclusive with MineSweeper.
    Flamethrower,
    /// Soviet Penal Battalion PTRS-41 Anti-Tank Rifles package (60 munitions).
    Ptrs,
    /// Soviet Guards Rifle Infantry DP-28 Light Machine Gun package (75 munitions).
    Dp28,
    /// Wehrmacht Grenadiers LMG42 Light Machine Gun upgrade (60 munitions).
    Mg42Lmg,
    /// Wehrmacht Panzergrenadiers / OKW Sturmpioneers Panzerschreck AT upgrade (100 munitions).
    Panzerschreck,
    /// US Forces Riflemen M1918A2 BAR Light Machine Gun upgrade (60 munitions).
    Bar,
    /// US Forces Riflemen / Rear Echelon M9 Bazooka AT upgrade (50 munitions).
    Bazooka,
    /// OKW Volksgrenadiers StG 44 (MP44) Assault Rifles upgrade (60 munitions).
    Stg44,
    /// British Infantry Section Bren Light Machine Gun upgrade (45 munitions).
    Bren,
    /// British Infantry Section PIAT Anti-Tank upgrade (50 munitions).
    Piat,
    /// Wehrmacht "Ambush Training" camouflage (`ambush_camouflage` commander passive):
    /// Grenadiers, MG 42 teams and PaK 40 crews camouflage while stationary in cover and
    /// open fire with an ambush bonus ([`crate::AMBUSH_CAMO_COST_MUN`]).
    AmbushCamo,
}

impl SquadUpgrade {
    /// Retail `(manpower, munitions, fuel)` cost for every squad upgrade.
    pub fn cost(self) -> (f32, f32, f32) {
        match self {
            Self::SevenMan => (0.0, 50.0, 0.0),
            Self::QuadFifty => (0.0, crate::stats::QUAD_FIFTY_COST_MUN, 0.0),
            Self::MineSweeper => (0.0, 30.0, 0.0),
            Self::Flamethrower => (0.0, 60.0, 0.0),
            Self::Ptrs => (0.0, 60.0, 0.0),
            Self::Dp28 => (0.0, 75.0, 0.0),
            Self::Mg42Lmg => (0.0, 60.0, 0.0),
            Self::Panzerschreck => (0.0, 100.0, 0.0),
            Self::Bar => (0.0, 60.0, 0.0),
            Self::Bazooka => (0.0, 50.0, 0.0),
            Self::Stg44 => (0.0, 60.0, 0.0),
            Self::Bren => (0.0, 45.0, 0.0),
            Self::Piat => (0.0, 50.0, 0.0),
            Self::AmbushCamo => (0.0, crate::AMBUSH_CAMO_COST_MUN, 0.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SevenMan => "Mobilize Reserves (7-Man)",
            Self::QuadFifty => "M17 Quad .50 AA Mount",
            Self::MineSweeper => "Hazard Removal Package",
            Self::Flamethrower => "Flamethrower Package",
            Self::Ptrs => "PTRS-41 Anti-Tank Rifles",
            Self::Dp28 => "DP-28 Light Machine Guns",
            Self::Mg42Lmg => "LMG 42 Light Machine Gun",
            Self::Panzerschreck => "Panzerschreck Anti-Tank",
            Self::Bar => "M1918A2 BAR",
            Self::Bazooka => "M9 Bazooka",
            Self::Stg44 => "StG 44 Assault Rifles",
            Self::Bren => "Bren Light Machine Gun",
            Self::Piat => "PIAT Anti-Tank",
            Self::AmbushCamo => "Ambush Camouflage",
        }
    }

    /// Retail seconds to fit the upgrade (`upgrade_bag.time_cost.time_seconds`), the same
    /// number [`crate::squad_upgrade_install_secs`] runs the fitting for.
    pub fn install_secs(self) -> f32 {
        crate::squad_upgrade_install_secs(self)
    }

    /// Weapon slots the package needs free and fills
    /// (`required_slot_item_size.required_free_slot_size`).
    pub fn weapon_slots(self) -> u8 {
        match self {
            Self::Ptrs | Self::Dp28 | Self::Stg44 | Self::Panzerschreck => 2,
            up if up.is_droppable_weapon() => 1,
            _ => 0,
        }
    }

    /// Handheld weapons that can lie on the battlefield: one may fall with its carrier, and
    /// any infantry squad with a free slot can pick it up. The Volksgrenadiers' StG 44s
    /// (`slot_item_bag.drop_rate` 0) fill slots as well but never leave the squad.
    pub fn is_droppable_weapon(self) -> bool {
        matches!(
            self,
            Self::Ptrs
                | Self::Flamethrower
                | Self::Mg42Lmg
                | Self::Dp28
                | Self::Panzerschreck
                | Self::Bar
                | Self::Bazooka
                | Self::Bren
                | Self::Piat
        )
    }

    /// Retail `(manpower, munitions, fuel)` for the engineer packages.
    pub fn engineer_package_cost(self) -> Option<(f32, f32, f32)> {
        match self {
            Self::MineSweeper | Self::Flamethrower => Some(self.cost()),
            _ => None,
        }
    }
}

/// A production entry that shares a [`SquadRole`] with the default unit but is its own
/// blueprint (Soviet T-70 light tank, trained at the Tankoviy Battalion Command).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnitVariant {
    /// Soviet T-70M light tank (`t-70m_mp`): 260 MP / 70 fuel, 40 s, from T3.
    T70,
}

impl UnitVariant {
    pub fn faction(self) -> Faction {
        match self {
            Self::T70 => Faction::Soviet,
        }
    }

    /// Combat role the variant fights as.
    pub fn role(self) -> SquadRole {
        match self {
            Self::T70 => SquadRole::LightTank,
        }
    }

    /// Building that trains it (not the role's default building).
    pub fn building(self) -> BuildingKind {
        match self {
            Self::T70 => BuildingKind::MotorPool,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::T70 => "T-70M Light Tank",
        }
    }

    /// Variants a faction trains at `kind`, in card order.
    pub fn for_building(faction: Faction, kind: BuildingKind) -> &'static [UnitVariant] {
        match (faction, kind) {
            (Faction::Soviet, BuildingKind::MotorPool) => &[Self::T70],
            _ => &[],
        }
    }
}

/// Faction HQ research that is not in [`TechUpgrade`]: the Wehrmacht Battle Phases and the
/// US Forces Rifle Command upgrades (`retail-5faction-tech-truth.json`, patch 4.0.24336.0).
///
/// Kept apart from `TechUpgrade` so existing exhaustive matches over that enum still compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FactionTech {
    /// Wehrmacht "Escalate to Battle Phase 1" (`battle_phase_2_mp`, 100 MP / 40 fuel, 45 s):
    /// unlocks the Leichte Mechanisierte Kompanie (T2) and Panzergrenadiers at the HQ.
    BattlePhase1,
    /// Wehrmacht "Escalate to Battle Phase 2" (`battle_phase_3_mp`, 200 MP / 105 fuel, 60 s):
    /// unlocks the Unterstützungspanzer Korps (T3).
    BattlePhase2,
    /// Wehrmacht "Escalate to Battle Phase 3" (`battle_phase_4_mp`, 100 MP / 35 fuel, 60 s):
    /// unlocks the Schwere Panzer Korps (T4).
    BattlePhase3,
    /// US Forces "Weapon Rack Unlock" (`weapon_rack_upgrade_mp`, 150 MP / 15 fuel, 30 s):
    /// Riflemen and Rear Echelons within 28 m of the HQ may take the BAR (60 mun) and
    /// M9 Bazooka (50 mun) from the racks.
    UsfWeaponRacks,
    /// US Forces "Grenade Package" (`rifle_command_grenade_mp`, 100 MP / 15 fuel, 30 s):
    /// Riflemen gain the Mk 2 Frag and M15 smoke grenades.
    UsfGrenades,
}

impl FactionTech {
    pub const ALL: [FactionTech; 5] = [
        Self::BattlePhase1,
        Self::BattlePhase2,
        Self::BattlePhase3,
        Self::UsfWeaponRacks,
        Self::UsfGrenades,
    ];

    /// The army that researches it.
    pub fn faction(self) -> Faction {
        match self {
            Self::BattlePhase1 | Self::BattlePhase2 | Self::BattlePhase3 => Faction::Wehrmacht,
            Self::UsfWeaponRacks | Self::UsfGrenades => Faction::UsForces,
        }
    }

    /// The faction techs `faction`'s HQ offers, in card order.
    pub fn for_faction(faction: Faction) -> &'static [FactionTech] {
        match faction {
            Faction::Wehrmacht => &[Self::BattlePhase1, Self::BattlePhase2, Self::BattlePhase3],
            Faction::UsForces => &[Self::UsfWeaponRacks, Self::UsfGrenades],
            _ => &[],
        }
    }

    /// Retail `(manpower, munitions, fuel)`.
    pub fn cost(self) -> (f32, f32, f32) {
        match self {
            Self::BattlePhase1 => (100.0, 0.0, 40.0),
            Self::BattlePhase2 => (200.0, 0.0, 105.0),
            Self::BattlePhase3 => (100.0, 0.0, 35.0),
            Self::UsfWeaponRacks => (150.0, 0.0, 15.0),
            Self::UsfGrenades => (100.0, 0.0, 15.0),
        }
    }

    /// Retail research seconds.
    pub fn research_secs(self) -> f32 {
        match self {
            Self::BattlePhase1 => 45.0,
            Self::BattlePhase2 | Self::BattlePhase3 => 60.0,
            Self::UsfWeaponRacks | Self::UsfGrenades => 30.0,
        }
    }

    /// Tech that must be finished first.
    pub fn prerequisite(self) -> Option<FactionTech> {
        match self {
            Self::BattlePhase2 => Some(Self::BattlePhase1),
            Self::BattlePhase3 => Some(Self::BattlePhase2),
            _ => None,
        }
    }

    /// Retail upgrade blueprint stem.
    pub fn retail_blueprint(self) -> &'static str {
        match self {
            Self::BattlePhase1 => "battle_phase_2_mp",
            Self::BattlePhase2 => "battle_phase_3_mp",
            Self::BattlePhase3 => "battle_phase_4_mp",
            Self::UsfWeaponRacks => "weapon_rack_upgrade_mp",
            Self::UsfGrenades => "rifle_command_grenade_mp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BattlePhase1 => "Escalate to Battle Phase 1",
            Self::BattlePhase2 => "Escalate to Battle Phase 2",
            Self::BattlePhase3 => "Escalate to Battle Phase 3",
            Self::UsfWeaponRacks => "Weapon Racks (BAR / Bazooka)",
            Self::UsfGrenades => "Grenade Package (Frag / Smoke)",
        }
    }

    /// One-line effect text for a tooltip.
    pub fn description(self) -> &'static str {
        match self {
            Self::BattlePhase1 => {
                "Unlocks the Leichte Mechanisierte Kompanie and Panzergrenadiers at the HQ."
            }
            Self::BattlePhase2 => "Unlocks the Unterstutzungspanzer Korps.",
            Self::BattlePhase3 => "Unlocks the Schwere Panzer Korps.",
            Self::UsfWeaponRacks => {
                "Riflemen and Rear Echelons near the HQ may take the M1918 BAR and M9 Bazooka."
            }
            Self::UsfGrenades => "Riflemen gain the Mk 2 Frag Grenade and M15 Smoke Grenade.",
        }
    }

    /// Retail icon for the research card: the blueprint's `ui_info.icon_name`, a symbol the
    /// live `coh2ui.gfx` atlas exports (`battle_phase_2_mp` shows `..._phase_02`; there is
    /// no `..._phase_01` symbol).
    pub fn icon_symbol(self) -> &'static str {
        BuildingTech::from_faction_tech(self).icon_symbol()
    }
}

/// Whether `faction`'s Headquarters offers a medical research. Retail `AttribArchive.sga`
/// (patch 4.0.24336.0): only the Soviet `hq_mp` lists one (`hq_healing_aura_mp`, Field
/// Infirmary). `german_hq_mp`, `rifle_command_mp`, `west_german_hq_mp` and
/// `british_hq_truck_mp` list none; OKW heal at the Battlegroup HQ
/// ([`BuildingTech::OkwBattlegroupMedics`]).
pub fn faction_has_hq_medics(faction: Faction) -> bool {
    faction == Faction::Soviet
}

/// Every retail base-building research of the five armies, keyed to the building whose
/// card offers it (`ebps` `upgrade_ext.standard_upgrades`, patch 4.0.24336.0).
///
/// [`FactionTech`] and [`TechUpgrade`] stay as they are so existing exhaustive matches still
/// compile; their researches appear here too ([`BuildingTech::as_faction_tech`],
/// [`BuildingTech::as_tech_upgrade`]) and the sim keeps their state where it always was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BuildingTech {
    /// Soviet HQ "Conscript Grenade Package" (`hq_grenade_package_mp`, 150 MP / 15 F, 25 s).
    SovietGrenadePackage,
    /// Soviet HQ "Field Infirmary" (`hq_healing_aura_mp`, 200 MP, 25 s).
    SovietFieldInfirmary,
    /// Soviet T3 Tankoviy Battalion Command "Mobilize Reserves" (`mobilize_reserves_mp`,
    /// 100 MP / 20 F, 25 s). Refused once a Mechanized Armor Kampaneya (T4) is placed
    /// (`required_not required_structure tank_depot_mp`); the T4 grants it for free when it
    /// finishes. Conscripts may then buy the 7-man upgrade; Penal Battalions reinforce 7%
    /// cheaper and gain 20% more veterancy.
    SovietMobilizeReserves,
    /// Wehrmacht "Escalate to Battle Phase 1" (`battle_phase_2_mp`, 100 MP / 40 F, 45 s).
    BattlePhase1,
    /// Wehrmacht "Escalate to Battle Phase 2" (`battle_phase_3_mp`, 200 MP / 105 F, 60 s).
    BattlePhase2,
    /// Wehrmacht "Escalate to Battle Phase 3" (`battle_phase_4_mp`, 100 MP / 35 F, 60 s).
    BattlePhase3,
    /// US Forces HQ "Grenade Package" (`rifle_command_grenade_mp`, 100 MP / 15 F, 30 s).
    UsfGrenades,
    /// US Forces HQ "Weapon Racks" (`weapon_rack_upgrade_mp`, 150 MP / 15 F, 30 s).
    UsfWeaponRacks,
    /// US Forces Platoon Command Post "Mechanized Platoon" (`platoon_command_unlock_mp`,
    /// 50 MP / 20 F, 45 s): unlocks the M5A1 Stuart (and M20, M3 at the post).
    UsfMechanizedPlatoon,
    /// US Forces Company Command Post "Mechanized Company" (`company_command_unlock_mp`,
    /// 50 MP / 20 F, 35 s): unlocks the M15A1 AA Half-track (and the M1 75mm Pack Howitzer).
    UsfMechanizedCompany,
    /// OKW Battlegroup HQ "Field Medics" (`medic_healing_mp`, 50 MP / 10 F, 25 s): the
    /// Battlegroup HQ heals wounded OKW infantry within 22 m.
    OkwBattlegroupMedics,
    /// OKW Battlegroup HQ "Mechanized" (`battle_group_mechanized_mp`, 100 MP / 20 F, 15 s):
    /// unlocks the SdKfz 251/17 Flak Half-track and 251/20 IR Half-track.
    OkwBattlegroupMechanized,
    /// OKW Battlegroup HQ "Retreat Point" (`retreat_point_unlock_upgrade`, 250 MP, 45 s): once
    /// set, OKW squads retreat to the Battlegroup HQ when it is nearer than the HQ. Needs the
    /// Mechanized Regiment HQ built or Panzer Authorization (`required_any_in_list
    /// building_1 / building_2`).
    OkwRetreatPoint,
    /// OKW Mechanized Regiment HQ "Repair Pioneers" (`repair_engineers_mp`, 100 MP / 15 F,
    /// 25 s): the building repairs damaged OKW vehicles within 22 m.
    OkwRepairPioneers,
    /// OKW Schwerer Panzer HQ "Panzer Authorization" (`panzer_authorization_upgrade_mp`,
    /// 100 MP / 30 F, 15 s): unlocks the Panzer IV Ausf. J, the Jagdpanzer IV and the Panther.
    OkwPanzerAuthorization,
    /// British HQ "Platoon Command Post" (`tech_structure_1_mp`, 180 MP / 30 F, 17.5 s).
    BritishPlatoonPost,
    /// British "Company Command Post" (`tech_structure_2_mp`, 280 MP / 115 F, 45 s). Needs a
    /// finished Platoon Command Post and is offered on that post's card (JD's mid-tier rule;
    /// retail lists it on `british_hq_truck_mp` behind `required_structure
    /// british_building_1_mp`, so the HQ path is accepted too).
    BritishCompanyPost,
    /// British HQ "Bolster Squads" (`tommy_increased_squad_size_mp`, 150 MP / 35 F, 30 s,
    /// needs the Platoon Command Post): Infantry Sections and Royal Engineers grow from 4 to
    /// 5 soldiers and their soldiers cost 20% less to reinforce.
    BritishBolsterSquads,
    /// British HQ "Mills Bomb" (`tommy_mills_bomb_mp`, 100 MP / 10 F, 30 s): Infantry
    /// Sections may throw the No. 36M Mills Bomb.
    BritishMillsBomb,
    /// British HQ "Weapon Racks" (`weapon_rack_unlock_mp`, 100 MP / 15 F, 30 s): Bren and PIAT.
    BritishWeaponRacks,
    /// British Platoon Command Post "Requisition AEC Mk. III" (`platoon_aec_research_building_mp`,
    /// 75 MP / 15 F, 30 s): unlocks the AEC Armoured Car at the post. Not exclusive with the
    /// Bofors: both blueprints carry empty `requirements`.
    BritishAecRequisition,
    /// British Platoon Command Post "Requisition Bofors QF 40mm Emplacement"
    /// (`platoon_bofors_research_building_mp`, 75 MP / 15 F, 30 s): Royal Engineers may build
    /// the Bofors.
    BritishBoforsRequisition,
    /// British Company Command Post "Specialization: Hammer" (`company_hammer_building_mp`,
    /// 150 MP / 50 F, 30 s). Locks out Anvil. Unlocks the Comet, the Gammon Bomb, Track
    /// Vehicle (hit enemy vehicles stay spotted) and the Royal Engineers' Emergency War Speed
    /// tune-up (a repaired vehicle moves faster for a while).
    BritishHammerSpec,
    /// British Company Command Post "Specialization: Anvil" (`company_anvil_building_mp`,
    /// 150 MP / 50 F, 30 s). Locks out Hammer. Unlocks the Churchill, the 25-pounder and the
    /// Royal Engineers' Heavy Engineers package ([`CommanderSquadUpgrade::HeavyEngineers`]).
    BritishAnvilSpec,
    /// US Forces "Lieutenant Dispatched" (`lieutenant_dispatched_upgrade_mp`, 250 MP / 35 F,
    /// 55 s). Retail lists it on the inert Platoon Command Post (`armored_rifle_command_mp`)
    /// card: the base structure activates itself, no Rear Echelon builds it. The sim offers
    /// it on the Rifle Command (the inert posts are not sim buildings): finishing it raises
    /// the finished Platoon Command Post ([`BuildingKind::Barracks`]) beside the HQ and the
    /// Lieutenant walks out.
    UsfActivatePlatoon,
    /// US Forces "Captain Dispatched" (`captain_dispatched_upgrade_mp`, 250 MP / 35 F, 55 s):
    /// raises the Company Command Post ([`BuildingKind::SupportDepot`]) and sends the Captain.
    UsfActivateCompany,
    /// US Forces "Major Dispatched" (`major_dispatched_upgrade_mp`, 190 MP / 120 F, 60 s):
    /// raises the Battalion Command Post ([`BuildingKind::MotorPool`]) and sends the Major.
    /// Retail `required_any_in_list`: Lieutenant and Captain, or Lieutenant and Mechanized
    /// Platoon, or Captain and Mechanized Company.
    UsfActivateBattalion,
}

impl BuildingTech {
    pub const ALL: [BuildingTech; 27] = [
        Self::SovietGrenadePackage,
        Self::SovietFieldInfirmary,
        Self::SovietMobilizeReserves,
        Self::BattlePhase1,
        Self::BattlePhase2,
        Self::BattlePhase3,
        Self::UsfGrenades,
        Self::UsfWeaponRacks,
        Self::UsfActivatePlatoon,
        Self::UsfActivateCompany,
        Self::UsfActivateBattalion,
        Self::UsfMechanizedPlatoon,
        Self::UsfMechanizedCompany,
        Self::OkwBattlegroupMedics,
        Self::OkwBattlegroupMechanized,
        Self::OkwRetreatPoint,
        Self::OkwRepairPioneers,
        Self::OkwPanzerAuthorization,
        Self::BritishPlatoonPost,
        Self::BritishCompanyPost,
        Self::BritishBolsterSquads,
        Self::BritishMillsBomb,
        Self::BritishWeaponRacks,
        Self::BritishAecRequisition,
        Self::BritishBoforsRequisition,
        Self::BritishHammerSpec,
        Self::BritishAnvilSpec,
    ];

    /// The army that researches it.
    pub fn faction(self) -> Faction {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage | T::SovietFieldInfirmary | T::SovietMobilizeReserves => {
                Faction::Soviet
            }
            T::BattlePhase1 | T::BattlePhase2 | T::BattlePhase3 => Faction::Wehrmacht,
            T::UsfGrenades
            | T::UsfWeaponRacks
            | T::UsfActivatePlatoon
            | T::UsfActivateCompany
            | T::UsfActivateBattalion
            | T::UsfMechanizedPlatoon
            | T::UsfMechanizedCompany => Faction::UsForces,
            T::OkwBattlegroupMedics
            | T::OkwBattlegroupMechanized
            | T::OkwRetreatPoint
            | T::OkwRepairPioneers
            | T::OkwPanzerAuthorization => Faction::Okw,
            T::BritishPlatoonPost
            | T::BritishCompanyPost
            | T::BritishBolsterSquads
            | T::BritishMillsBomb
            | T::BritishWeaponRacks
            | T::BritishAecRequisition
            | T::BritishBoforsRequisition
            | T::BritishHammerSpec
            | T::BritishAnvilSpec => Faction::British,
        }
    }

    /// The base building whose card offers it. British Platoon Command Post is the sim's
    /// [`BuildingKind::Barracks`], the Company Command Post its [`BuildingKind::MotorPool`];
    /// OKW Battlegroup HQ is `Barracks`, Mechanized Regiment HQ `SupportDepot`, Schwerer Panzer
    /// HQ `MotorPool`; US Forces Platoon / Company Command Posts are `Barracks` / `SupportDepot`.
    pub fn owner_building(self) -> BuildingKind {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage
            | T::SovietFieldInfirmary
            | T::BattlePhase1
            | T::BattlePhase2
            | T::BattlePhase3
            | T::UsfGrenades
            | T::UsfWeaponRacks
            | T::UsfActivatePlatoon
            | T::UsfActivateCompany
            | T::UsfActivateBattalion
            | T::BritishPlatoonPost
            | T::BritishBolsterSquads
            | T::BritishMillsBomb
            | T::BritishWeaponRacks => BuildingKind::Hq,
            T::SovietMobilizeReserves | T::OkwPanzerAuthorization => BuildingKind::MotorPool,
            T::UsfMechanizedPlatoon
            | T::OkwBattlegroupMedics
            | T::OkwBattlegroupMechanized
            | T::OkwRetreatPoint
            | T::BritishCompanyPost
            | T::BritishAecRequisition
            | T::BritishBoforsRequisition => BuildingKind::Barracks,
            T::UsfMechanizedCompany | T::OkwRepairPioneers => BuildingKind::SupportDepot,
            T::BritishHammerSpec | T::BritishAnvilSpec => BuildingKind::MotorPool,
        }
    }

    /// Whether a research started from a `kind` building is accepted: its owner building,
    /// plus the HQ for the British Company Command Post (where the retail file lists it).
    pub fn researchable_at(self, kind: BuildingKind) -> bool {
        kind == self.owner_building()
            || (self == Self::BritishCompanyPost && kind == BuildingKind::Hq)
            // BUG-256 (M68): the Major is called from the HQ or either command post.
            || (self == Self::UsfActivateBattalion
                && matches!(kind, BuildingKind::Barracks | BuildingKind::SupportDepot))
    }

    /// The research that locks this one out (retail `required_entity_upgrade` /
    /// `required_player_upgrade` with `is_present: false`). Only Hammer and Anvil exclude each
    /// other; the AEC and Bofors requisitions have empty `requirements` and stack.
    pub fn exclusive_with(self) -> Option<BuildingTech> {
        match self {
            Self::BritishHammerSpec => Some(Self::BritishAnvilSpec),
            Self::BritishAnvilSpec => Some(Self::BritishHammerSpec),
            _ => None,
        }
    }

    /// The US Forces command post this research activates beside the HQ
    /// ([`BuildingTech::UsfActivatePlatoon`] and its two siblings), with its officer.
    pub fn usf_activated_post(self) -> Option<(BuildingKind, &'static str)> {
        match self {
            Self::UsfActivatePlatoon => Some((BuildingKind::Barracks, "lieutenant_squad_mp")),
            Self::UsfActivateCompany => Some((BuildingKind::SupportDepot, "captain_squad_mp")),
            Self::UsfActivateBattalion => Some((BuildingKind::MotorPool, "major_squad_mp")),
            _ => None,
        }
    }

    /// The activation research that raises US Forces post `kind` (Barracks: Platoon, Support
    /// Depot: Company, Motor Pool or Tank Depot: Battalion).
    pub fn usf_activation_for(kind: BuildingKind) -> Option<BuildingTech> {
        match kind {
            BuildingKind::Barracks => Some(Self::UsfActivatePlatoon),
            BuildingKind::SupportDepot => Some(Self::UsfActivateCompany),
            BuildingKind::MotorPool | BuildingKind::TankDepot => Some(Self::UsfActivateBattalion),
            _ => None,
        }
    }

    /// Research that must be finished first.
    pub fn prerequisite(self) -> Option<BuildingTech> {
        match self {
            Self::BattlePhase2 => Some(Self::BattlePhase1),
            Self::BattlePhase3 => Some(Self::BattlePhase2),
            Self::BritishCompanyPost | Self::BritishBolsterSquads => Some(Self::BritishPlatoonPost),
            _ => None,
        }
    }

    /// Retail `(manpower, munitions, fuel)` (`upgrade_bag.time_cost.cost`).
    pub fn cost(self) -> (f32, f32, f32) {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage => (150.0, 0.0, 15.0),
            T::SovietFieldInfirmary => (200.0, 0.0, 0.0),
            T::SovietMobilizeReserves => (100.0, 0.0, 20.0),
            T::BattlePhase1 => (100.0, 0.0, 40.0),
            T::BattlePhase2 => (200.0, 0.0, 105.0),
            T::BattlePhase3 => (100.0, 0.0, 35.0),
            T::UsfGrenades => (100.0, 0.0, 15.0),
            T::UsfWeaponRacks => (150.0, 0.0, 15.0),
            T::UsfMechanizedPlatoon | T::UsfMechanizedCompany => (50.0, 0.0, 20.0),
            T::UsfActivatePlatoon | T::UsfActivateCompany => (250.0, 0.0, 35.0),
            T::UsfActivateBattalion => (190.0, 0.0, 120.0),
            T::OkwBattlegroupMedics => (50.0, 0.0, 10.0),
            T::OkwBattlegroupMechanized => (100.0, 0.0, 20.0),
            T::OkwRetreatPoint => (250.0, 0.0, 0.0),
            T::OkwRepairPioneers => (100.0, 0.0, 15.0),
            T::OkwPanzerAuthorization => (100.0, 0.0, 30.0),
            T::BritishPlatoonPost => (180.0, 0.0, 30.0),
            T::BritishCompanyPost => (280.0, 0.0, 115.0),
            T::BritishBolsterSquads => (150.0, 0.0, 35.0),
            T::BritishMillsBomb => (100.0, 0.0, 10.0),
            T::BritishWeaponRacks => (100.0, 0.0, 15.0),
            T::BritishAecRequisition | T::BritishBoforsRequisition => (75.0, 0.0, 15.0),
            T::BritishHammerSpec | T::BritishAnvilSpec => (150.0, 0.0, 50.0),
        }
    }

    /// Retail research seconds (`upgrade_bag.time_cost.time_seconds`).
    pub fn research_secs(self) -> f32 {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage | T::SovietFieldInfirmary | T::SovietMobilizeReserves => 25.0,
            T::BattlePhase1 => 45.0,
            T::BattlePhase2 | T::BattlePhase3 => 60.0,
            T::UsfGrenades | T::UsfWeaponRacks => 30.0,
            T::UsfMechanizedPlatoon => 45.0,
            T::UsfMechanizedCompany => 35.0,
            T::UsfActivatePlatoon | T::UsfActivateCompany => 55.0,
            T::UsfActivateBattalion => 60.0,
            T::OkwBattlegroupMedics | T::OkwRepairPioneers => 25.0,
            T::OkwBattlegroupMechanized | T::OkwPanzerAuthorization => 15.0,
            T::OkwRetreatPoint => 45.0,
            T::BritishPlatoonPost => 17.5,
            T::BritishCompanyPost => 45.0,
            T::BritishBolsterSquads
            | T::BritishMillsBomb
            | T::BritishWeaponRacks
            | T::BritishAecRequisition
            | T::BritishBoforsRequisition
            | T::BritishHammerSpec
            | T::BritishAnvilSpec => 30.0,
        }
    }

    /// Archive path of the retail upgrade blueprint.
    pub fn retail_path(self) -> &'static str {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage => "attrib/upgrade/soviet/research/hq_grenade_package_mp.rgd",
            T::SovietFieldInfirmary => "attrib/upgrade/soviet/research/hq_healing_aura_mp.rgd",
            T::SovietMobilizeReserves => "attrib/upgrade/soviet/research/mobilize_reserves_mp.rgd",
            T::BattlePhase1 => "attrib/upgrade/german/research/battle_phase_2_mp.rgd",
            T::BattlePhase2 => "attrib/upgrade/german/research/battle_phase_3_mp.rgd",
            T::BattlePhase3 => "attrib/upgrade/german/research/battle_phase_4_mp.rgd",
            T::UsfGrenades => "attrib/upgrade/aef/research/rifle_command_grenade_mp.rgd",
            T::UsfWeaponRacks => "attrib/upgrade/aef/research/weapon_rack_upgrade_mp.rgd",
            T::UsfMechanizedPlatoon => "attrib/upgrade/aef/research/platoon_command_unlock_mp.rgd",
            T::UsfMechanizedCompany => "attrib/upgrade/aef/research/company_command_unlock_mp.rgd",
            T::UsfActivatePlatoon => {
                "attrib/upgrade/aef/research/lieutenant_dispatched_upgrade_mp.rgd"
            }
            T::UsfActivateCompany => {
                "attrib/upgrade/aef/research/captain_dispatched_upgrade_mp.rgd"
            }
            T::UsfActivateBattalion => {
                "attrib/upgrade/aef/research/major_dispatched_upgrade_mp.rgd"
            }
            T::OkwBattlegroupMedics => "attrib/upgrade/west_german/research/medic_healing_mp.rgd",
            T::OkwBattlegroupMechanized => {
                "attrib/upgrade/west_german/research/battle_group_mechanized_mp.rgd"
            }
            T::OkwRetreatPoint => {
                "attrib/upgrade/west_german/research/retreat_point_unlock_upgrade.rgd"
            }
            T::OkwRepairPioneers => "attrib/upgrade/west_german/research/repair_engineers_mp.rgd",
            T::OkwPanzerAuthorization => {
                "attrib/upgrade/west_german/research/panzer_authorization_upgrade_mp.rgd"
            }
            T::BritishPlatoonPost => "attrib/upgrade/british/research/tech_structure_1_mp.rgd",
            T::BritishCompanyPost => "attrib/upgrade/british/research/tech_structure_2_mp.rgd",
            T::BritishBolsterSquads => {
                "attrib/upgrade/british/research/tommy_increased_squad_size_mp.rgd"
            }
            T::BritishMillsBomb => "attrib/upgrade/british/research/tommy_mills_bomb_mp.rgd",
            T::BritishWeaponRacks => "attrib/upgrade/british/items/weapon_rack_unlock_mp.rgd",
            T::BritishAecRequisition => {
                "attrib/upgrade/british/research/platoon_aec_research_building_mp.rgd"
            }
            T::BritishBoforsRequisition => {
                "attrib/upgrade/british/research/platoon_bofors_research_building_mp.rgd"
            }
            T::BritishHammerSpec => {
                "attrib/upgrade/british/research/company_hammer_building_mp.rgd"
            }
            T::BritishAnvilSpec => "attrib/upgrade/british/research/company_anvil_building_mp.rgd",
        }
    }

    /// Retail upgrade blueprint stem (`hq_healing_aura_mp`).
    pub fn retail_blueprint(self) -> &'static str {
        let file = self.retail_path().rsplit('/').next().unwrap_or("");
        file.strip_suffix(".rgd").unwrap_or(file)
    }

    /// The retail building blueprint whose `upgrade_ext.standard_upgrades` lists it.
    pub fn retail_offering_ebps(self) -> &'static str {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage | T::SovietFieldInfirmary => {
                "attrib/ebps/races/soviet/buildings/base_building/hq/hq_mp.rgd"
            }
            T::SovietMobilizeReserves => {
                "attrib/ebps/races/soviet/buildings/base_building/motorpool_mp.rgd"
            }
            T::BattlePhase1 | T::BattlePhase2 | T::BattlePhase3 => {
                "attrib/ebps/races/german/buildings/base_building/hq/german_hq_mp.rgd"
            }
            T::UsfGrenades | T::UsfWeaponRacks => {
                "attrib/ebps/races/aef/buildings/base_building/rifle_command_mp.rgd"
            }
            T::UsfMechanizedPlatoon | T::UsfActivatePlatoon => {
                "attrib/ebps/races/aef/buildings/base_building/armored_rifle_command_mp.rgd"
            }
            T::UsfMechanizedCompany | T::UsfActivateCompany => {
                "attrib/ebps/races/aef/buildings/base_building/company_weapons_pool_mp.rgd"
            }
            T::UsfActivateBattalion => {
                "attrib/ebps/races/aef/buildings/base_building/armor_command_mp.rgd"
            }
            T::OkwBattlegroupMedics | T::OkwBattlegroupMechanized | T::OkwRetreatPoint => {
                "attrib/ebps/races/west_german/buildings/base_building/heavy_armor_support_mp.rgd"
            }
            T::OkwRepairPioneers => {
                "attrib/ebps/races/west_german/buildings/base_building/light_armor_support_mp.rgd"
            }
            T::OkwPanzerAuthorization => {
                "attrib/ebps/races/west_german/buildings/base_building/infantry_support_mp.rgd"
            }
            T::BritishPlatoonPost
            | T::BritishCompanyPost
            | T::BritishBolsterSquads
            | T::BritishMillsBomb
            | T::BritishWeaponRacks => {
                "attrib/ebps/races/british/buildings/base_building/british_hq/british_hq_truck_mp.rgd"
            }
            T::BritishAecRequisition | T::BritishBoforsRequisition => {
                "attrib/ebps/races/british/buildings/base_building/british_building_1_mp.rgd"
            }
            T::BritishHammerSpec | T::BritishAnvilSpec => {
                "attrib/ebps/races/british/buildings/base_building/british_building_2_mp.rgd"
            }
        }
    }

    pub fn label(self) -> &'static str {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage => "Conscript Grenade Package",
            T::SovietFieldInfirmary => "Field Infirmary",
            T::SovietMobilizeReserves => "Mobilize Reserves",
            T::BattlePhase1 => "Escalate to Battle Phase 1",
            T::BattlePhase2 => "Escalate to Battle Phase 2",
            T::BattlePhase3 => "Escalate to Battle Phase 3",
            T::UsfGrenades => "Grenade Package (Frag / Smoke)",
            T::UsfWeaponRacks => "Weapon Racks (BAR / Bazooka)",
            T::UsfMechanizedPlatoon => "Mechanized Platoon",
            T::UsfMechanizedCompany => "Mechanized Company",
            T::UsfActivatePlatoon => "Platoon Command Post (Lieutenant)",
            T::UsfActivateCompany => "Company Command Post (Captain)",
            T::UsfActivateBattalion => "Battalion Command Post (Major)",
            T::OkwBattlegroupMedics => "Field Medics",
            T::OkwBattlegroupMechanized => "Battlegroup Mechanized",
            T::OkwRetreatPoint => "Retreat Point",
            T::OkwRepairPioneers => "Repair Pioneers",
            T::OkwPanzerAuthorization => "Panzer Authorization",
            T::BritishPlatoonPost => "Platoon Command Post",
            T::BritishCompanyPost => "Company Command Post",
            T::BritishBolsterSquads => "Bolster Squads",
            T::BritishMillsBomb => "Mills Bomb",
            T::BritishWeaponRacks => "Weapon Racks (Bren / PIAT)",
            T::BritishAecRequisition => "Requisition AEC Mk. III 75mm Armored Car",
            T::BritishBoforsRequisition => "Requisition Bofors QF 40mm Emplacement",
            T::BritishHammerSpec => "Specialization: Hammer",
            T::BritishAnvilSpec => "Specialization: Anvil",
        }
    }

    /// One-line effect text for a tooltip.
    pub fn description(self) -> &'static str {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage => "Conscripts gain Molotov Cocktails and RPG-43 AT grenades.",
            T::SovietFieldInfirmary => {
                "Medics at the Regimental Field Headquarters treat nearby injured infantry."
            }
            T::SovietMobilizeReserves => {
                "Conscripts may upgrade to 7 men; Penal Battalions reinforce cheaper and gain veterancy faster."
            }
            T::BattlePhase1 => {
                "Unlocks the Leichte Mechanisierte Kompanie and Panzergrenadiers at the HQ."
            }
            T::BattlePhase2 => "Unlocks the Unterstutzungspanzer Korps.",
            T::BattlePhase3 => "Unlocks the Schwere Panzer Korps.",
            T::UsfGrenades => "Riflemen gain the Mk 2 Frag Grenade and M15 Smoke Grenade.",
            T::UsfWeaponRacks => {
                "Riflemen and Rear Echelons near the HQ may take the M1918 BAR and M9 Bazooka."
            }
            T::UsfMechanizedPlatoon => "Unlocks the M5A1 Stuart at the Platoon Command Post.",
            T::UsfMechanizedCompany => {
                "Unlocks the M15A1 AA Half-track at the Company Command Post."
            }
            T::UsfActivatePlatoon => {
                "Activates the Platoon Command Post beside the HQ and dispatches the Lieutenant."
            }
            T::UsfActivateCompany => {
                "Activates the Company Command Post beside the HQ and dispatches the Captain."
            }
            T::UsfActivateBattalion => {
                "Activates the Battalion Command Post beside the HQ and dispatches the Major."
            }
            T::OkwBattlegroupMedics => {
                "The Battlegroup Headquarters heals wounded infantry within 22 m."
            }
            T::OkwBattlegroupMechanized => "Unlocks the SdKfz 251/17 Flak Half-track.",
            T::OkwRetreatPoint => "Retreating squads fall back to the Battlegroup Headquarters.",
            T::OkwRepairPioneers => {
                "The Mechanized Regiment Headquarters repairs damaged vehicles within 22 m."
            }
            T::OkwPanzerAuthorization => {
                "Unlocks the Panzer IV Ausf. J, the Jagdpanzer IV and the Panther."
            }
            T::BritishPlatoonPost => {
                "Raises the Platoon Command Post: Royal Engineers, Vickers, Universal Carrier."
            }
            T::BritishCompanyPost => {
                "Raises the Company Command Post: Cromwell, Centaur, Sherman Firefly, 17-pounder."
            }
            T::BritishBolsterSquads => {
                "Infantry Sections and Royal Engineers grow to 5 soldiers and reinforce cheaper."
            }
            T::BritishMillsBomb => "Infantry Sections may throw the No. 36M Mills Bomb.",
            T::BritishWeaponRacks => {
                "Infantry Sections and Royal Engineers near the HQ may equip the Bren and PIAT."
            }
            T::BritishAecRequisition => "Allows requisition of the AEC Mk. III 75mm Armored Car.",
            T::BritishBoforsRequisition => "Allows requisition of the Bofors QF 40mm Emplacement.",
            T::BritishHammerSpec => {
                "Mobility and firepower: Comet, Gammon Bomb, Track Vehicle, Emergency War Speed. Locks out Anvil."
            }
            T::BritishAnvilSpec => {
                "Defence and armour: Churchill, 25-pounder, Heavy Engineers. Locks out Hammer."
            }
        }
    }

    /// Retail `ui_info.icon_name`, each a symbol of the live `coh2ui.gfx` atlas.
    pub fn icon_symbol(self) -> &'static str {
        use BuildingTech as T;
        match self {
            T::SovietGrenadePackage => "Icons_upgrades_icon_upgrade_soviet_grenade_package",
            T::SovietFieldInfirmary => "Icons_upgrades_icon_upgrade_soviet_hq_medic",
            T::SovietMobilizeReserves => "Icons_upgrades_conscript_squad_size",
            T::BattlePhase1 => "Icons_research_german_battle_phase_02",
            T::BattlePhase2 => "Icons_research_german_battle_phase_03",
            T::BattlePhase3 => "Icons_research_german_battle_phase_04",
            T::UsfGrenades => "Icons_abilities_ability_aef_mk2_pinapple_grenade",
            T::UsfWeaponRacks => "Icons_upgrades_aef_weapon_rack",
            T::UsfMechanizedPlatoon => "Icons_upgrades_icon_upgrade_aef_mechanized_platoon_command",
            T::UsfMechanizedCompany => "Icons_upgrades_icon_upgrade_aef_mechanized_company_command",
            // Retail `ui_info.icon_name` is the officer portrait (`Icons_units_unit_aef_officer_*`);
            // the card shows the post it activates, an icon the HUD already preloads.
            T::UsfActivatePlatoon => "Icons_buildings_building_aef_lieutenant_building",
            T::UsfActivateCompany => "Icons_buildings_building_aef_captain_building",
            T::UsfActivateBattalion => "Icons_buildings_building_aef_major_building",
            T::OkwBattlegroupMedics => "Icons_upgrades_icon_upgrade_german_bunker_medic",
            T::OkwBattlegroupMechanized => {
                "Icons_upgrades_icon_upgrade_west_german_mechanized_battlegroup_new"
            }
            T::OkwRetreatPoint => "Icons_abilities_ability_west_german_retreat_point_unlock",
            T::OkwRepairPioneers => "Icons_upgrades_icon_upgrade_west_german_repair_pioneer",
            T::OkwPanzerAuthorization => "Icons_upgrades_panzer_auth_2",
            T::BritishPlatoonPost => "Icons_buildings_building_british_building_1",
            T::BritishCompanyPost => "Icons_buildings_building_british_building_2",
            T::BritishBolsterSquads => "Icons_abilities_ability_british_increase_squad_size",
            T::BritishMillsBomb => "Icons_abilities_ability_british_mills_grenade",
            T::BritishWeaponRacks => "Icons_upgrades_icon_upgrade_british_weapon_racks",
            T::BritishAecRequisition => "Icons_vehicles_vehicle_british_mkiii_armored_car",
            T::BritishBoforsRequisition => "Icons_buildings_building_british_bofors",
            T::BritishHammerSpec => "Icons_upgrades_icon_upgrade_british_hq_spec_a",
            T::BritishAnvilSpec => "Icons_upgrades_icon_upgrade_british_hq_spec_b",
        }
    }

    /// Retail squad blueprints (`sbps` stems) whose `squad_requirement_ext` needs this research.
    pub fn unlocks_sbps(self) -> &'static [&'static str] {
        use BuildingTech as T;
        match self {
            T::UsfMechanizedPlatoon => &["m5a1_stuart_squad_mp", "m20_utility_car_squad_mp"],
            T::UsfMechanizedCompany => &[
                "m15a1_aa_halftrack_squad_mp",
                "m1_75mm_pack_howitzer_squad_mp",
            ],
            T::OkwBattlegroupMechanized => &[
                "sdkfz_251_17_flak_halftrack_squad_mp",
                "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
            ],
            // Archive `squad_requirement_ext`: the Pz IV J, Jagdpanzer IV and Panther need
            // `panzer_authorization_upgrade_mp`. The King Tiger is a call-in with a rule of
            // its own ([`crate::base::king_tiger_call_in`]).
            T::OkwPanzerAuthorization => &[
                "panzer_iv_ausf_j_battle_group_mp",
                "jagdpanzer_tank_destroyer_squad_mp",
                "panther_ausf_g_squad_mp",
            ],
            T::BritishAecRequisition => &["aec_armoured_car_squad_mp"],
            // BUG-464 (M82, JD's rule; retail trains them from the HQ truck at Tier 0).
            T::BritishPlatoonPost => &["sapper_squad_mp"],
            T::BritishHammerSpec => &["comet_tank_squad_mp"],
            T::BritishAnvilSpec => &[
                "churchill_default_squad_mp",
                "brit_25_pounder_howitzer_squad_mp",
            ],
            _ => &[],
        }
    }

    /// The [`FactionTech`] this research is, for the Wehrmacht Battle Phases and the US
    /// Forces HQ researches.
    pub fn as_faction_tech(self) -> Option<FactionTech> {
        match self {
            Self::BattlePhase1 => Some(FactionTech::BattlePhase1),
            Self::BattlePhase2 => Some(FactionTech::BattlePhase2),
            Self::BattlePhase3 => Some(FactionTech::BattlePhase3),
            Self::UsfWeaponRacks => Some(FactionTech::UsfWeaponRacks),
            Self::UsfGrenades => Some(FactionTech::UsfGrenades),
            _ => None,
        }
    }

    pub fn from_faction_tech(tech: FactionTech) -> Self {
        match tech {
            FactionTech::BattlePhase1 => Self::BattlePhase1,
            FactionTech::BattlePhase2 => Self::BattlePhase2,
            FactionTech::BattlePhase3 => Self::BattlePhase3,
            FactionTech::UsfWeaponRacks => Self::UsfWeaponRacks,
            FactionTech::UsfGrenades => Self::UsfGrenades,
        }
    }

    /// The [`TechUpgrade`] this research is, for the Soviet HQ and British HQ researches.
    pub fn as_tech_upgrade(self) -> Option<TechUpgrade> {
        match self {
            Self::SovietGrenadePackage => Some(TechUpgrade::Molotov),
            Self::SovietFieldInfirmary => Some(TechUpgrade::FieldMedics),
            Self::BritishPlatoonPost => Some(TechUpgrade::BritishPlatoonPost),
            Self::BritishCompanyPost => Some(TechUpgrade::BritishCompanyPost),
            Self::BritishWeaponRacks => Some(TechUpgrade::BritishWeaponRacks),
            _ => None,
        }
    }

    /// The research a [`TechUpgrade`] stands for in `faction`'s army (`None` when that army
    /// has no such research: Field Medics outside the Soviet HQ, British posts elsewhere).
    pub fn from_tech_upgrade(upgrade: TechUpgrade, faction: Faction) -> Option<Self> {
        let tech = match upgrade.canonical() {
            TechUpgrade::Molotov | TechUpgrade::AtGrenades => Self::SovietGrenadePackage,
            TechUpgrade::FieldMedics => Self::SovietFieldInfirmary,
            TechUpgrade::BritishPlatoonPost => Self::BritishPlatoonPost,
            TechUpgrade::BritishCompanyPost => Self::BritishCompanyPost,
            TechUpgrade::BritishWeaponRacks => Self::BritishWeaponRacks,
        };
        (tech.faction() == faction).then_some(tech)
    }

    /// Every research `faction` offers, in card order.
    pub fn for_faction(faction: Faction) -> impl Iterator<Item = BuildingTech> {
        Self::ALL
            .into_iter()
            .filter(move |t| t.faction() == faction)
    }
}

/// The researches `faction`'s `kind` building offers on its card, in card order. The
/// British Company Command Post sits on the Platoon Command Post card.
pub fn building_techs(faction: Faction, kind: BuildingKind) -> Vec<BuildingTech> {
    let own = BuildingTech::for_faction(faction).filter(|&t| t.owner_building() == kind);
    // BUG-256 (M68): the Platoon and Company posts carry the Major too, after their own
    // researches so those keep their hotkeys (Mechanized stays on Z).
    let shared = BuildingTech::for_faction(faction).filter(|&t| {
        t.owner_building() != kind
            && t == BuildingTech::UsfActivateBattalion
            && t.researchable_at(kind)
    });
    own.chain(shared).collect()
}

/// The base research a retail roster unit needs besides its building and [`FactionTech`]
/// (M5A1 Stuart: Mechanized Platoon; Panther: Panzer Authorization).
pub fn roster_unit_building_tech(sbps: &str) -> Option<BuildingTech> {
    BuildingTech::ALL
        .into_iter()
        .find(|t| t.unlocks_sbps().contains(&sbps))
}

/// Per-squad upgrades a commander passive (or a base specialization) unlocks, that are
/// not in [`SquadUpgrade`] (kept as is so existing exhaustive matches still compile).
/// Costs are the retail `upgrade_bag.time_cost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CommanderSquadUpgrade {
    /// Soviet "Conscript Assault Package" (`conscript_assault_package_ingame`, 60 mun, 30 s):
    /// four PPSh-41 SMGs replace rifles. Excludes PTRS and the 7-man upgrade.
    ConscriptPpsh,
    /// Soviet "Conscript PTRS Package" (`conscript_ptrs_package`, 75 mun, 35 s): PTRS-41 AT
    /// rifles. Excludes PPSh and the 7-man upgrade.
    ConscriptPtrs,
    /// Wehrmacht "Jaeger Light Infantry" (Milestone 64, [`crate::commanders::commander_weapon_packages`]): Grenadiers'
    /// `light_infantry_package` (60 mun, 30 s, supply): two `jaeger_g43_rifle_mp` in one
    /// slot, received accuracy x0.9, excludes the LMG 42; Panzergrenadiers'
    /// `light_infantry_panzergren_package` (50 mun, two free slots, supply): three
    /// `jaeger_panzergren_g43_rifle_mp` in two slots, sight x1.2; Stormtroopers'
    /// `light_infantry_stormtrooper_package` (60 mun): three in no slot, sight x1.2.
    JaegerG43,
    /// OKW "Infrared StG44 Package" (`waffen_infrared_stg44`, 60 mun, 45 s): Obersoldaten
    /// StG 44s with infrared scopes (detect camouflage within 25 m, strong against cover).
    InfraredStg44,
    /// OKW "Assault Package" (`volks_cqc_upgrade`, 45 mun, 45 s): Volksgrenadier MP40s.
    /// Excludes the StG 44.
    VolksMp40,
    /// OKW "Thorough Salvage" (`volks_repair_upgrade_mp`, 20 mun, 25 s): Volksgrenadiers
    /// may repair vehicles.
    VolksRepairKit,
    /// OKW "Panzer Commander" (`tank_commander`, 30 mun, 45 s): Panzer IV, Panther and King
    /// Tiger gain a hatch commander who surveys the field (sight x1.15).
    PanzerCommander,
    /// Wehrmacht "Spotting Scope" (`vehicles_optics`, 30 mun, 20 s): a vehicle that stands
    /// still sees twice as far (retail vehicle `sight_radius_modifier` x2.0 behind
    /// `required_in_state not_moving`).
    SpottingScope,
    /// US Forces "M1919A6 Light Machine Gun" (`aef_weapon_rack_m1919_lmg`, 70 mun): Riflemen
    /// near the Rifle Command pick it up from the commander's weapon rack.
    RiflemenM1919,
    /// US Forces "Urban Assault Kits" (`rear_echelon_grenade_launcher_commander_mp`, 60 mun,
    /// 20 s): Rear Echelon rifle grenade launchers.
    RearEchelonRifleGrenade,
    /// British Anvil "Heavy Engineers" (`sappers_heavy_squad_mp`, 60 mun, 30 s, supply;
    /// Milestone 64, [`crate::commanders::commander_weapon_packages`]): one soldier carries the Vickers K
    /// (`infantry_vickers_k_machine_gun_mp`), +0.25 armour, `construction_rate` x2. The
    /// Vickers K fills one weapon slot: a JD-approved fix of the retail item's missing
    /// `slot_size` (BUG-218).
    HeavyEngineers,
    /// US Forces Captain field upgrade "M1918A2 BAR" (retail `lieutenant_bar_mp`, listed on
    /// `captain_squad_mp`: the retail names are swapped; 60 mun, 20 s, friendly territory,
    /// one weapon slot, once). His second slot can still take a Weapon Rack BAR or Bazooka.
    CaptainBar,
    /// US Forces Lieutenant field upgrade "M9 Bazooka" (retail `captain_bazooka_upgrade_mp`,
    /// listed on `lieutenant_squad_mp`; 50 mun, 30 s, friendly territory, one weapon slot, once).
    LieutenantBazooka,
    /// Paratrooper "M1919A6 LMGs" (`paratrooper_m1919a6_lmg_mp`, 120 mun, 50 s, two LMGs in
    /// two slots). With one slot free the squad buys `paratrooper_m1919a6_lmg_1_mp` instead:
    /// one LMG for 60 mun, 25 s ([`CommanderSquadUpgrade::cost_for_free_slots`]).
    ParatrooperM1919,
    /// Paratrooper "M1A1 Thompson SMGs" (`paratrooper_thompson_sub_machine_gun_upgrade_mp`,
    /// 90 mun, 45 s, two slots).
    ParatrooperThompson,
    /// Paratrooper "M9 Bazookas" (`paratrooper_bazooka_upgrade_mp`, 100 mun, 40 s, two
    /// bazookas in two slots).
    ParatrooperBazooka,
}

impl CommanderSquadUpgrade {
    pub const ALL: [CommanderSquadUpgrade; 16] = [
        Self::ConscriptPpsh,
        Self::ConscriptPtrs,
        Self::JaegerG43,
        Self::InfraredStg44,
        Self::VolksMp40,
        Self::VolksRepairKit,
        Self::PanzerCommander,
        Self::SpottingScope,
        Self::RiflemenM1919,
        Self::RearEchelonRifleGrenade,
        Self::HeavyEngineers,
        Self::CaptainBar,
        Self::LieutenantBazooka,
        Self::ParatrooperM1919,
        Self::ParatrooperThompson,
        Self::ParatrooperBazooka,
    ];

    pub fn faction(self) -> Faction {
        match self {
            Self::ConscriptPpsh | Self::ConscriptPtrs => Faction::Soviet,
            Self::JaegerG43 | Self::SpottingScope => Faction::Wehrmacht,
            Self::InfraredStg44
            | Self::VolksMp40
            | Self::VolksRepairKit
            | Self::PanzerCommander => Faction::Okw,
            Self::RiflemenM1919
            | Self::RearEchelonRifleGrenade
            | Self::CaptainBar
            | Self::LieutenantBazooka
            | Self::ParatrooperM1919
            | Self::ParatrooperThompson
            | Self::ParatrooperBazooka => Faction::UsForces,
            Self::HeavyEngineers => Faction::British,
        }
    }

    /// Retail upgrade (or weapon-rack) blueprint the purchase stands for.
    pub fn retail_path(self) -> &'static str {
        match self {
            Self::ConscriptPpsh => {
                "attrib/upgrade/soviet/commander/passive/conscript_assault_package_ingame.rgd"
            }
            Self::ConscriptPtrs => "attrib/upgrade/soviet/items/conscript_ptrs_package.rgd",
            Self::JaegerG43 => "attrib/upgrade/german/commander/ability/light_infantry_package.rgd",
            Self::InfraredStg44 => "attrib/upgrade/west_german/items/waffen_infrared_stg44.rgd",
            Self::VolksMp40 => "attrib/upgrade/west_german/items/volks_cqc_upgrade.rgd",
            Self::VolksRepairKit => "attrib/upgrade/west_german/items/volks_repair_upgrade_mp.rgd",
            Self::PanzerCommander => "attrib/upgrade/west_german/items/tank_commander.rgd",
            Self::SpottingScope => "attrib/upgrade/german/items/vehicles_optics.rgd",
            Self::RiflemenM1919 => {
                "attrib/ebps/races/aef/buildings/weapon_racks/aef_weapon_rack_m1919_lmg.rgd"
            }
            Self::RearEchelonRifleGrenade => {
                "attrib/upgrade/aef/items/rear_echelon_grenade_launcher_commander_mp.rgd"
            }
            Self::HeavyEngineers => "attrib/upgrade/british/items/sappers_heavy_squad_mp.rgd",
            Self::CaptainBar => "attrib/upgrade/aef/items/lieutenant_bar_mp.rgd",
            Self::LieutenantBazooka => "attrib/upgrade/aef/items/captain_bazooka_upgrade_mp.rgd",
            Self::ParatrooperM1919 => "attrib/upgrade/aef/items/paratrooper_m1919a6_lmg_mp.rgd",
            Self::ParatrooperThompson => {
                "attrib/upgrade/aef/items/paratrooper_thompson_sub_machine_gun_upgrade_mp.rgd"
            }
            Self::ParatrooperBazooka => {
                "attrib/upgrade/aef/items/paratrooper_bazooka_upgrade_mp.rgd"
            }
        }
    }

    /// Retail `(manpower, munitions, fuel)`.
    pub fn cost(self) -> (f32, f32, f32) {
        match self {
            Self::ConscriptPpsh | Self::JaegerG43 | Self::InfraredStg44 => (0.0, 60.0, 0.0),
            Self::ConscriptPtrs => (0.0, 75.0, 0.0),
            Self::VolksMp40 => (0.0, 45.0, 0.0),
            Self::VolksRepairKit => (0.0, 20.0, 0.0),
            Self::PanzerCommander | Self::SpottingScope => (0.0, 30.0, 0.0),
            Self::RiflemenM1919 => (0.0, 70.0, 0.0),
            Self::RearEchelonRifleGrenade | Self::HeavyEngineers => (0.0, 60.0, 0.0),
            Self::CaptainBar => (0.0, 60.0, 0.0),
            Self::LieutenantBazooka => (0.0, 50.0, 0.0),
            Self::ParatrooperM1919 => (0.0, 120.0, 0.0),
            Self::ParatrooperThompson => (0.0, 90.0, 0.0),
            Self::ParatrooperBazooka => (0.0, 100.0, 0.0),
        }
    }

    /// Weapon slots the upgrade fills (`required_slot_item_size.required_free_slot_size`).
    /// `0` for the non-weapon packages and the older commander weapons, which the sim keeps
    /// out of slot accounting.
    pub fn weapon_slots(self) -> u8 {
        match self {
            Self::CaptainBar | Self::LieutenantBazooka | Self::ConscriptPtrs => 1,
            Self::ParatrooperM1919 | Self::ParatrooperThompson | Self::ParatrooperBazooka => 2,
            _ => 0,
        }
    }

    /// `(price, fit seconds, slots filled)` for a squad with `free_slots` weapon slots free.
    /// Only the Paratrooper M1919A6 changes: one free slot buys the single-LMG blueprint
    /// (`paratrooper_m1919a6_lmg_1_mp`, 60 mun, 25 s, one slot).
    pub fn cost_for_free_slots(self, free_slots: u8) -> ((f32, f32, f32), f32, u8) {
        if self == Self::ParatrooperM1919 && free_slots == 1 {
            return ((0.0, 60.0, 0.0), 25.0, 1);
        }
        (self.cost(), self.install_secs(), self.weapon_slots())
    }

    /// Officer and Paratrooper field upgrades: offered by the squad itself, not by a
    /// commander passive or base research.
    pub fn is_field_upgrade(self) -> bool {
        matches!(
            self,
            Self::CaptainBar
                | Self::LieutenantBazooka
                | Self::ParatrooperM1919
                | Self::ParatrooperThompson
                | Self::ParatrooperBazooka
        )
    }

    /// The retail squad blueprint stem that offers a field upgrade.
    pub fn field_upgrade_squad(self) -> Option<&'static str> {
        match self {
            Self::CaptainBar => Some("captain_squad_mp"),
            Self::LieutenantBazooka => Some("lieutenant_squad_mp"),
            Self::ParatrooperM1919 | Self::ParatrooperThompson | Self::ParatrooperBazooka => {
                Some("paratrooper_squad_mp")
            }
            _ => None,
        }
    }

    /// Officer field upgrades need the squad in supplied, friendly territory
    /// (`required_in_territory in_supply`); Paratrooper upgrades work anywhere.
    pub fn needs_friendly_territory(self) -> bool {
        matches!(self, Self::CaptainBar | Self::LieutenantBazooka)
    }

    /// The price for a squad of `role`: Panzergrenadiers pay 50 for the Jaeger package
    /// (`light_infantry_panzergren_package`).
    pub fn cost_for_role(self, role: SquadRole) -> (f32, f32, f32) {
        if self == Self::JaegerG43 && role == SquadRole::EliteInfantry {
            return (0.0, 50.0, 0.0);
        }
        self.cost()
    }

    /// Retail fit seconds (`0.0` for the instant weapon-rack pickup).
    pub fn install_secs(self) -> f32 {
        match self {
            Self::ConscriptPpsh | Self::JaegerG43 | Self::HeavyEngineers => 30.0,
            Self::ConscriptPtrs => 35.0,
            Self::InfraredStg44 | Self::VolksMp40 | Self::PanzerCommander => 45.0,
            Self::VolksRepairKit => 25.0,
            Self::SpottingScope | Self::RearEchelonRifleGrenade => 20.0,
            Self::RiflemenM1919 => 0.0,
            Self::CaptainBar => 20.0,
            Self::LieutenantBazooka => 30.0,
            Self::ParatrooperM1919 => 50.0,
            Self::ParatrooperThompson => 45.0,
            Self::ParatrooperBazooka => 40.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ConscriptPpsh => "Conscript Assault Package (PPSh-41)",
            Self::ConscriptPtrs => "Conscript PTRS Package",
            Self::JaegerG43 => "Jaeger Light Infantry Package (G43)",
            Self::InfraredStg44 => "Infrared StG44 Package",
            Self::VolksMp40 => "Volksgrenadier Assault Package (MP40)",
            Self::VolksRepairKit => "Volksgrenadier Repair Kit",
            Self::PanzerCommander => "Panzer Commander",
            Self::SpottingScope => "Spotting Scope",
            Self::RiflemenM1919 => "M1919A6 Light Machine Gun",
            Self::RearEchelonRifleGrenade => "Rifle Grenade Launchers",
            Self::HeavyEngineers => "Heavy Engineers",
            Self::CaptainBar => "M1918A2 BAR (Captain)",
            Self::LieutenantBazooka => "M9 Bazooka (Lieutenant)",
            Self::ParatrooperM1919 => "M1919A6 Light Machine Guns",
            Self::ParatrooperThompson => "M1A1 Thompson Sub-Machine Guns",
            Self::ParatrooperBazooka => "M9 Bazookas",
        }
    }

    /// The HUD icon, a live `coh2ui.gfx` symbol: retail `ui_info.icon_name`, or a preloaded
    /// stand-in where noted ([`Self::retail_icon_symbol`] has the archive's own).
    pub fn icon_symbol(self) -> &'static str {
        match self {
            Self::ConscriptPpsh => "Icons_commander_cmdr_soviet_conscript_assault_package",
            Self::ConscriptPtrs => "Icons_upgrades_icon_upgrade_soviet_ptrs_41",
            Self::JaegerG43 => "Icons_upgrades_icon_upgrade_german_jaeger_infantry_package",
            Self::InfraredStg44 => "Icons_upgrades_icon_upgrade_west_german_smg_mp44_infrared",
            Self::VolksMp40 => "Icons_upgrades_german_mp40_smg",
            Self::VolksRepairKit => "Icons_abilities_repair",
            Self::PanzerCommander => "Icons_commander_cmdr_west_german_panzer_commander",
            Self::SpottingScope => "Icons_upgrades_icon_upgrade_german_vehicle_optics",
            Self::RiflemenM1919 => "Icons_upgrades_icon_upgrade_aef_m1919a6",
            Self::RearEchelonRifleGrenade => "Icons_abilities_echelon_rifle_grenade",
            Self::HeavyEngineers => "Icons_upgrades_icon_upgrade_british_heavy_engineers",
            Self::CaptainBar => "Icons_upgrades_icon_upgrade_aef_m1918a2_browning",
            Self::LieutenantBazooka => "Icons_upgrades_icon_upgrade_aef_m9_bazooka",
            Self::ParatrooperM1919 => "Icons_upgrades_icon_upgrade_aef_m1919a6",
            // Stand-ins the HUD atlas already preloads; the archive's own icons are
            // [`Self::retail_icon_symbol`].
            Self::ParatrooperThompson => "Icons_units_unit_aef_paratroopers",
            Self::ParatrooperBazooka => "Icons_upgrades_icon_upgrade_aef_m9_bazooka",
        }
    }

    /// The upgrade's own icon in the archive (`ui_info.icon_name`). Equal to
    /// [`Self::icon_symbol`] except for the Paratrooper Thompson and Bazooka packages, whose
    /// icons the HUD atlas does not preload yet.
    pub fn retail_icon_symbol(self) -> &'static str {
        match self {
            Self::ParatrooperThompson => {
                "Icons_upgrades_icon_upgrade_aef_m1_thompson_sub_machine_gun"
            }
            Self::ParatrooperBazooka => "Icons_bob_upgrades_bazookas",
            other => other.icon_symbol(),
        }
    }

    /// Handheld weapons a soldier carries (take a weapon slot).
    pub fn is_weapon(self) -> bool {
        matches!(
            self,
            Self::ConscriptPpsh
                | Self::ConscriptPtrs
                | Self::JaegerG43
                | Self::InfraredStg44
                | Self::VolksMp40
                | Self::RiflemenM1919
                | Self::HeavyEngineers
                | Self::CaptainBar
                | Self::LieutenantBazooka
                | Self::ParatrooperM1919
                | Self::ParatrooperThompson
                | Self::ParatrooperBazooka
        )
    }

    /// Field upgrades this one cannot be bought with (retail `required_squad_upgrade` with
    /// `is_present: false`).
    pub fn excludes_squad_upgrade(self) -> &'static [SquadUpgrade] {
        match self {
            Self::ConscriptPpsh | Self::ConscriptPtrs => &[SquadUpgrade::SevenMan],
            Self::JaegerG43 => &[SquadUpgrade::Mg42Lmg],
            Self::VolksMp40 => &[SquadUpgrade::Stg44],
            _ => &[],
        }
    }

    /// Other commander upgrades it excludes on the same squad.
    pub fn excludes(self) -> &'static [CommanderSquadUpgrade] {
        match self {
            Self::ConscriptPpsh => &[Self::ConscriptPtrs],
            Self::ConscriptPtrs => &[Self::ConscriptPpsh],
            // Each Paratrooper package fills both slots; buying one rules out the others.
            Self::ParatrooperM1919 => &[Self::ParatrooperThompson, Self::ParatrooperBazooka],
            Self::ParatrooperThompson => &[Self::ParatrooperM1919, Self::ParatrooperBazooka],
            Self::ParatrooperBazooka => &[Self::ParatrooperM1919, Self::ParatrooperThompson],
            _ => &[],
        }
    }
}

/// Base building of `kind` that `faction`'s engineers place in this build (the HQ only as a
/// rebuild). US Forces and OKW have three tier buildings (their T3 is the Motor Pool slot), so
/// neither places a Tank Depot. British tech comes from HQ research; the Base Bunker is never
/// player-built.
pub fn faction_builds(faction: Faction, kind: BuildingKind) -> bool {
    match (faction, kind) {
        (_, BuildingKind::BaseBunker) => false,
        (Faction::British, _) => false,
        (Faction::UsForces | Faction::Okw, BuildingKind::TankDepot) => false,
        // Retail US Forces tier posts activate themselves from the base
        // (`lieutenant_dispatched_upgrade_mp` and siblings, [`BuildingTech::UsfActivatePlatoon`]):
        // the Rear Echelon builds field defenses only.
        (
            Faction::UsForces,
            BuildingKind::Barracks | BuildingKind::SupportDepot | BuildingKind::MotorPool,
        ) => false,
        _ => true,
    }
}

/// Whether `faction`'s engineers place tier buildings. British posts are HQ researches and
/// US Forces posts are activated from the base ([`BuildingTech::UsfActivatePlatoon`]), so
/// only Soviet, Wehrmacht and OKW engineers build their tiers.
pub fn faction_uses_engineer_for_base_buildings(faction: Faction) -> bool {
    !matches!(faction, Faction::British | Faction::UsForces)
}

/// Faction tech that must be finished before `faction` may place `kind`: Wehrmacht T2 needs
/// Battle Phase 1, T3 Battle Phase 2 and T4 Battle Phase 3.
pub fn building_required_tech(faction: Faction, kind: BuildingKind) -> Option<FactionTech> {
    match (faction, kind) {
        (Faction::Wehrmacht, BuildingKind::SupportDepot) => Some(FactionTech::BattlePhase1),
        (Faction::Wehrmacht, BuildingKind::MotorPool) => Some(FactionTech::BattlePhase2),
        (Faction::Wehrmacht, BuildingKind::TankDepot) => Some(FactionTech::BattlePhase3),
        _ => None,
    }
}

/// Retail display name of `faction`'s base building of `kind`.
pub fn building_display_name(faction: Faction, kind: BuildingKind) -> &'static str {
    use BuildingKind as B;
    match (faction, kind) {
        // BUG-679: `flak_emplacement_base`, a 20 mm Flak 38 that turns all the way round.
        (Faction::Okw, B::BaseBunker) => "Flak 38 Emplacement",
        (_, B::BaseBunker) => "Base Bunker",
        (Faction::Soviet, B::Hq) => "Regimental Field Headquarters",
        (Faction::Soviet, B::Barracks) => "Special Rifle Command",
        (Faction::Soviet, B::SupportDepot) => "Support Weapon Kampaneya",
        (Faction::Soviet, B::MotorPool) => "Tankoviy Battalion Command",
        (Faction::Soviet, B::TankDepot) => "Mechanized Armor Kampaneya",
        (Faction::Wehrmacht, B::Hq) => "Kampfgruppe Headquarters",
        (Faction::Wehrmacht, B::Barracks) => "Infanterie Kompanie",
        (Faction::Wehrmacht, B::SupportDepot) => "Leichte Mechanisierte Kompanie",
        (Faction::Wehrmacht, B::MotorPool) => "Unterstutzungspanzer Korps",
        (Faction::Wehrmacht, B::TankDepot) => "Schwere Panzer Korps",
        (Faction::UsForces, B::Hq) => "Rifle Command",
        (Faction::UsForces, B::Barracks) => "Platoon Command Post",
        (Faction::UsForces, B::SupportDepot) => "Company Command Post",
        (Faction::UsForces, B::MotorPool | B::TankDepot) => "Battalion Command Post",
        (Faction::Okw, B::Hq) => "Command Headquarters",
        (Faction::Okw, B::Barracks) => "Battlegroup Headquarters",
        (Faction::Okw, B::SupportDepot) => "Mechanized Regiment Headquarters",
        (Faction::Okw, B::MotorPool | B::TankDepot) => "Schwerer Panzer Headquarters",
        (Faction::British, B::Hq) => "Company Headquarters",
        (Faction::British, B::Barracks | B::SupportDepot) => "Platoon Command Post",
        (Faction::British, B::MotorPool | B::TankDepot) => "Company Command Post",
    }
}

/// One trainable unit of a faction's retail production roster
/// (`retail-5faction-tech-truth.json` buildings, prices from `retail-truth-all-factions.json`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailRosterUnit {
    pub faction: Faction,
    /// Retail squad blueprint stem (`ostwind_squad_mp`).
    pub sbps: &'static str,
    /// Archive path of the squad blueprint, for live stats.
    pub sbps_path: &'static str,
    pub name: &'static str,
    /// Combat role it fights as (AI, targeting, crush, team-weapon handling).
    pub role: SquadRole,
    /// Building that trains it.
    pub building: BuildingKind,
    /// Faction tech it needs besides the building (Panzergrenadiers need Battle Phase 1).
    pub requires: Option<FactionTech>,
    pub manpower: f32,
    pub munitions: f32,
    pub fuel: f32,
    pub popcap: u32,
    pub build_secs: f32,
    /// Soldiers in the squad. `0` keeps the role blueprint's count.
    pub models: u32,
}

impl RetailRosterUnit {
    /// Whether the truth file's popcap can be used as is. Its number is the squad's own `sbps`
    /// population; retail foot squads (not team weapons) add a per-soldier share the
    /// extractor does not read, so for them it only equals the soldier count. Vehicles and
    /// team weapons carry their full popcap on the squad.
    pub fn truth_popcap_reliable(&self) -> bool {
        self.role.is_vehicle() || self.role.is_team_weapon()
    }

    /// Every building whose retail `spawner_ext` trains the squad (M72): its own
    /// [`Self::building`], and for the OKW Goliath the three truck headquarters as well
    /// (`infantry_support_mp`, `light_armor_support_mp`, `heavy_armor_support_mp` list it
    /// beside `west_german_hq_mp`).
    pub fn trains_at(&self) -> &'static [BuildingKind] {
        use BuildingKind as B;
        if self.sbps == "goliath_mp" {
            return &[B::Hq, B::Barracks, B::SupportDepot, B::MotorPool];
        }
        match self.building {
            B::Hq => &[B::Hq],
            B::Barracks => &[B::Barracks],
            B::SupportDepot => &[B::SupportDepot],
            B::MotorPool => &[B::MotorPool],
            B::TankDepot => &[B::TankDepot],
            B::BaseBunker => &[B::BaseBunker],
        }
    }
}

/// The full retail roster of Wehrmacht, OKW and US Forces in card order (the Soviet and
/// British production stays on [`SquadRole`] and [`UnitVariant`] cards).
pub const RETAIL_ROSTER: &[RetailRosterUnit] = &[
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "pioneer_squad_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/pioneer_squad/pioneer_squad_mp.rgd",
        name: "Pioneer Squad",
        role: SquadRole::Pioneer,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 200.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 20.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "mg42_heavy_machine_gun_squad_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/mg42_heavy_machine_gun_squad/mg42_heavy_machine_gun_squad_mp.rgd",
        name: "MG42 Heavy Machine Gun Team",
        role: SquadRole::MachineGun,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 260.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 36.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "panzer_grenadier_squad_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/panzer_grenadier_squad/panzer_grenadier_squad_mp.rgd",
        name: "Panzergrenadiers",
        role: SquadRole::EliteInfantry,
        building: BuildingKind::Hq,
        requires: Some(FactionTech::BattlePhase1),
        manpower: 340.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 28.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "grenadier_squad_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/grenadier_squad/grenadier_squad_mp.rgd",
        name: "Grenadiers",
        role: SquadRole::LineInfantry,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 240.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 24.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "mortar_team_81mm_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/mortar_team/mortar_team_81mm_mp.rgd",
        name: "GrW 34 Mortar Team",
        role: SquadRole::Mortar,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 240.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 6,
        build_secs: 24.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "sniper_squad_mp",
        sbps_path: "attrib/sbps/races/german/soldiers/sniper_squad/sniper_squad_mp.rgd",
        name: "Sniper",
        role: SquadRole::Sniper,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 340.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 9,
        build_secs: 36.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "sdkfz_251_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/halftrack_squad/sdkfz_251_halftrack_squad_mp.rgd",
        name: "SdKfz 251 Half-track",
        role: SquadRole::Halftrack,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 200.0,
        munitions: 0.0,
        fuel: 30.0,
        popcap: 5,
        build_secs: 30.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "scoutcar_sdkfz222_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/scout_car_sdkfz222/scoutcar_sdkfz222_mp.rgd",
        name: "SdKfz 222 Scout Car",
        role: SquadRole::ScoutVehicle,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 200.0,
        munitions: 0.0,
        fuel: 30.0,
        popcap: 4,
        build_secs: 30.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "pak40_75mm_at_gun_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/at_gun_squad/pak40_75mm_at_gun_squad_mp.rgd",
        name: "Pak 40 7.5cm Anti-tank Gun",
        role: SquadRole::AtGun,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 320.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 36.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "stug_iii_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/stug_iii_squad/stug_iii_squad_mp.rgd",
        name: "StuG III Ausf. G Assault Gun",
        role: SquadRole::AssaultGun,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 280.0,
        munitions: 0.0,
        fuel: 90.0,
        popcap: 10,
        build_secs: 50.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "ostwind_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/ostwind_squad/ostwind_squad_mp.rgd",
        name: "Flakpanzer IV Ostwind",
        role: SquadRole::LightTank,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 300.0,
        munitions: 0.0,
        fuel: 100.0,
        popcap: 10,
        build_secs: 45.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "panzer_iv_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/panzer_iv_squad/panzer_iv_squad_mp.rgd",
        name: "Panzer IV Medium Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 350.0,
        munitions: 0.0,
        fuel: 120.0,
        popcap: 12,
        build_secs: 50.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "brummbar_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/brummbar_squad/brummbar_squad_mp.rgd",
        name: "Sturmpanzer IV \"Brummbar\"",
        role: SquadRole::AssaultGun,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 420.0,
        munitions: 0.0,
        fuel: 150.0,
        popcap: 14,
        build_secs: 55.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "panther_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/panther_squad/panther_squad_mp.rgd",
        name: "Panther PzKpfw V Medium Tank",
        role: SquadRole::TankDestroyer,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 490.0,
        munitions: 0.0,
        fuel: 185.0,
        popcap: 18,
        build_secs: 60.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Wehrmacht,
        sbps: "panzerwerfer_squad_mp",
        sbps_path: "attrib/sbps/races/german/vehicles/panzerwerfer_squad/panzerwerfer_squad_mp.rgd",
        name: "Panzerwerfer 42 Multiple Rocket Launcher",
        role: SquadRole::RocketArtillery,
        building: BuildingKind::TankDepot,
        requires: None,
        manpower: 360.0,
        munitions: 0.0,
        fuel: 85.0,
        popcap: 12,
        build_secs: 45.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "assault_pioneer_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/soldiers/assault_pioneer_squad/assault_pioneer_squad_mp.rgd",
        name: "Sturmpioneer Squad",
        role: SquadRole::Pioneer,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 300.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 28.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "volksgrenadier_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/soldiers/volksgrenadier_squad/volksgrenadier_squad_mp.rgd",
        name: "Volksgrenadiers",
        role: SquadRole::LineInfantry,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 260.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 5,
        build_secs: 24.0,
        models: 5,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "kubelwagen_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/kubelwagen_squad/kubelwagen_squad_mp.rgd",
        name: "Kubelwagen",
        role: SquadRole::ScoutVehicle,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 210.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 3,
        build_secs: 30.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/team_weapons/at_gun_squad/raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp.rgd",
        name: "Raketenwerfer 43 Anti-Tank Rocket Launcher",
        role: SquadRole::AtGun,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 290.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 31.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "mg34_heavy_machine_gun_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/team_weapons/mg34_heavy_machine_gun_squad/mg34_heavy_machine_gun_squad_mp.rgd",
        name: "MG34 Heavy Machine Gun Team",
        role: SquadRole::MachineGun,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 250.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 25.0,
        models: 0,
    },
    // Called in, not trained ([`crate::base::king_tiger_call_in`]).
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "king_tiger_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/king_tiger_squad/king_tiger_squad_mp.rgd",
        name: "King Tiger Heavy Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 720.0,
        munitions: 0.0,
        fuel: 270.0,
        popcap: 23,
        build_secs: 90.0,
        models: 0,
    },
    // sWS Supply Half-Track (`sws_halftrack_squad_mp`): `ebps sws_halftrack_mp`
    // `cost_ext` 70 MP, 15 fuel, 15 s, no population. Its `construct_infantry_barracks`,
    // `construct_armored_infantry_command` and `construct_tank_command` abilities deploy
    // it into an OKW headquarters ([`SimCommand::DeploySwsTruck`]).
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "sws_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/sws_halftrack_squad/sws_halftrack_squad_mp.rgd",
        name: "sWS Supply Half-Track",
        role: SquadRole::Halftrack,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 70.0,
        munitions: 0.0,
        fuel: 15.0,
        popcap: 0,
        build_secs: 15.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "le_ig_18_inf_support_gun_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/team_weapons/le_ig_18_inf_support_gun_squad/le_ig_18_inf_support_gun_squad_mp.rgd",
        name: "7.5cm le.IG 18 Infantry Support Gun",
        role: SquadRole::Mortar,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 270.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 43.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "sdkfz_251_17_flak_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/halftrack_squads/sdkfz_251_17_flak_halftrack_squad_mp.rgd",
        name: "SdKfz 251/17 Flak Half-track",
        role: SquadRole::Halftrack,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 270.0,
        munitions: 0.0,
        fuel: 50.0,
        popcap: 6,
        build_secs: 45.0,
        models: 1,
    },
    // SdKfz 251/20 "Uhu" (`sdkfz_251_20_ir_searchlight_halftrack_squad_mp`): `spawner_ext` slot
    // 12 of the Battlegroup Headquarters, after its mechanized package. It has no gun; it finds
    // camouflaged enemies from 25 m and shows every enemy within 90 m on its owner's minimap
    // ([`crate::okw_scouting`]).
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/halftrack_squads/sdkfz_251_20_ir_searchlight_halftrack_squad_mp.rgd",
        name: "SdKfz 251/20 Half-track w/ Infrared Searchlight",
        role: SquadRole::Halftrack,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 200.0,
        munitions: 0.0,
        fuel: 10.0,
        popcap: 3,
        build_secs: 30.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "panzer_ii_luchs_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/panzer_ii_luchs_squad/panzer_ii_luchs_squad_mp.rgd",
        name: "Panzer II Ausf. L 'Luchs' Light Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 265.0,
        munitions: 0.0,
        fuel: 60.0,
        popcap: 6,
        build_secs: 60.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "armored_car_sdkfz_234_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/puma_sdkfz_234_armored_car_squad/armored_car_sdkfz_234_squad_mp.rgd",
        name: "SdKfz 234 'Puma' Heavy Armored Car",
        role: SquadRole::ScoutVehicle,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 320.0,
        munitions: 0.0,
        fuel: 70.0,
        popcap: 7,
        build_secs: 40.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/halftrack_squads/sdkfz_251_wurfrahmen_40_halftrack_squad_mp.rgd",
        name: "SdKfz 251 \"Stuka zu Fuss\" Half-track",
        role: SquadRole::RocketArtillery,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 390.0,
        munitions: 0.0,
        fuel: 100.0,
        popcap: 12,
        build_secs: 60.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "obersoldaten_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/soldiers/obersoldaten/obersoldaten_squad_mp.rgd",
        name: "Obersoldaten",
        role: SquadRole::EliteInfantry,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 340.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 36.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "jagdpanzer_tank_destroyer_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/jagdpanzer_tank_destroyer_squad/jagdpanzer_tank_destroyer_squad_mp.rgd",
        name: "Jagdpanzer IV/70 (V)",
        role: SquadRole::AssaultGun,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 400.0,
        munitions: 0.0,
        fuel: 135.0,
        popcap: 15,
        build_secs: 55.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "panzer_iv_ausf_j_battle_group_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/panzer_iv_squad/panzer_iv_ausf_j_battle_group_mp.rgd",
        name: "Panzer IV Ausf. J Medium Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 380.0,
        munitions: 0.0,
        fuel: 140.0,
        popcap: 14,
        build_secs: 55.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::Okw,
        sbps: "panther_ausf_g_squad_mp",
        sbps_path: "attrib/sbps/races/west_german/vehicles/panther_squad/panther_ausf_g_squad_mp.rgd",
        name: "Panther PzKpfw V 'Medium' Tank",
        role: SquadRole::TankDestroyer,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 490.0,
        munitions: 0.0,
        fuel: 185.0,
        popcap: 18,
        build_secs: 60.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "rear_echelon_squad_mp",
        sbps_path: "attrib/sbps/races/aef/soldiers/rear_echelon_squad/rear_echelon_squad_mp.rgd",
        name: "Rear Echelon Troops",
        role: SquadRole::Pioneer,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 200.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 4,
        build_secs: 16.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "riflemen_squad_mp",
        sbps_path: "attrib/sbps/races/aef/soldiers/riflemen_squad/riflemen_squad_mp.rgd",
        name: "Riflemen",
        role: SquadRole::LineInfantry,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 280.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 5,
        build_secs: 28.0,
        models: 5,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m1_81mm_mortar_squad_mp",
        sbps_path: "attrib/sbps/races/aef/team_weapons/m1_81mm_mortar_squad/m1_81mm_mortar_squad_mp.rgd",
        name: "M1 81mm Mortar Team",
        role: SquadRole::Mortar,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 230.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 6,
        build_secs: 26.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "dodge_wc51_ambulance_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/dodge_wc51_squad/dodge_wc51_ambulance_squad_mp.rgd",
        name: "WC54 Ambulance",
        role: SquadRole::Halftrack,
        building: BuildingKind::Hq,
        requires: None,
        manpower: 250.0,
        munitions: 0.0,
        fuel: 10.0,
        popcap: 2,
        build_secs: 30.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "lieutenant_squad_mp",
        sbps_path: "attrib/sbps/races/aef/soldiers/lieutenant_squad/lieutenant_squad_mp.rgd",
        name: "Lieutenant",
        role: SquadRole::EliteInfantry,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 280.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 5,
        build_secs: 27.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m2hb_50cal_hmg_squad_mp",
        sbps_path: "attrib/sbps/races/aef/team_weapons/m2hb_50cal_hmg_squad/m2hb_50cal_hmg_squad_mp.rgd",
        name: "M2HB .50 cal Machine Gun Team",
        role: SquadRole::MachineGun,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 280.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 38.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m20_utility_car_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m20_utility_car_squad/m20_utility_car_squad_mp.rgd",
        name: "M20 Utility Car",
        role: SquadRole::ScoutVehicle,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 240.0,
        munitions: 0.0,
        fuel: 20.0,
        popcap: 4,
        build_secs: 45.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m5a1_stuart_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m5a1_stuart_squad/m5a1_stuart_squad_mp.rgd",
        name: "M5A1 Stuart",
        role: SquadRole::LightTank,
        building: BuildingKind::Barracks,
        requires: None,
        manpower: 270.0,
        munitions: 0.0,
        fuel: 70.0,
        popcap: 6,
        build_secs: 50.0,
        models: 1,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "captain_squad_mp",
        sbps_path: "attrib/sbps/races/aef/soldiers/captain_squad/captain_squad_mp.rgd",
        name: "Captain",
        role: SquadRole::EliteInfantry,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 280.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 5,
        build_secs: 27.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m1_57mm_at_gun_squad_mp",
        sbps_path: "attrib/sbps/races/aef/team_weapons/m1_57mm_at_gun_squad/m1_57mm_at_gun_squad_mp.rgd",
        name: "M1 57mm Anti-Tank Gun",
        role: SquadRole::AtGun,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 270.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 7,
        build_secs: 32.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m1_75mm_pack_howitzer_squad_mp",
        sbps_path: "attrib/sbps/races/aef/team_weapons/m1_75mm_pack_howitzer_squad/m1_75mm_pack_howitzer_squad_mp.rgd",
        name: "M1 75mm Pack Howitzer",
        role: SquadRole::Mortar,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 340.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 8,
        build_secs: 45.0,
        models: 4,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m15a1_aa_halftrack_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m3_halftrack_squad/m15a1_aa_halftrack_squad_mp.rgd",
        name: "M15A1 AA Half-track",
        role: SquadRole::Halftrack,
        building: BuildingKind::SupportDepot,
        requires: None,
        manpower: 310.0,
        munitions: 0.0,
        fuel: 50.0,
        popcap: 6,
        build_secs: 60.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "major_squad_mp",
        sbps_path: "attrib/sbps/races/aef/soldiers/major_squad/major_squad_mp.rgd",
        name: "Major",
        role: SquadRole::EliteInfantry,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 150.0,
        munitions: 0.0,
        fuel: 0.0,
        popcap: 3,
        build_secs: 15.0,
        models: 2,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m4a3_sherman_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m4a3_sherman_squad/m4a3_sherman_squad_mp.rgd",
        name: "M4A3 Sherman Medium Tank",
        role: SquadRole::LightTank,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 340.0,
        munitions: 0.0,
        fuel: 110.0,
        popcap: 12,
        build_secs: 55.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m36_tank_destroyer_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m36_tank_destroyer_squad/m36_tank_destroyer_squad_mp.rgd",
        name: "M36 'Jackson' Tank Destroyer",
        role: SquadRole::TankDestroyer,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 400.0,
        munitions: 0.0,
        fuel: 145.0,
        popcap: 16,
        build_secs: 60.0,
        models: 0,
    },
    RetailRosterUnit {
        faction: Faction::UsForces,
        sbps: "m8a1_hmc_squad_mp",
        sbps_path: "attrib/sbps/races/aef/vehicles/m8a1_hmc_squad/m8a1_hmc_squad_mp.rgd",
        name: "M8A1 Howitzer Motor Carriage",
        role: SquadRole::AssaultGun,
        building: BuildingKind::MotorPool,
        requires: None,
        manpower: 260.0,
        munitions: 0.0,
        fuel: 75.0,
        popcap: 10,
        build_secs: 50.0,
        models: 1,
    },
];

/// `faction`'s retail roster, in card order.
pub fn retail_roster(faction: Faction) -> impl Iterator<Item = &'static RetailRosterUnit> {
    RETAIL_ROSTER.iter().filter(move |u| u.faction == faction)
}

/// Units `faction` trains at `kind`, in card order. Empty for Soviet and British, whose
/// cards come from [`SquadRole`] and [`UnitVariant`].
pub fn building_roster(faction: Faction, kind: BuildingKind) -> Vec<&'static RetailRosterUnit> {
    retail_roster(faction)
        .filter(|u| u.building == kind)
        .collect()
}

/// Roster row of the retail squad `sbps` (stem), if any army trains it.
pub fn roster_unit(sbps: &str) -> Option<&'static RetailRosterUnit> {
    RETAIL_ROSTER
        .iter()
        .find(|u| u.sbps == sbps)
        .or_else(|| crate::squads::soviet_army_rules::commander_t4_unit(sbps))
        .or_else(|| crate::base::commander_roster::commander_build(sbps).map(|b| &b.unit))
        .or_else(|| crate::base::british_company_tanks::british_spec_unit(sbps))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedSquad {
    pub id: SquadId,
    pub role: SquadRole,
    pub x: f32,
    pub z: f32,
    pub hp_ratio: f32,
    pub models: u32,
    pub max_models: u32,
    pub suppression: f32,
    pub retreating: bool,
    pub cover: CoverLevel,
    pub idle: bool,
    /// Current tactical order (construct, repair, attack-move, ...).
    #[serde(default)]
    pub order: OrderKind,
    /// Fired or took damage in the last 3 s.
    #[serde(default)]
    pub in_combat: bool,
    /// An AT snare (RPG-43 / Panzerfaust) is researched, on this squad's card and recharged.
    #[serde(default)]
    pub can_snare: bool,
    /// Inside a map building.
    #[serde(default)]
    pub garrisoned: bool,
    /// Milestone 79 (BUG-454): a medical vehicle (the WC54 ambulance) the AI keeps behind
    /// the front line.
    #[serde(default)]
    pub ambulance: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedEnemy {
    pub squad_id: SquadId,
    pub owner: PlayerId,
    pub role: SquadRole,
    pub x: f32,
    pub z: f32,
    pub models: u32,
    /// `0` means currently in vision; `> 0` is ticks since last sighting.
    pub ticks_since_seen: u64,
    /// Firing out of a garrisoned map building (when last seen).
    #[serde(default)]
    pub garrisoned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedPoint {
    pub id: PointId,
    pub kind: PointKind,
    pub x: f32,
    pub z: f32,
    pub owner_team: Option<TeamId>,
    pub capture_progress: f32,
    /// Territory sector the point sits in (`0`: unknown or no territory map). Public map
    /// knowledge, like the sector lines every player sees on the minimap (Milestone 45).
    #[serde(default)]
    pub sector_id: u8,
}

/// A visible incoming enemy explosive (Milestone 45): a thrown grenade, satchel charge,
/// rifle grenade, mortar or artillery shell or rocket whose landing spot the observing
/// team can see right now, the way a player sees the grenade land at a squad's feet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedHazard {
    /// Landing (blast) centre.
    pub x: f32,
    pub z: f32,
    /// Where it was thrown or fired from.
    pub from_x: f32,
    pub from_z: f32,
    /// Blast radius (m).
    pub radius: f32,
    /// Seconds until it goes off.
    pub secs_left: f32,
    /// A satchel or demolition charge (huge damage, long fuse).
    #[serde(default)]
    pub satchel: bool,
    /// A shell or rocket of a gun on the map: until it bursts nothing but its sound gives it
    /// away. (Off-map guns mark their target with smoke or a flare.)
    #[serde(default)]
    pub shell: bool,
}

/// An intact map building a squad could garrison (Milestone 45). Houses are public map
/// knowledge; `occupied` is only reported when the building is the observer's own or in its
/// team's sight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedGarrisonSpot {
    pub building_id: u32,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub squad_slots: u32,
    /// Someone is inside (as far as the observer can tell).
    pub occupied: bool,
    /// Held by the observer's own team.
    pub friendly: bool,
}

/// A visible tank wreck or abandoned team weapon (Milestone 45): salvage and recrew targets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ObservedSalvage {
    pub id: u32,
    pub role: SquadRole,
    pub x: f32,
    pub z: f32,
    /// Ticks since the weapon fell; `u32::MAX` for a wreck, whose age nobody asks for.
    #[serde(default)]
    pub age_ticks: u32,
}

/// Long (tangent) axis of a line field defense (sandbags, wire, S-mine squares) laid with
/// heading `yaw`.
///
/// Line defenses store the drag heading `yaw = atan2(dz, dx)` of the placement stroke, so
/// the wall runs along `(cos yaw, sin yaw)`. The renderer's mesh rotation
/// (`Quat::from_rotation_y(-yaw)` on a mesh long in X), the sim's cover test and the vault
/// over a wall all use this one axis, so a diagonal wall is the same diagonal everywhere.
pub fn defense_axis(yaw: f32) -> (f32, f32) {
    (yaw.pcos(), yaw.psin())
}

/// Outward normal of a line field defense: [`defense_axis`] turned a quarter turn,
/// `(-sin yaw, cos yaw)`. Cover sits on either side along this normal.
pub fn defense_normal(yaw: f32) -> (f32, f32) {
    let (ax, az) = defense_axis(yaw);
    (-az, ax)
}

/// Engineer-built field defense. `MortarPit` and `Pak43` are commander emplacements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FieldDefenseKind {
    Sandbags,
    BarbedWire,
    LandMine,
    TankTrap,
    Bunker,
    MortarPit,
    Pak43,
    /// British slit trench: free, heavy cover dug by Infantry Sections and Royal Engineers.
    SlitTrench,
    /// British 40mm Bofors emplacement (needs the Platoon Command Post).
    Bofors,
    /// British 17-pounder anti-tank emplacement (needs the Company Command Post).
    SeventeenPounder,
    /// Fuel cache on a friendly strategic point: extra fuel income for the team, and the
    /// point cannot be captured while it stands ([`crate::FUEL_CACHE_FUEL_PER_MIN`]).
    FuelCache,
    /// Munitions cache on a friendly strategic point ([`crate::MUNITIONS_CACHE_MUN_PER_MIN`]).
    MunitionsCache,
    /// Wehrmacht Teller anti-tank mine: only vehicles set it off; heavy damage and a
    /// damaged engine.
    TellerMine,
    /// S-mine field: up to [`crate::SMINE_FIELD_SQUARES`] squares laid one after another,
    /// each holding several anti-personnel S-mines that only infantry set off.
    SMineField,
}

impl FieldDefenseKind {
    /// Alias of [`FieldDefenseKind::SeventeenPounder`].
    #[allow(non_upper_case_globals)]
    pub const Pak17Pdr: Self = Self::SeventeenPounder;

    /// `(manpower, munitions, fuel)`.
    pub fn cost(self) -> (f32, f32, f32) {
        match self {
            Self::Sandbags | Self::BarbedWire | Self::TankTrap | Self::SlitTrench => {
                (0.0, 0.0, 0.0)
            }
            Self::LandMine => (0.0, 30.0, 0.0),
            Self::Bunker => (150.0, 0.0, 0.0),
            Self::MortarPit => (250.0, 0.0, 0.0),
            Self::Pak43 => (170.0, 0.0, 45.0),
            Self::Bofors => (280.0, 0.0, 30.0),
            Self::SeventeenPounder => (400.0, 0.0, 75.0),
            Self::FuelCache | Self::MunitionsCache => (crate::RESOURCE_CACHE_COST_MP, 0.0, 0.0),
            Self::TellerMine => (0.0, crate::TELLER_MINE_COST_MUN, 0.0),
            Self::SMineField => (0.0, crate::SMINE_FIELD_COST_MUN, 0.0),
        }
    }

    /// The base research an emplacement needs on top of [`FieldDefenseKind::required_tech`]:
    /// the Bofors needs the Platoon Command Post's "Requisition Bofors" (retail
    /// `bofors_emplacement_mp` requires `platoon_bofors_research_mp`).
    pub fn required_building_tech(self) -> Option<BuildingTech> {
        match self {
            Self::Bofors => Some(BuildingTech::BritishBoforsRequisition),
            _ => None,
        }
    }

    /// Emplacements British "Improved Fortification" can harden.
    pub fn is_british_emplacement(self) -> bool {
        matches!(
            self,
            Self::Bofors | Self::SeventeenPounder | Self::MortarPit
        )
    }

    /// HQ research a British emplacement needs before Royal Engineers may lay it.
    pub fn required_tech(self) -> Option<TechUpgrade> {
        match self {
            Self::Bofors => Some(TechUpgrade::BritishPlatoonPost),
            Self::SeventeenPounder => Some(TechUpgrade::BritishCompanyPost),
            _ => None,
        }
    }

    /// Emplacements that shoot on their own (Bofors, 17-pounder, Mortar Pit, PaK 43, Bunker).
    pub fn is_weapon_emplacement(self) -> bool {
        matches!(
            self,
            Self::Bunker | Self::MortarPit | Self::Pak43 | Self::Bofors | Self::SeventeenPounder
        )
    }

    pub fn build_secs(self) -> f32 {
        match self {
            // BUG-472 (M84): builder-seconds, worked per man (`construction::construction_rates::retail_builder_rate`):
            // the Pioneers' retail `german_sandbag_fence` 45, 11.7 s for four men. An order
            // takes its builder's own menu row (`SimWorld::m84_sandbag_builder_secs`).
            Self::Sandbags => crate::construction::sandbag_lines::SANDBAG_FALLBACK_BUILDER_SECS,
            Self::BarbedWire | Self::LandMine => 5.0,
            Self::TankTrap => 6.0,
            // The live seconds of the army's blueprint, worked by a four-man engineer squad
            // (`construction::construction_rates::retail_builder_rate`, x3.85): `bunker_mp` 60, the pits 90 to 192.
            Self::Bunker => 15.6,
            Self::MortarPit => 23.4,
            Self::Pak43 => 49.9,
            Self::SlitTrench => 12.0,
            Self::Bofors => 31.2,
            Self::SeventeenPounder => 41.6,
            Self::FuelCache | Self::MunitionsCache => crate::RESOURCE_CACHE_BUILD_SECS,
            Self::TellerMine => crate::TELLER_MINE_BUILD_SECS,
            Self::SMineField => crate::SMINE_FIELD_BUILD_SECS,
        }
    }

    pub fn max_hp(self) -> f32 {
        match self {
            // Milestone 55 (BUG-106): retail `*_sandbag_fence` 240, `*barbed_wire_fence*_mp` 110,
            // `tank_trap*_mp` 500 hitpoints.
            Self::Sandbags => 240.0,
            Self::BarbedWire => 110.0,
            Self::LandMine => 40.0,
            Self::TankTrap => 500.0,
            // BUG-282 (M69): live `health_ext/hitpoints` of `bunker_mp`,
            // `brit_3_inch_mortar_emplacement`, `pak43_88mm_at_gun_mp`, `slit_trench_german_mp`,
            // `brit_bofors_40mm_autocannon_mp` and `brit_17_pounder_pit_mp`.
            Self::Bunker => 480.0,
            Self::MortarPit => 700.0,
            Self::Pak43 => 640.0,
            Self::SlitTrench => 600.0,
            Self::Bofors => 1000.0,
            Self::SeventeenPounder => 900.0,
            Self::FuelCache | Self::MunitionsCache => crate::RESOURCE_CACHE_HP,
            Self::TellerMine => crate::TELLER_MINE_HP,
            Self::SMineField => crate::SMINE_FIELD_HP,
        }
    }

    pub fn display_name(self, faction: Faction) -> &'static str {
        match (self, faction) {
            (Self::Sandbags, Faction::UsForces) => "Sandbag Fighting Position",
            (Self::Sandbags, Faction::British) => "Sandbag Parapet",
            (Self::Sandbags, Faction::Wehrmacht) => "Sandbag Barricade",
            (Self::Sandbags, Faction::Okw) => "Sandbag Wall",
            (Self::Sandbags, Faction::Soviet) => "Sandbag Emplacement",
            (Self::BarbedWire, Faction::Wehrmacht) => "Stacheldraht",
            (Self::BarbedWire, Faction::British) => "Dannert Wire",
            (Self::BarbedWire, Faction::UsForces) => "Concertina Wire",
            (Self::BarbedWire, _) => "Barbed Wire",
            (Self::LandMine, Faction::Soviet) => "TM-35 Mine",
            (Self::LandMine, Faction::Wehrmacht | Faction::Okw) => "S-Mine",
            (Self::LandMine, Faction::UsForces) => "M6 Mine",
            (Self::LandMine, Faction::British) => "Hawkins Mine",
            (Self::TankTrap, Faction::Soviet | Faction::Okw) => "Czech Hedgehog",
            (Self::TankTrap, Faction::Wehrmacht) => "Panzersperre",
            (Self::TankTrap, Faction::British) => "Dragon's Teeth",
            (Self::TankTrap, Faction::UsForces) => "Tank Trap",
            (Self::Bunker, Faction::Soviet) => "MG Nest",
            (Self::Bunker, Faction::Wehrmacht) => "Bunker",
            (Self::Bunker, Faction::UsForces) => "Fighting Position",
            (Self::Bunker, Faction::Okw) => "Schwerer Bunker",
            (Self::Bunker, Faction::British) => "MG Pit",
            (Self::MortarPit, Faction::Soviet) => "120mm Mortar Pit",
            (Self::MortarPit, Faction::British) => "3-inch Mortar Pit",
            (Self::MortarPit, Faction::Wehrmacht) => "Granatwerfer Pit",
            (Self::MortarPit, _) => "Mortar Pit",
            (Self::Pak43, Faction::Okw) => "PaK 43 88mm",
            (Self::Pak43, _) => "PaK 43 Emplacement",
            (Self::SlitTrench, _) => "Slit Trench",
            (Self::Bofors, _) => "Bofors 40mm Emplacement",
            (Self::SeventeenPounder, _) => "17-Pounder Emplacement",
            (Self::FuelCache, _) => "Fuel Cache",
            (Self::MunitionsCache, _) => "Munitions Cache",
            (Self::TellerMine, _) => "Teller Mine",
            (Self::SMineField, _) => "S-Mine Field",
        }
    }

    /// Fuel and munitions caches.
    pub fn is_resource_cache(self) -> bool {
        matches!(self, Self::FuelCache | Self::MunitionsCache)
    }

    /// Mines of every kind: hidden from enemy auto-targeting.
    pub fn is_mine(self) -> bool {
        matches!(self, Self::LandMine | Self::TellerMine | Self::SMineField)
    }

    /// Authentic CoH2 build rules per faction and squad role: what is open from the start.
    /// Soviet Combat Engineers start with TM-35 Mines and Barbed Wire only; Tank Traps,
    /// Bunkers/MG Nests, Mortar Pits, and PaK 43s are faction- or commander-specific. A
    /// commander opens nothing here: his items are retail rows of the squad's own menu. What
    /// one squad may build, its own menu included, is
    /// [`crate::SimWorld::squad_buildable_defenses`].
    pub fn can_build(
        faction: Faction,
        role: SquadRole,
        _commander: Option<CommanderId>,
        kind: FieldDefenseKind,
    ) -> bool {
        // Milestone 53 (BUG-091): only the items each retail builder menu lists with no
        // requirement are field tiles here. Commander items (tank traps, PaK 43, the OKW
        // S-mine field, British sandbags and slit trench) come from the builder's retail
        // rows once their commander upgrade is bought
        // ([`crate::SimWorld::squad_retail_constructions`]); before, any commander at all
        // opened Wehrmacht tank traps and the PaK 43.
        if kind.is_resource_cache() {
            return Self::builds_resource_caches(faction, role);
        }
        match kind {
            // Wehrmacht Pioneers lay Teller mines and S-mine fields. OKW Sturmpioneers get
            // the S-mine field only from Heavy Fortifications (`mine_field_westgerman_mp`
            // requires `heavy_fortifications`).
            Self::TellerMine => {
                return faction == Faction::Wehrmacht && role == SquadRole::Pioneer;
            }
            Self::SMineField => {
                // OKW's `mine_field_westgerman_mp` needs Heavy Fortifications bought.
                return role == SquadRole::Pioneer && faction == Faction::Wehrmacht;
            }
            _ => {}
        }
        match role {
            SquadRole::Pioneer => match faction {
                Faction::Soviet => match kind {
                    // Authentic CoH2: Soviet Combat Engineers ONLY get Barbed Wire and
                    // TM-35 Mines by default (no Bunkers/Tank Traps/Mortar Pits on
                    // standard commanders like Guard Motor / Shock Rifle / Combined Arms).
                    Self::LandMine | Self::BarbedWire => true,
                    Self::TankTrap
                    | Self::Bunker
                    | Self::MortarPit
                    | Self::Sandbags
                    | Self::Pak43
                    | Self::SlitTrench
                    | Self::Bofors
                    | Self::SeventeenPounder
                    | Self::FuelCache
                    | Self::MunitionsCache
                    | Self::TellerMine
                    | Self::SMineField => false,
                },
                Faction::Wehrmacht => match kind {
                    // Wehrmacht Pioneers lay Teller mines (`TellerMine`) and S-mine fields
                    // (`SMineField`), not the generic LandMine tile.
                    Self::BarbedWire | Self::Bunker => true,
                    // `pak43_88mm_at_gun_mp` needs `pak_43_emplacement`;
                    // `tank_trap__construction__` needs a fortifications upgrade.
                    Self::Pak43 | Self::TankTrap => false,
                    Self::LandMine
                    | Self::Sandbags
                    | Self::MortarPit
                    | Self::SlitTrench
                    | Self::Bofors
                    | Self::SeventeenPounder
                    | Self::FuelCache
                    | Self::MunitionsCache
                    | Self::TellerMine
                    | Self::SMineField => false,
                },
                Faction::UsForces => match kind {
                    Self::BarbedWire | Self::TankTrap | Self::Bunker => true,
                    // Retail `rear_echelon_squad_mp` lays the M7 (`m7_mines_mp`), a retail row
                    // of its own, and no M6 under any commander. Assault Engineers have the M6
                    // (`aef_mine_mp`) from their own rows.
                    Self::LandMine
                    | Self::Sandbags
                    | Self::MortarPit
                    | Self::Pak43
                    | Self::SlitTrench
                    | Self::Bofors
                    | Self::SeventeenPounder
                    | Self::FuelCache
                    | Self::MunitionsCache
                    | Self::TellerMine
                    | Self::SMineField => false,
                },
                // Retail `assault_pioneer_squad_mp` `squad_engineer_ext`: the only item with
                // no requirement is `reinforced_barbed_wire_fence__construction__mp`. The
                // S-mine field (`mine_field_westgerman_mp`), `flak_emplacement` and tank traps
                // require the `heavy_fortifications` player upgrade (the Fortifications and
                // Luftwaffe doctrines' Heavy Fortifications); the PaK 43 needs
                // `pak_43_emplacement`. Sturmpioneers have no sandbags or slit trench in MP.
                Faction::Okw => match kind {
                    Self::BarbedWire => true,
                    Self::Pak43 | Self::LandMine | Self::Bunker | Self::TankTrap => false,
                    Self::Sandbags
                    | Self::MortarPit
                    | Self::SlitTrench
                    | Self::Bofors
                    | Self::SeventeenPounder
                    | Self::FuelCache
                    | Self::MunitionsCache
                    | Self::TellerMine
                    | Self::SMineField => false,
                },
                // Royal Engineers: Bofors, 17-pounder, Mortar Pit, sandbags, wire, tank traps,
                // mines and slit trenches. No MG Pit. The two gun emplacements also need their
                // HQ research ([`FieldDefenseKind::required_tech`]).
                // Retail `sapper_squad_mp`: no tank traps at all; sandbags and slit trench
                // need Defensive Operations (`defensive_operations`).
                Faction::British => match kind {
                    Self::BarbedWire
                    | Self::LandMine
                    | Self::MortarPit
                    | Self::Bofors
                    | Self::SeventeenPounder => true,
                    Self::Sandbags
                    | Self::TankTrap
                    | Self::SlitTrench
                    | Self::Bunker
                    | Self::Pak43
                    | Self::FuelCache
                    | Self::MunitionsCache
                    | Self::TellerMine
                    | Self::SMineField => false,
                },
            },
            SquadRole::LineInfantry => match kind {
                // BUG-283 (M69): Grenadiers lay sandbags only with a fortification commander
                // (`german_sandbag_fence_cmd__construction__mp`), from their retail rows.
                Self::Sandbags => faction != Faction::Wehrmacht,
                Self::LandMine => faction == Faction::UsForces,
                // British Infantry Sections (Tommies) dig slit trenches.
                Self::SlitTrench => faction == Faction::British,
                _ => false,
            },
            _ => false,
        }
    }

    /// Squads that build fuel and munitions caches: Soviet Combat Engineers, Wehrmacht
    /// Pioneers, US Forces Rear Echelons, and British Infantry Sections + Royal Engineers.
    /// OKW builds none.
    pub fn builds_resource_caches(faction: Faction, role: SquadRole) -> bool {
        // Retail `squad_engineer_ext` construction menus: combat_engineer_squad_mp,
        // pioneer_squad_mp, rear_echelon_squad_mp, tommy_squad_mp (Infantry Sections),
        // and sapper_squad_mp (Royal Engineers) list the caches; OKW has no cache `ebps`.
        match faction {
            Faction::Soviet | Faction::Wehrmacht | Faction::UsForces => role == SquadRole::Pioneer,
            // BUG-232 (M66, JD-directed deviation): British caches are an Infantry Section
            // job, not the Royal Engineers'. Live `sapper_squad_mp` lists
            // `observation_post_{fuel,munition}_british_mp` (ui 32 / 31); `tommy_squad_mp`
            // lists `observation_post_{fuel,munition}_mp` (ui 22 / 21).
            Faction::British => role == SquadRole::LineInfantry,
            Faction::Okw => false,
        }
    }
}

/// Munitions upgrade on a player-built field bunker (base bunkers always have their MG).
/// Which ones a bunker offers is [`crate::base::bunker_upgrades::bunker_upgrade_choices`]; which
/// go together is [`BunkerUpgrade::barred_by`]: the Medic Station and the Command Post do, the
/// MG42 goes with neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BunkerUpgrade {
    #[default]
    None,
    /// `bunker_mg42_addition_mp`: a machine gun on a fixed front arc.
    Mg,
    /// `bunker_medic_station_mp`: medics heal nearby infantry. Alone it does not reinforce.
    Medic,
    /// `bunker_command_mp`: nearby infantry can reinforce. Alone it does not heal.
    Command,
    /// The Medic Station and the Command Post on one bunker. A state, never an order. Last, so
    /// the others keep their numbers.
    MedicCommand,
}

impl BunkerUpgrade {
    /// Whether upgrade `up` is among what this state holds.
    pub fn has(self, up: Self) -> bool {
        up != Self::None
            && (self == up || self == Self::MedicCommand && matches!(up, Self::Medic | Self::Command))
    }

    /// The upgrades that rule this one out: retail `upgrade_bag/requirements/required_not`
    /// (`required_entity_upgrade`). `live_bunker_upgrade_trees_match` checks it.
    pub fn barred_by(self) -> &'static [Self] {
        match self {
            Self::Mg => &[Self::Medic, Self::Command],
            Self::Medic | Self::Command => &[Self::Mg],
            Self::None | Self::MedicCommand => &[],
        }
    }

    /// This state with `up` fitted as well. A barred pair never gets here; it keeps the first.
    pub fn with(self, up: Self) -> Self {
        match (self, up) {
            (Self::None, up) => up,
            (Self::Medic, Self::Command) | (Self::Command, Self::Medic) => Self::MedicCommand,
            (Self::Medic | Self::Command, Self::MedicCommand) => Self::MedicCommand,
            (have, _) => have,
        }
    }
}

/// A placed sandbag line, wire, mine, trap, or weapon pit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDefense {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub faction: Faction,
    pub kind: FieldDefenseKind,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub build_progress: f32,
    pub build_time_secs: f32,
    pub fire_cd: f32,
    pub destroyed: bool,
    #[serde(default)]
    pub bunker_upgrade: BunkerUpgrade,
    /// Resource caches: the capture point (index into `SimWorld::points`) the cache stands on.
    #[serde(default)]
    pub point_index: Option<usize>,
    /// S-mine fields: squares laid so far and the squares the field is laying (4, or fewer
    /// once construction stopped early).
    #[serde(default)]
    pub squares_built: u8,
    #[serde(default)]
    pub squares_target: u8,
    /// S-mine fields: live S-mines left in each laid square (`squares_built` entries).
    #[serde(default)]
    pub square_mines: Vec<u8>,
}

/// One of the twelve intel bulletins this build applies in a match (three per loadout).
///
/// These are this build's own simplified effects, not retail bulletin rows; the retail
/// list the lobby shows is [`RETAIL_BULLETINS`], none of which has a sim effect yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IntelBulletinId {
    EngineerBuildSpeed,
    InfantryAccuracy,
    InfantryHealth,
    MgSuppression,
    AtGunReload,
    TankPenetration,
    TankArmor,
    MortarRange,
    DefenseBuildSpeed,
    VeterancyGain,
    GrenadeMunitions,
    VehicleRepairSpeed,
}

impl IntelBulletinId {
    pub fn all() -> &'static [Self] {
        &[
            Self::EngineerBuildSpeed,
            Self::InfantryAccuracy,
            Self::InfantryHealth,
            Self::MgSuppression,
            Self::AtGunReload,
            Self::TankPenetration,
            Self::TankArmor,
            Self::MortarRange,
            Self::DefenseBuildSpeed,
            Self::VeterancyGain,
            Self::GrenadeMunitions,
            Self::VehicleRepairSpeed,
        ]
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::EngineerBuildSpeed => "Engineer Construction",
            Self::InfantryAccuracy => "Infantry Accuracy",
            Self::InfantryHealth => "Infantry Health",
            Self::MgSuppression => "MG Suppression",
            Self::AtGunReload => "AT Gun Reload",
            Self::TankPenetration => "Tank Penetration",
            Self::TankArmor => "Tank Armor",
            Self::MortarRange => "Mortar Range",
            Self::DefenseBuildSpeed => "Field Fortifications",
            Self::VeterancyGain => "Combat Experience",
            Self::GrenadeMunitions => "Grenade Economy",
            Self::VehicleRepairSpeed => "Vehicle Repair",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::EngineerBuildSpeed => "Engineers construct base buildings 12% faster.",
            Self::InfantryAccuracy => "Rifle and engineer squads hit 5% more often.",
            Self::InfantryHealth => "Rifle and engineer squads have 6% more health.",
            Self::MgSuppression => "Machine guns suppress 8% harder.",
            Self::AtGunReload => "Anti-tank guns reload 7% faster.",
            Self::TankPenetration => "Tank guns penetrate 6% more armor.",
            Self::TankArmor => "Tanks have 6% more armor.",
            Self::MortarRange => "Mortars and mortar pits reach 8% farther.",
            Self::DefenseBuildSpeed => "Field defenses are built 18% faster.",
            Self::VeterancyGain => "Squads earn combat veterancy 10% faster.",
            Self::GrenadeMunitions => "Grenades cost 15% less munitions.",
            Self::VehicleRepairSpeed => "Vehicles repair 15% faster at base.",
        }
    }

    pub fn icon_symbol(self) -> &'static str {
        match self {
            Self::EngineerBuildSpeed => "Icons_intel_bulletins_infantry_aef_riflemen_build",
            Self::InfantryAccuracy => "Icons_intel_bulletins_infantry_sov_conscript_ability_range",
            Self::InfantryHealth => "Icons_intel_bulletins_infantry_sov_conscript_cooldown",
            Self::MgSuppression => "Icons_intel_bulletins_hmg_sov_maxim_suppression",
            Self::AtGunReload => "Icons_intel_bulletins_at_gun_wg_pak43_reload",
            Self::TankPenetration => "Icons_intel_bulletins_mediumtank_sov_t34_76_ap",
            Self::TankArmor => "Icons_intel_bulletins_mediumtank_sov_t34_76_ramming",
            Self::MortarRange => "Icons_intel_bulletins_artillery_british_3inch_mortar_scat",
            Self::DefenseBuildSpeed => "Icons_intel_bulletins_infantry_ger_pioneer_mine_cost",
            Self::VeterancyGain => "Icons_intel_bulletins_infantry_aef_riflemen_veterancy",
            Self::GrenadeMunitions => "Icons_intel_bulletins_infantry_aef_grenade_cost",
            Self::VehicleRepairSpeed => "Icons_intel_bulletins_at_gun",
        }
    }
}

// ─── Retail commander and intel-bulletin roster ─────────────────────────────────────────
//
// The lobby picker lists every multiplayer commander and intel bulletin the retail game
// ships, per army. The rows below were decoded from the installed game (AttribArchive.sga:
// `attrib/commander/<race>/*.rgd` `commander_bag`, `attrib/commander_ability/**`
// `commander_ability_bag`, `attrib/intel_bulletin/**` `intel_bag`, names and effect text
// from `RelicCoH2.English.ucs`) on 2026-11-30. `stats::decode_retail_commanders` and
// `stats::decode_retail_bulletins` read the same fields live, and the stats tests compare
// them with these rows whenever an install is present.
//
// Left out on purpose: Theatre of War commanders (`1941_tow_*`, except the "Soviet Combined
// Arms Army", server id 6120, which JD plays in multiplayer), the charity "Edition"
// reskins (`*_edition`), persistent-mode files (`pm/`), the unnamed `*_dlc_commander3`
// placeholders, and campaign, Theatre of War, Ardennes-reward, custom, DLC-placeholder and
// server-test bulletins.
//
// Only what the files state is stored: names, armies, portrait or icon stems, server ids,
// the five doctrine slots and the bulletin effect text. No costs or numbers are copied
// here; the sim reads live costs through `ArmyStatsDb`. A slot whose behavior this build
// does not have carries `sim_kind: None`, and a commander the sim cannot field carries
// `playable: None`. No retail bulletin has a sim effect yet: the twelve [`IntelBulletinId`]
// values are this build's own simplified bulletins.

/// One of a retail commander's five doctrine slots (`commander_bag.commander_abilities`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailAbilitySlot {
    /// The `attrib/commander_ability/...rgd` file the slot names. A few commanders borrow
    /// another army's file (the OKW Fortifications Doctrine uses the Wehrmacht Pak 43).
    pub rgd_path: &'static str,
    /// English UCS name of `commander_ability_bag.name`.
    pub name: &'static str,
    /// The sim ability bound to this exact retail file in `ArmyStatsDb::load_from_vfs`, or
    /// `None` when this build has no behavior for it.
    pub sim_kind: Option<CommanderAbilityKind>,
}

impl RetailAbilitySlot {
    /// Retail key, the file stem (`paratroopers_mp`), as `commander_bag` lists it.
    pub fn key(&self) -> &'static str {
        rgd_stem(self.rgd_path)
    }

    /// Whether this build has behavior for the slot: every retail slot runs through the
    /// doctrine engine; `sim_kind` names the legacy handler some slots also have.
    pub fn is_available(&self) -> bool {
        self.sim_kind.is_some()
            || crate::doctrine::DoctrineAbility::by_path(self.rgd_path).is_some()
    }
}

/// A retail multiplayer commander as the lobby picker lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailCommander {
    /// `attrib/commander/<race>/<key>.rgd`.
    pub rgd_path: &'static str,
    /// `commander_bag.server_item.server_id`.
    pub server_id: u32,
    /// Army from `commander_bag.server_item.races`.
    pub faction: Faction,
    /// English UCS name of `commander_bag.name`.
    pub name: &'static str,
    /// `commander_bag.icon`.
    pub portrait_icon: &'static str,
    /// The five slots in `commander_bag` order.
    pub abilities: [RetailAbilitySlot; 5],
    /// The legacy [`CommanderId`] binding of the fifteen base-game commanders the sim had
    /// hand-tuned handlers for (`None` for the other 52). Every retail commander is
    /// playable through the doctrine engine (`SimCommand::SelectRetailCommander`); this
    /// binding only keeps the legacy handlers and passives working.
    pub playable: Option<CommanderId>,
}

impl RetailCommander {
    /// Retail key, the file stem (`usf_airborne_company`).
    pub fn key(&self) -> &'static str {
        rgd_stem(self.rgd_path)
    }

    /// Every retail commander can be equipped and played: all five slots run through the
    /// doctrine engine ([`crate::doctrine::DoctrineEffect`]).
    pub fn is_playable(&self) -> bool {
        self.abilities
            .iter()
            .all(|slot| crate::doctrine::DoctrineAbility::by_path(slot.rgd_path).is_some())
    }

    /// Whether the legacy sim has a hand-tuned [`CommanderId`] for this commander.
    pub fn has_legacy_binding(&self) -> bool {
        self.playable.is_some()
    }

    /// How many of the five slots this build has behavior for.
    pub fn available_slots(&self) -> usize {
        self.abilities
            .iter()
            .filter(|slot| slot.is_available())
            .count()
    }
}

/// A retail multiplayer intel bulletin as the lobby picker lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailBulletin {
    /// `attrib/intel_bulletin/...rgd`.
    pub rgd_path: &'static str,
    /// `intel_bag.server_item.server_id`.
    pub server_id: u32,
    /// Armies from `intel_bag.server_item.races`; early bulletins serve two armies.
    pub factions: &'static [Faction],
    /// English UCS name of `intel_bag.name`.
    pub name: &'static str,
    /// English UCS text of `intel_bag.description`, the effect line the game shows.
    pub effect: &'static str,
    /// `intel_bag.icon`.
    pub icon: &'static str,
    /// `server_item.inventory_item_category` (`infantry`, `medium_tanks`, ...).
    pub category: &'static str,
    /// `server_item.rarity` (`common`, `uncommon`, `rare`, `event`).
    pub rarity: &'static str,
    /// The sim bulletin with this effect, or `None` when this build has no effect for it.
    /// `None` for every retail row today.
    pub sim_bulletin: Option<IntelBulletinId>,
}

impl RetailBulletin {
    /// Retail key, the file stem.
    pub fn key(&self) -> &'static str {
        rgd_stem(self.rgd_path)
    }

    /// Whether `faction` can slot this bulletin.
    pub fn serves(&self, faction: Faction) -> bool {
        self.factions.contains(&faction)
    }

    /// Whether this build applies the bulletin's effect in a match.
    pub fn is_available(&self) -> bool {
        self.sim_bulletin.is_some()
    }
}

fn rgd_stem(path: &'static str) -> &'static str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".rgd").unwrap_or(file)
}

impl Faction {
    /// Every retail multiplayer commander of this army: the ones the sim can field first,
    /// in [`Faction::default_commanders`] order, then the rest by name.
    pub fn commander_roster(self) -> Vec<&'static RetailCommander> {
        let defaults = self.default_commanders();
        let mut roster: Vec<_> = RETAIL_COMMANDERS
            .iter()
            .filter(|commander| commander.faction == self)
            .collect();
        roster.sort_by_key(|commander| {
            let rank = commander
                .playable
                .and_then(|id| defaults.iter().position(|d| *d == id))
                .unwrap_or(defaults.len());
            (rank, commander.name)
        });
        roster
    }

    /// The commanders of this army the sim can field, in roster order.
    pub fn playable_commanders(self) -> Vec<CommanderId> {
        self.commander_roster()
            .into_iter()
            .filter_map(|commander| commander.playable)
            .collect()
    }

    /// Every retail multiplayer intel bulletin this army can slot, by category then name.
    pub fn bulletin_roster(self) -> Vec<&'static RetailBulletin> {
        let mut roster: Vec<_> = RETAIL_BULLETINS
            .iter()
            .filter(|bulletin| bulletin.serves(self))
            .collect();
        roster.sort_by_key(|bulletin| (bulletin.category, bulletin.name, bulletin.server_id));
        roster
    }
}

impl CommanderId {
    /// The retail row this commander was built from.
    pub fn retail(self) -> &'static RetailCommander {
        RETAIL_COMMANDERS
            .iter()
            .find(|commander| commander.playable == Some(self))
            .expect("every CommanderId has a retail row")
    }
}

const fn a(
    rgd_path: &'static str,
    name: &'static str,
    sim_kind: Option<CommanderAbilityKind>,
) -> RetailAbilitySlot {
    RetailAbilitySlot {
        rgd_path,
        name,
        sim_kind,
    }
}

const fn c(
    rgd_path: &'static str,
    server_id: u32,
    faction: Faction,
    name: &'static str,
    portrait_icon: &'static str,
    abilities: [RetailAbilitySlot; 5],
    playable: Option<CommanderId>,
) -> RetailCommander {
    RetailCommander {
        rgd_path,
        server_id,
        faction,
        name,
        portrait_icon,
        abilities,
        playable,
    }
}

#[allow(clippy::too_many_arguments)]
const fn b(
    rgd_path: &'static str,
    server_id: u32,
    factions: &'static [Faction],
    name: &'static str,
    effect: &'static str,
    icon: &'static str,
    category: &'static str,
    rarity: &'static str,
) -> RetailBulletin {
    RetailBulletin {
        rgd_path,
        server_id,
        factions,
        name,
        effect,
        icon,
        category,
        rarity,
        sim_bulletin: None,
    }
}

use CommanderAbilityKind as K;

/// Every retail multiplayer commander, in archive path order (68 rows: the 67 standard
/// commanders plus the Theater of War "Soviet Combined Arms Army", server id 6120).
#[rustfmt::skip]
pub static RETAIL_COMMANDERS: &[RetailCommander] = &[
    c("attrib/commander/aef/usf_airborne_company.rgd", 186413, Faction::UsForces, "Airborne Company", "Icons_commander_portrait_aef_commander_01_small", [a("attrib/commander_ability/aef/commander/ability/paratroopers_mp.rgd", "Paratroopers", Some(K::CallInParatroopers)), a("attrib/commander_ability/aef/commander/ability/paradrop_anti_tank_gun.rgd", "Paradrop M1 57mm Anti-Tank Gun", Some(K::ParadropAtGun)), a("attrib/commander_ability/aef/commander/ability/paradrop_machine_gun.rgd", "Paradrop .50cal M2HB Heavy Machine Gun", Some(K::ParadropMg)), a("attrib/commander_ability/aef/commander/ability/p47_rocket_attack.rgd", "P-47 Rocket Strike", Some(K::P47RocketAttack)), a("attrib/commander_ability/aef/commander/ability/pathfinders.rgd", "Pathfinders", Some(K::CallInPathfinders))], Some(CommanderId::AirborneCompany)),
    c("attrib/commander/aef/usf_armor_company.rgd", 186415, Faction::UsForces, "Armor Company", "Icons_commander_portrait_aef_commander_03_small", [a("attrib/commander_ability/aef/commander/ability/m10_deploy_clone.rgd", "M10 'Wolverine' Tank Destroyer", None), a("attrib/commander_ability/aef/commander/ability/sherman_bulldozer_dispatch.rgd", "105mm Bulldozer Sherman", Some(K::ShermanBulldozer)), a("attrib/commander_ability/aef/commander/ability/assault_engineer_dispatch.rgd", "Assault Engineers", Some(K::AssaultEngineers)), a("attrib/commander_ability/aef/commander/ability/siege_240mm_artillery.rgd", "240mm Howitzer Barrage", Some(K::Siege240mm)), a("attrib/commander_ability/aef/commander/passive/elite_vehicle_crews.rgd", "Elite Vehicle Crews Upgrade", Some(K::EliteVehicleCrews))], Some(CommanderId::ArmorCompany)),
    c("attrib/commander/aef/usf_forward_assault_company.rgd", 450482, Faction::UsForces, "Heavy Cavalry Company", "Icons_commander_portrait_aef_commander_07_small", [a("attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd", "Riflemen Field Defenses", Some(K::RiflemenDefenses)), a("attrib/commander_ability/aef/commander/ability/off_map_smoke_barrage.rgd", "Off Map Smoke Barrage", None), a("attrib/commander_ability/aef/commander/ability/ranger_dispatch.rgd", "Rangers", None), a("attrib/commander_ability/aef/commander/ability/combined_arms.rgd", "Combined Arms", None), a("attrib/commander_ability/aef/commander/ability/m26_pershing_dispatch.rgd", "M26 Pershing Heavy Tank", Some(K::CallInPershing))], None),
    c("attrib/commander/aef/usf_infantry_company.rgd", 186414, Faction::UsForces, "Infantry Company", "Icons_commander_portrait_aef_commander_09_small", [a("attrib/commander_ability/aef/commander/ability/priest_dispatch.rgd", "M7B1 'Priest' Howitzer Motor Carriage", Some(K::PriestDispatch)), a("attrib/commander_ability/aef/commander/ability/time_on_target_artillery.rgd", "Time on Target Artillery Barrage", Some(K::TimeOnTarget)), a("attrib/commander_ability/aef/commander/ability/m21_mortar_halftrack_dispatch.rgd", "M21 Mortar Half-track", Some(K::MortarHalftrackUs)), a("attrib/commander_ability/aef/commander/passive/riflemen_30_caliber_lmg.rgd", "M1919A6 Light Machine Gun", Some(K::RiflemenLmg)), a("attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd", "Riflemen Field Defenses", Some(K::RiflemenDefenses))], Some(CommanderId::InfantryCompany)),
    c("attrib/commander/aef/usf_mechanized_company.rgd", 260696, Faction::UsForces, "Mechanized Company", "Icons_commander_portrait_aef_commander_05_small", [a("attrib/commander_ability/aef/commander/ability/m21_mortar_halftrack_dispatch.rgd", "M21 Mortar Half-track", Some(K::MortarHalftrackUs)), a("attrib/commander_ability/aef/commander/ability/combined_arms.rgd", "Combined Arms", None), a("attrib/commander_ability/aef/commander/ability/cavalry_riflemen_dispatch.rgd", "Cavalry Riflemen", None), a("attrib/commander_ability/aef/commander/ability/mechanized_assault_group.rgd", "(PASSIVE) Mechanized Groups", None), a("attrib/commander_ability/aef/commander/passive/sherman_modification.rgd", "M4A3 76mm Sherman", None)], None),
    c("attrib/commander/aef/usf_recon_support_company.rgd", 254449, Faction::UsForces, "Recon Support Company", "Icons_commander_portrait_aef_commander_04_small", [a("attrib/commander_ability/aef/commander/ability/greyhound_recon_dispatch.rgd", "M8 Greyhound", None), a("attrib/commander_ability/aef/commander/ability/paradropped_support_drop.rgd", "Airdropped Combat Group", None), a("attrib/commander_ability/aef/commander/ability/pathfinders_recon.rgd", "I&R Pathfinders", None), a("attrib/commander_ability/aef/commander/ability/m83_cluster_mines.rgd", "M83 Cluster Mines", None), a("attrib/commander_ability/aef/commander/passive/raid_tactics.rgd", "Raid Tactics", None)], None),
    c("attrib/commander/aef/usf_rifle_company.rgd", 261335, Faction::UsForces, "Rifle Company", "Icons_commander_portrait_aef_commander_06_small", [a("attrib/commander_ability/aef/commander/passive/riflemen_flamethrower_unlock.rgd", "Advanced Infantry Equipment", None), a("attrib/commander_ability/aef/commander/ability/sherman_easy8_dispatch.rgd", "M4A3E8 Sherman 'Easy Eight'", None), a("attrib/commander_ability/aef/commander/ability/smoke_barrage.rgd", "White Phosphorous Smoke Barrage", None), a("attrib/commander_ability/aef/commander/ability/m3_halftrack_mp.rgd", "M3 Half-track", None), a("attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd", "Riflemen Field Defenses", Some(K::RiflemenDefenses))], None),
    c("attrib/commander/aef/usf_tactical_support_company.rgd", 450479, Faction::UsForces, "Tactical Support Company", "Icons_commander_portrait_aef_commander_08_small", [a("attrib/commander_ability/aef/commander/passive/riflemen_30_caliber_lmg.rgd", "M1919A6 Light Machine Gun", Some(K::RiflemenLmg)), a("attrib/commander_ability/aef/commander/ability/m5_halftrack_group.rgd", "M5 Half-track Transport", None), a("attrib/commander_ability/aef/commander/ability/recon_loiter.rgd", "P47 Recon Run", None), a("attrib/commander_ability/aef/commander/ability/p47_stafe_attack.rgd", "P47 Strafing Run", None), a("attrib/commander_ability/aef/commander/ability/t34_sherman_calliope_dispatch.rgd", "M4 Sherman Calliope", None)], None),
    c("attrib/commander/aef/usf_urban_assault_company.rgd", 452456, Faction::UsForces, "Urban Assault Company", "Icons_commander_portrait_aef_commander_urban", [a("attrib/commander_ability/aef/commander/passive/urban_assault_kit.rgd", "Urban Assault Kits", None), a("attrib/commander_ability/aef/commander/ability/cover_to_cover.rgd", "Cover to Cover", None), a("attrib/commander_ability/aef/commander/ability/ranger_dispatch.rgd", "Rangers", None), a("attrib/commander_ability/aef/commander/ability/sherman_assault_package.rgd", "M4A3 Sherman Assault Package", None), a("attrib/commander_ability/aef/commander/ability/t34_sherman_calliope_dispatch.rgd", "M4 Sherman Calliope", None)], None),
    c("attrib/commander/british/british_advanced_emplacement_company.rgd", 450553, Faction::British, "Advanced Emplacement Regiment", "Icons_commander_portrait_ukf_commander_07_small", [a("attrib/commander_ability/british/commander/passive/defensive_operations.rgd", "Defensive Operations", None), a("attrib/commander_ability/british/commander/ability/british_hold_the_line.rgd", "Hold The Line!", None), a("attrib/commander_ability/british/commander/passive/improved_fortification.rgd", "Improved Fortification", None), a("attrib/commander_ability/british/commander/passive/advanced_assembly.rgd", "Advanced Assembly", None), a("attrib/commander_ability/british/commander/ability/precision_barrage.rgd", "Precision Barrage", None)], None),
    c("attrib/commander/british/british_artillery_company.rgd", 450074, Faction::British, "Royal Artillery Regiment", "Icons_commander_portrait_british_commander_05", [a("attrib/commander_ability/british/commander/ability/early_warning.rgd", "Early Warning", Some(K::EarlyWarning)), a("attrib/commander_ability/british/commander/ability/direct_barrage.rgd", "Concentration Barrage", Some(K::DirectBarrage)), a("attrib/commander_ability/british/commander/ability/observation_valentine.rgd", "Command Detachment “Valentine”", Some(K::ObservationValentine)), a("attrib/commander_ability/british/commander/ability/sexton_dispatch.rgd", "Artillery Support Group “Sexton”", Some(K::SextonDispatch)), a("attrib/commander_ability/british/commander/ability/overwatch.rgd", "Perimeter Overwatch", Some(K::Overwatch))], Some(CommanderId::RoyalArtillery)),
    c("attrib/commander/british/british_commando_company.rgd", 450073, Faction::British, "Commando Regiment", "Icons_commander_portrait_british_commander_01", [a("attrib/commander_ability/british/commander/ability/mortar_artillery.rgd", "Mortar Cover", Some(K::MortarArtillery)), a("attrib/commander_ability/british/commander/ability/glider_commandos_only.rgd", "Commando Glider Insertion", Some(K::CallInCommandos)), a("attrib/commander_ability/british/commander/ability/smoke_assault.rgd", "Smoke Raid Operation", Some(K::SmokeAssault)), a("attrib/commander_ability/british/commander/ability/assault.rgd", "Assault", Some(K::CommandoAssault)), a("attrib/commander_ability/british/commander/ability/allied_strategic_bombing.rgd", "Air Supremacy Operation", Some(K::StrategicBombing))], Some(CommanderId::CommandoRegiment)),
    c("attrib/commander/british/british_engineer_company.rgd", 450075, Faction::British, "Royal Engineer Regiment", "Icons_commander_portrait_british_commander_04", [a("attrib/commander_ability/british/commander/ability/churchill_avre.rgd", "Demolition Specialists “AVRE”", Some(K::CallInChurchill)), a("attrib/commander_ability/british/commander/ability/field_recovery.rgd", "Royal Engineer Recovery Squad", Some(K::FieldRecovery)), a("attrib/commander_ability/british/commander/ability/mortar_fire_artillery.rgd", "Anti-Building Flame Mortar Support", Some(K::MortarFireArtillery)), a("attrib/commander_ability/british/commander/passive/command_vehicle.rgd", "Designate Command Vehicle", Some(K::CommandVehicle)), a("attrib/commander_ability/british/commander/ability/crew_repair.rgd", "Vehicle Crew Repairs", Some(K::CrewRepair))], Some(CommanderId::RoyalEngineer)),
    c("attrib/commander/british/british_lend_lease_assault_company.rgd", 452455, Faction::British, "Lend Lease Assault Regiment", "Icons_commander_portrait_ukf_commander_lendlease_small", [a("attrib/commander_ability/british/commander/ability/assault_tommys.rgd", "Assault Infantry Sections", None), a("attrib/commander_ability/british/commander/ability/straffing_run.rgd", "Strafing Support", None), a("attrib/commander_ability/british/commander/ability/m5_halftrack_brits.rgd", "M5 Half-track", None), a("attrib/commander_ability/british/commander/ability/m10_achillies_deploy.rgd", "M10 'Achillies' Tank Destroyer", None), a("attrib/commander_ability/british/commander/ability/mortar_81mm.rgd", "M1 81mm Mortar Team", None)], None),
    c("attrib/commander/british/british_mobile_assault_company.rgd", 450554, Faction::British, "Mobile Assault Regiment", "Icons_commander_portrait_ukf_commander_08_small", [a("attrib/commander_ability/british/commander/ability/field_recovery.rgd", "Royal Engineer Recovery Squad", Some(K::FieldRecovery)), a("attrib/commander_ability/british/commander/ability/infiltration_commandos.rgd", "Infiltration Commandos", None), a("attrib/commander_ability/british/commander/ability/mortar_81mm.rgd", "M1 81mm Mortar Team", None), a("attrib/commander_ability/british/commander/ability/crew_repair.rgd", "Vehicle Crew Repairs", Some(K::CrewRepair)), a("attrib/commander_ability/british/commander/ability/land_mattress_dispatch.rgd", "Land Mattress", None)], None),
    c("attrib/commander/british/british_support_company.rgd", 450268, Faction::British, "Tactical Support Regiment", "Icons_commander_portrait_british_commander_02", [a("attrib/commander_ability/british/commander/ability/raid_tommys.rgd", "Raid Section", None), a("attrib/commander_ability/british/commander/passive/command_vehicle.rgd", "Designate Command Vehicle", Some(K::CommandVehicle)), a("attrib/commander_ability/british/commander/ability/breakthrough_operation.rgd", "Vanguard Operation “Crocodile”", None), a("attrib/commander_ability/british/commander/ability/reinforce_the_front.rgd", "Air Resupply Operation", None), a("attrib/commander_ability/british/commander/ability/command_hq.rgd", "Forward Observation Post", None)], None),
    c("attrib/commander/british/british_vanguard_company.rgd", 450243, Faction::British, "Vanguard Operations Regiment", "Icons_commander_portrait_british_commander_03", [a("attrib/commander_ability/british/commander/ability/rapid_advance.rgd", "Raid Operation", None), a("attrib/commander_ability/british/commander/ability/glider_headquarters.rgd", "Forward Logistics Glider", None), a("attrib/commander_ability/british/commander/ability/crew_repair.rgd", "Vehicle Crew Repairs", Some(K::CrewRepair)), a("attrib/commander_ability/british/commander/ability/straffing_run.rgd", "Strafing Support", None), a("attrib/commander_ability/british/commander/ability/breakthrough_operation.rgd", "Vanguard Operation “Crocodile”", None)], None),
    c("attrib/commander/british/british_weapons_company.rgd", 450286, Faction::British, "Special Weapons Regiment", "Icons_commander_portrait_ukf_commander_06_small", [a("attrib/commander_ability/british/commander/ability/breakthrough_operation.rgd", "Vanguard Operation “Crocodile”", None), a("attrib/commander_ability/british/commander/passive/tank_hunter.rgd", "Tank Hunters Infantry Section", None), a("attrib/commander_ability/british/commander/ability/fire_support_operation.rgd", "Resupply Half-track", None), a("attrib/commander_ability/british/commander/ability/british_hold_the_line.rgd", "Hold The Line!", None), a("attrib/commander_ability/british/commander/ability/pepper_pot.rgd", "Concentrated Fire Operation", None)], None),
    c("attrib/commander/german/aerial_superiority_doctrine.rgd", 7554, Faction::Wehrmacht, "Close Air Support Doctrine", "Icons_commander_portrait_ostheer_commander_21_small", [a("attrib/commander_ability/german/commander/ability/aerial_superiority_recon_plane.rgd", "Stuka Reconnaissance Pass", None), a("attrib/commander_ability/german/commander/ability/aerial_superiority_stuka_strafe.rgd", "Stuka JU-87D Anti-Infantry Strafe", None), a("attrib/commander_ability/german/commander/ability/aerial_superiority_stuka_close_air_support.rgd", "Stuka JU-87 Anti-Tank Strafe", None), a("attrib/commander_ability/german/commander/ability/air_drop_resources.rgd", "Supply Drop Zone", None), a("attrib/commander_ability/german/commander/ability/stuka_bombing_run_upgrade.rgd", "Stuka Bombing Strike", None)], None),
    c("attrib/commander/german/assault_support_doctrine.rgd", 5568, Faction::Wehrmacht, "Assault Support Doctrine", "Icons_commander_portrait_ostheer_commander_02_small", [a("attrib/commander_ability/german/commander/ability/supply_truck_lockdown.rgd", "Cargo Truck", None), a("attrib/commander_ability/german/commander/ability/assault_field_officer.rgd", "Artillery Field Officer", None), a("attrib/commander_ability/german/commander/ability/stuka_strafe.rgd", "Strafing Run", None), a("attrib/commander_ability/german/commander/passive/tiger_tank.rgd", "Tiger Tank", None), a("attrib/commander_ability/german/commander/ability/stuka_fragmentation_bomb.rgd", "Fragmentation Bomb", None)], None),
    c("attrib/commander/german/festung_armor_doctrine.rgd", 5570, Faction::Wehrmacht, "Festung Armor Doctrine", "Icons_commander_portrait_ostheer_commander_03_small", [a("attrib/commander_ability/german/commander/passive/panzer_tactician.rgd", "Panzer Tactician", Some(K::PanzerTactician)), a("attrib/commander_ability/german/commander/passive/pak_43_emplacement.rgd", "Pak 43 Emplacement", Some(K::Pak43Emplacement)), a("attrib/commander_ability/german/commander/passive/hull_down.rgd", "Hull Down", Some(K::HullDown)), a("attrib/commander_ability/german/commander/passive/panzer_iv_j.rgd", "Panzer IV Ausf. J", Some(K::PanzerIvJ)), a("attrib/commander_ability/german/commander/ability/railway_artillery_support.rgd", "Railway Artillery Support", Some(K::RailwayArtillery))], Some(CommanderId::FestungArmor)),
    c("attrib/commander/german/festung_support_doctrine.rgd", 5571, Faction::Wehrmacht, "Festung Support Doctrine", "Icons_commander_portrait_ostheer_commander_04_small", [a("attrib/commander_ability/german/commander/ability/forward_repair_station.rgd", "Forward Supply Station", Some(K::ForwardRepairStation)), a("attrib/commander_ability/german/commander/passive/mortar_halftrack.rgd", "SdKfz 250/7 Mortar Half-track", Some(K::MortarHalftrack)), a("attrib/commander_ability/german/commander/ability/relief_infantry.rgd", "Relief Infantry", Some(K::ReliefInfantry)), a("attrib/commander_ability/german/commander/ability/sector_artillery.rgd", "Sector Artillery", Some(K::SectorArtillery)), a("attrib/commander_ability/german/commander/ability/armor_commander.rgd", "Command Tank", Some(K::ArmorCommander))], Some(CommanderId::FestungSupport)),
    c("attrib/commander/german/fortified_armor_doctrine.rgd", 5927, Faction::Wehrmacht, "Fortified Armor Doctrine", "Icons_commander_portrait_ostheer_commander_01_small", [a("attrib/commander_ability/german/commander/passive/panzer_tactician.rgd", "Panzer Tactician", Some(K::PanzerTactician)), a("attrib/commander_ability/german/commander/passive/hull_down.rgd", "Hull Down", Some(K::HullDown)), a("attrib/commander_ability/german/commander/passive/elefant_unlock.rgd", "Elefant Tank Destroyer", Some(K::CallInTiger)), a("attrib/commander_ability/german/commander/ability/armor_commander.rgd", "Command Tank", Some(K::ArmorCommander)), a("attrib/commander_ability/german/commander/ability/recon_plane.rgd", "Reconnaissance Overflight", Some(K::ReconPlane))], None),
    c("attrib/commander/german/german_air_supply.rgd", 7538, Faction::Wehrmacht, "Luftwaffe Supply Doctrine", "Icons_commander_portrait_ostheer_commander_18_small", [a("attrib/commander_ability/german/commander/ability/air_drop_medical_supplies.rgd", "Air-Dropped Medical Supplies", None), a("attrib/commander_ability/german/commander/ability/air_drop_supply_run.rgd", "Supply Drop", None), a("attrib/commander_ability/german/commander/ability/luftwaffe_field_officer.rgd", "Luftwaffe Field Officer", None), a("attrib/commander_ability/german/commander/ability/stuka_flame_strike.rgd", "Incendiary Bombing Run", None), a("attrib/commander_ability/german/commander/ability/strategic_bombing_mp.rgd", "Heavy Bombing Run", None)], None),
    c("attrib/commander/german/german_community_defense.rgd", 7541, Faction::Wehrmacht, "Defensive Doctrine (Community)", "Icons_commander_portrait_ostheer_commander_16_small", [a("attrib/commander_ability/german/commander/ability/sector_artillery.rgd", "Sector Artillery", Some(K::SectorArtillery)), a("attrib/commander_ability/german/commander/passive/pak_43_emplacement.rgd", "Pak 43 Emplacement", Some(K::Pak43Emplacement)), a("attrib/commander_ability/german/commander/passive/defensive_fortifications.rgd", "Defensive Fortifications", None), a("attrib/commander_ability/german/commander/passive/ostruppen.rgd", "Osttruppen Squad", None), a("attrib/commander_ability/german/commander/passive/stug_short_barrel.rgd", "StuG III Ausf. E Assault Gun", None)], None),
    c("attrib/commander/german/german_elite_troops.rgd", 7537, Faction::Wehrmacht, "Elite Troops Doctrine", "Icons_commander_portrait_ostheer_commander_17_small", [a("attrib/commander_ability/german/commander/passive/stormtroopers.rgd", "Stormtroopers", None), a("attrib/commander_ability/german/commander/passive/jaeger_light_infantry.rgd", "Jaeger Light Infantry Upgrade", None), a("attrib/commander_ability/german/commander/passive/panzer_tactician.rgd", "Panzer Tactician", Some(K::PanzerTactician)), a("attrib/commander_ability/german/commander/passive/tiger_tank_ace.rgd", "Tiger Ace", None), a("attrib/commander_ability/german/commander/passive/blinding_grenades.rgd", "Model 24 Stun Grenades", None)], None),
    c("attrib/commander/german/german_encirclement.rgd", 7540, Faction::Wehrmacht, "Encirclement Doctrine", "Icons_commander_portrait_ostheer_commander_22_small", [a("attrib/commander_ability/german/commander/ability/breakthrough.rgd", "Breakthrough", None), a("attrib/commander_ability/german/commander/ability/supply_break.rgd", "Break Supply Line", None), a("attrib/commander_ability/german/commander/passive/ambush_camouflage.rgd", "Ambush Training", None), a("attrib/commander_ability/german/commander/ability/crush_the_pocket.rgd", "Close the Pocket", None), a("attrib/commander_ability/german/commander/passive/stormtroopers.rgd", "Stormtroopers", None)], None),
    c("attrib/commander/german/german_infantry_assault.rgd", 6905, Faction::Wehrmacht, "Mechanized Assault Doctrine", "Icons_commander_portrait_ostheer_commander_14_small", [a("attrib/commander_ability/german/commander/passive/tiger_tank.rgd", "Tiger Tank", None), a("attrib/commander_ability/german/commander/ability/light_artillery_support.rgd", "Light Artillery Barrage", None), a("attrib/commander_ability/german/commander/passive/stug_short_barrel.rgd", "StuG III Ausf. E Assault Gun", None), a("attrib/commander_ability/german/commander/passive/assault_grenadiers.rgd", "Assault Grenadiers", None), a("attrib/commander_ability/german/commander/passive/mechanized_group.rgd", "Mechanized Assault Group", None)], None),
    c("attrib/commander/german/german_mobile_defense.rgd", 258891, Faction::Wehrmacht, "Mobile Defense Doctrine", "Icons_commander_portrait_ostheer_commander_19_small", [a("attrib/commander_ability/german/commander/passive/panzer_tactician.rgd", "Panzer Tactician", Some(K::PanzerTactician)), a("attrib/commander_ability/german/commander/ability/armor_commander.rgd", "Command Tank", Some(K::ArmorCommander)), a("attrib/commander_ability/german/commander/passive/counterattack_tactics.rgd", "Counterattack Tactics", None), a("attrib/commander_ability/german/commander/passive/mobile_observation_251.rgd", "Mobile Observation Posts", Some(K::MobileObservation)), a("attrib/commander_ability/german/commander/passive/puma_dispatch.rgd", "Sdkfz 234 'Puma' Armored Car", None)], None),
    c("attrib/commander/german/german_ostruppen_tree.rgd", 7249, Faction::Wehrmacht, "Osttruppen Doctrine", "Icons_commander_portrait_ostheer_commander_15_small", [a("attrib/commander_ability/german/commander/ability/railway_artillery_support.rgd", "Railway Artillery Support", Some(K::RailwayArtillery)), a("attrib/commander_ability/german/commander/ability/assault_field_officer.rgd", "Artillery Field Officer", None), a("attrib/commander_ability/german/commander/passive/ostruppen.rgd", "Osttruppen Squad", None), a("attrib/commander_ability/german/commander/passive/trench.rgd", "Entrenching Tools", None), a("attrib/commander_ability/german/commander/ability/air_drop_supply_run.rgd", "Supply Drop", None)], None),
    c("attrib/commander/german/german_urban_assault.rgd", 7539, Faction::Wehrmacht, "Urban Assault Doctrine", "Icons_commander_portrait_german_commander_20", [a("attrib/commander_ability/german/commander/passive/urban_assault_panzer_grenadiers.rgd", "Urban Assault Panzergrenadiers", None), a("attrib/commander_ability/german/commander/ability/forward_repair_station.rgd", "Forward Supply Station", Some(K::ForwardRepairStation)), a("attrib/commander_ability/german/commander/ability/munition_blitz.rgd", "Munitions Blitz", None), a("attrib/commander_ability/german/commander/passive/mortar_incendiary_barrage.rgd", "Incendiary Mortar Barrage", None), a("attrib/commander_ability/german/commander/ability/strategic_bombing.rgd", "Strategic Bombing", None)], None),
    c("attrib/commander/german/jaeger_armor_doctrine.rgd", 5572, Faction::Wehrmacht, "Jaeger Armor Doctrine", "Icons_commander_portrait_ostheer_commander_05_small", [a("attrib/commander_ability/german/commander/passive/mobile_observation_251.rgd", "Mobile Observation Posts", Some(K::MobileObservation)), a("attrib/commander_ability/german/commander/ability/recon_plane.rgd", "Reconnaissance Overflight", Some(K::ReconPlane)), a("attrib/commander_ability/german/commander/passive/stationary_los_gain.rgd", "Spotting Scope", Some(K::StationaryLos)), a("attrib/commander_ability/german/commander/passive/breakthrough_equipment.rgd", "Breakthrough Equipment", Some(K::BreakthroughEquipment)), a("attrib/commander_ability/german/commander/passive/elefant_unlock.rgd", "Elefant Tank Destroyer", Some(K::CallInTiger))], Some(CommanderId::JaegerArmor)),
    c("attrib/commander/german/jaeger_infantry_doctrine.rgd", 5573, Faction::Wehrmacht, "Jaeger Infantry Doctrine", "Icons_commander_portrait_ostheer_commander_06_small", [a("attrib/commander_ability/german/commander/passive/ambush_camouflage.rgd", "Ambush Training", None), a("attrib/commander_ability/german/commander/ability/aerial_superiority_stuka_close_air_support.rgd", "Stuka JU-87 Anti-Tank Strafe", None), a("attrib/commander_ability/german/commander/passive/jaeger_light_infantry.rgd", "Jaeger Light Infantry Upgrade", None), a("attrib/commander_ability/german/commander/ability/jaeger_commander.rgd", "Jaeger Command Squad", None), a("attrib/commander_ability/german/commander/ability/light_artillery_support.rgd", "Light Artillery Barrage", None)], None),
    c("attrib/commander/german/joint_operations_doctrine.rgd", 5930, Faction::Wehrmacht, "Joint Operations Doctrine", "Icons_commander_portrait_ostheer_commander_07_small", [a("attrib/commander_ability/german/commander/ability/recon_plane.rgd", "Reconnaissance Overflight", Some(K::ReconPlane)), a("attrib/commander_ability/german/commander/passive/pak_43_emplacement.rgd", "Pak 43 Emplacement", Some(K::Pak43Emplacement)), a("attrib/commander_ability/german/commander/ability/forward_repair_station.rgd", "Forward Supply Station", Some(K::ForwardRepairStation)), a("attrib/commander_ability/german/commander/ability/assault_field_officer.rgd", "Artillery Field Officer", None), a("attrib/commander_ability/german/commander/passive/howitzer_105mm_emplacement.rgd", "leFH 18 Artillery", None)], None),
    c("attrib/commander/german/lightning_war_doctrine.rgd", 5921, Faction::Wehrmacht, "Lightning War Doctrine", "Icons_commander_portrait_ostheer_commander_08_small", [a("attrib/commander_ability/german/commander/ability/stuka_close_air_support.rgd", "Stuka Close Air Support", None), a("attrib/commander_ability/german/commander/passive/jaeger_light_infantry.rgd", "Jaeger Light Infantry Upgrade", None), a("attrib/commander_ability/german/commander/ability/fast_march.rgd", "Tactical Movement", None), a("attrib/commander_ability/german/commander/ability/relief_infantry.rgd", "Relief Infantry", Some(K::ReliefInfantry)), a("attrib/commander_ability/german/commander/passive/tiger_tank.rgd", "Tiger Tank", None)], None),
    c("attrib/commander/german/spearhead_doctrine.rgd", 5928, Faction::Wehrmacht, "Spearhead Doctrine", "Icons_commander_portrait_ostheer_commander_09_small", [a("attrib/commander_ability/german/commander/passive/panzer_tactician.rgd", "Panzer Tactician", Some(K::PanzerTactician)), a("attrib/commander_ability/german/commander/passive/mortar_halftrack.rgd", "SdKfz 250/7 Mortar Half-track", Some(K::MortarHalftrack)), a("attrib/commander_ability/german/commander/ability/recon_plane.rgd", "Reconnaissance Overflight", Some(K::ReconPlane)), a("attrib/commander_ability/german/commander/passive/tiger_tank.rgd", "Tiger Tank", None), a("attrib/commander_ability/german/commander/ability/stuka_fragmentation_bomb.rgd", "Fragmentation Bomb", None)], None),
    c("attrib/commander/german/storm_tactics_doctrine.rgd", 5929, Faction::Wehrmacht, "Storm Doctrine", "Icons_commander_portrait_ostheer_commander_10_small", [a("attrib/commander_ability/german/commander/passive/ambush_camouflage.rgd", "Ambush Training", None), a("attrib/commander_ability/german/commander/ability/jaeger_commander.rgd", "Jaeger Command Squad", None), a("attrib/commander_ability/german/commander/ability/stuka_smoke_bomb.rgd", "Smoke Bombs", None), a("attrib/commander_ability/german/commander/ability/stuka_bombing_run_upgrade.rgd", "Stuka Bombing Strike", None), a("attrib/commander_ability/german/commander/passive/howitzer_105mm_emplacement.rgd", "leFH 18 Artillery", None)], None),
    c("attrib/commander/german/strategic_reserves_doctrine.rgd", 452454, Faction::Wehrmacht, "Strategic Reserves Doctrine", "Icons_commander_portrait_ostheer_commander_23_small", [a("attrib/commander_ability/german/commander/passive/assault_grenadiers.rgd", "Assault Grenadiers", None), a("attrib/commander_ability/german/commander/passive/breakthrough_equipment.rgd", "Breakthrough Equipment", Some(K::BreakthroughEquipment)), a("attrib/commander_ability/german/commander/passive/mobile_observation_251.rgd", "Mobile Observation Posts", Some(K::MobileObservation)), a("attrib/commander_ability/german/commander/passive/tiger_tank_ace.rgd", "Tiger Ace", None), a("attrib/commander_ability/german/commander/passive/panzer_iv_j.rgd", "Panzer IV Ausf. J", Some(K::PanzerIvJ))], None),
    c("attrib/commander/soviet/1941_tow_soviet_combined_arms_army.rgd", 6120, Faction::Soviet, "Soviet Combined Arms Army", "Icons_commander_portrait_soviets_commander_11_small", [a("attrib/commander_ability/soviet/commander/passive/ml_20_howitzer_unlock.rgd", "ML-20 152mm Gun-Howitzer", None), a("attrib/commander_ability/soviet/commander/ability/il-2_bomb_strike.rgd", "IL-2 Precision Bombing Strike", None), a("attrib/commander_ability/soviet/commander/ability/il-2_recon.rgd", "Recon Overflight", Some(K::Il2ReconSmoke)), a("attrib/commander_ability/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd", "Anti-Tank Gun Ambush Tactics", Some(K::AtAmbushTactics)), a("attrib/commander_ability/soviet/commander/passive/guard_troops.rgd", "Guards Rifle Infantry", Some(K::CallInGuards))], None),
    c("attrib/commander/soviet/advanced_warfare_tactics.rgd", 186229, Faction::Soviet, "Advanced Warfare Tactics", "Icons_commander_portrait_soviets_commander_21_small", [a("attrib/commander_ability/soviet/commander/passive/t34_85_unlock.rgd", "T-34/85 Medium Tank", Some(K::CallInT3485)), a("attrib/commander_ability/soviet/commander/passive/radio_intercept.rgd", "Radio Intercept", None), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack.rgd", "IL-2 Sturmovik Attacks", None), a("attrib/commander_ability/soviet/commander/passive/conscript_assault_package.rgd", "Conscript Assault Package Upgrade", None), a("attrib/commander_ability/soviet/commander/passive/conscript_repair_kit.rgd", "Conscript Repair Kit", None)], None),
    c("attrib/commander/soviet/airbourne_troops_tactics.rgd", 452461, Faction::Soviet, "Airborne Troops Tactics", "Icons_commander_portrait_soviets_commander_airbourne_small", [a("attrib/commander_ability/soviet/commander/passive/weapon_crate_drop.rgd", "Weapons Crate Drop", None), a("attrib/commander_ability/soviet/commander/passive/dshk_machinegun_paradrop.rgd", "DShK HMG Paradrop", None), a("attrib/commander_ability/soviet/commander/ability/rally_point.rgd", "Airborne Rally Points", None), a("attrib/commander_ability/soviet/commander/passive/guards_airbourne_troops.rgd", "Airbourne Guards Troops", None), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_rocket_run.rgd", "IL-2 Anti-Tank Rocket Run", None)], None),
    c("attrib/commander/soviet/anti_infantry_tactics.rgd", 5926, Faction::Soviet, "Anti-Infantry Tactics", "Icons_commander_portrait_soviets_commander_01_small", [a("attrib/commander_ability/soviet/commander/passive/assault_guards.rgd", "Assault Guards", None), a("attrib/commander_ability/soviet/commander/passive/tank_traps.rgd", "Advanced Fortifications", None), a("attrib/commander_ability/soviet/commander/ability/fire_artillery.rgd", "Incendiary Artillery Barrage", Some(K::IncendiaryBarrage)), a("attrib/commander_ability/soviet/commander/ability/fear_propaganda.rgd", "Fear Propaganda Artillery", None), a("attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd", "KV-8 Flamethrower Tank", Some(K::CallInKv8))], None),
    c("attrib/commander/soviet/conscripts_support_tactics.rgd", 5922, Faction::Soviet, "Conscripts Support Tactics", "Icons_commander_portrait_soviets_commander_02_small", [a("attrib/commander_ability/soviet/commander/passive/kv1_unlock.rgd", "KV-1 Heavy Tank", Some(K::CallInKv1)), a("attrib/commander_ability/soviet/commander/passive/conscript_repair_kit.rgd", "Conscript Repair Kit", None), a("attrib/commander_ability/soviet/commander/passive/conscript_assault_package.rgd", "Conscript Assault Package Upgrade", None), a("attrib/commander_ability/soviet/commander/passive/rapid_conscription.rgd", "Rapid Conscription", None), a("attrib/commander_ability/soviet/commander/ability/shock_152mm_artillery.rgd", "152mm Artillery Strike", None)], None),
    c("attrib/commander/soviet/guard_motor_coordination_tactics.rgd", 5575, Faction::Soviet, "Guard Motor Coordination Tactics", "Icons_commander_portrait_soviets_commander_03_small", [a("attrib/commander_ability/soviet/commander/passive/guard_troops.rgd", "Guards Rifle Infantry", Some(K::CallInGuards)), a("attrib/commander_ability/soviet/commander/passive/hm120_mortar_unlock.rgd", "HM-38 120mm Mortar Squad", Some(K::HeavyMortarBarrage)), a("attrib/commander_ability/soviet/commander/ability/mark_vehicle.rgd", "Mark Vehicle", Some(K::MarkVehicle)), a("attrib/commander_ability/soviet/commander/passive/t34_85_unlock.rgd", "T-34/85 Medium Tank", Some(K::CallInT3485)), a("attrib/commander_ability/soviet/commander/passive/vehicle_self_repair_training.rgd", "Vehicle Crew Repair Training", Some(K::VehicleCrewRepair))], Some(CommanderId::GuardMotor)),
    c("attrib/commander/soviet/guard_rifle_anti_tank_tactics.rgd", 5576, Faction::Soviet, "Guard Rifle Combined Arms Tactics", "Icons_commander_portrait_soviets_commander_04_small", [a("attrib/commander_ability/soviet/commander/passive/guard_troops.rgd", "Guards Rifle Infantry", Some(K::CallInGuards)), a("attrib/commander_ability/soviet/commander/passive/kv1_unlock.rgd", "KV-1 Heavy Tank", Some(K::CallInKv1)), a("attrib/commander_ability/soviet/commander/passive/tank_traps.rgd", "Advanced Fortifications", None), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack_advanced.rgd", "IL-2 Sturmovik Strafing Run", Some(K::Il2SturmovikRun)), a("attrib/commander_ability/soviet/commander/passive/ml_20_howitzer_unlock.rgd", "ML-20 152mm Gun-Howitzer", None)], Some(CommanderId::CombinedArms)),
    c("attrib/commander/soviet/mechanized_support.rgd", 5924, Faction::Soviet, "Mechanized Support Tactics", "Icons_commander_portrait_soviets_commander_05_small", [a("attrib/commander_ability/soviet/commander/passive/guard_troops.rgd", "Guards Rifle Infantry", Some(K::CallInGuards)), a("attrib/commander_ability/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd", "Anti-Tank Gun Ambush Tactics", Some(K::AtAmbushTactics)), a("attrib/commander_ability/soviet/commander/ability/mark_vehicle.rgd", "Mark Vehicle", Some(K::MarkVehicle)), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack_advanced.rgd", "IL-2 Sturmovik Strafing Run", Some(K::Il2SturmovikRun)), a("attrib/commander_ability/soviet/commander/passive/isu152_unlock.rgd", "ISU-152 Heavy Assault Gun", None)], None),
    c("attrib/commander/soviet/nkvd_rifle_disruption_tactics.rgd", 5578, Faction::Soviet, "NKVD Rifle Disruption Tactics", "Icons_commander_portrait_soviets_commander_06_small", [a("attrib/commander_ability/soviet/commander/passive/radio_intercept.rgd", "Radio Intercept", None), a("attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd", "KV-8 Flamethrower Tank", Some(K::CallInKv8)), a("attrib/commander_ability/soviet/commander/ability/scorched_earth_policy_mp.rgd", "Scorched Earth Policy", None), a("attrib/commander_ability/soviet/commander/passive/commissar_officer_squad.rgd", "Commissar Command Squad", None), a("attrib/commander_ability/soviet/commander/ability/anti_tank_overwatch.rgd", "Anti-Tank Overwatch", None)], None),
    c("attrib/commander/soviet/shock_motor_heavy_tactics.rgd", 5579, Faction::Soviet, "Shock Motor Heavy Tactics", "Icons_commander_portrait_soviets_commander_07_small", [a("attrib/commander_ability/soviet/commander/passive/isu152_unlock.rgd", "ISU-152 Heavy Assault Gun", None), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack_advanced.rgd", "IL-2 Sturmovik Strafing Run", Some(K::Il2SturmovikRun)), a("attrib/commander_ability/soviet/commander/passive/conscript_repair_kit.rgd", "Conscript Repair Kit", None), a("attrib/commander_ability/soviet/commander/passive/tank_detection.rgd", "Armored Vehicle Detection", None), a("attrib/commander_ability/soviet/commander/passive/shock_troops.rgd", "Shock Troops", Some(K::CallInShocks))], None),
    c("attrib/commander/soviet/shock_rifle_frontline_tactics.rgd", 5580, Faction::Soviet, "Shock Rifle Frontline Tactics", "Icons_commander_portrait_soviets_commander_08_small", [a("attrib/commander_ability/soviet/commander/passive/shock_troops.rgd", "Shock Troops", Some(K::CallInShocks)), a("attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd", "KV-8 Flamethrower Tank", Some(K::CallInKv8)), a("attrib/commander_ability/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd", "Anti-Tank Gun Ambush Tactics", Some(K::AtAmbushTactics)), a("attrib/commander_ability/soviet/commander/ability/fire_artillery.rgd", "Incendiary Artillery Barrage", Some(K::IncendiaryBarrage)), a("attrib/commander_ability/soviet/commander/passive/is-2_support.rgd", "IS-2 Heavy Tank", Some(K::CallInIs2))], Some(CommanderId::ShockRifle)),
    c("attrib/commander/soviet/soviet_community_defense.rgd", 7546, Faction::Soviet, "Defensive Tactics (Community)", "Icons_commander_portrait_soviets_commander_16_small", [a("attrib/commander_ability/soviet/commander/passive/dshk_machinegun.rgd", "DShK 38 Heavy Machine Gun", None), a("attrib/commander_ability/soviet/commander/passive/tank_traps.rgd", "Advanced Fortifications", None), a("attrib/commander_ability/soviet/commander/ability/anti_tank_overwatch.rgd", "Anti-Tank Overwatch", None), a("attrib/commander_ability/soviet/commander/passive/hm120_mortar_unlock.rgd", "HM-38 120mm Mortar Squad", Some(K::HeavyMortarBarrage)), a("attrib/commander_ability/soviet/commander/passive/m-42_at_gun.rgd", "M-42 45mm AT Gun", None)], None),
    c("attrib/commander/soviet/soviet_counterattack.rgd", 7246, Faction::Soviet, "Counterattack Tactics", "Icons_commander_portrait_soviets_commander_14_small", [a("attrib/commander_ability/soviet/commander/passive/kv1_unlock.rgd", "KV-1 Heavy Tank", Some(K::CallInKv1)), a("attrib/commander_ability/soviet/commander/ability/il-2_recon.rgd", "Recon Overflight", Some(K::Il2ReconSmoke)), a("attrib/commander_ability/soviet/commander/passive/shock_troops.rgd", "Shock Troops", Some(K::CallInShocks)), a("attrib/commander_ability/soviet/commander/passive/howtizer_203mm.rgd", "B-4 203mm Howitzer", None), a("attrib/commander_ability/soviet/commander/ability/for_mother_russia.rgd", "For Mother Russia", None)], None),
    c("attrib/commander/soviet/soviet_industry_commander.rgd", 7543, Faction::Soviet, "Soviet Industry Tactics", "Icons_commander_portrait_soviets_commander_18_small", [a("attrib/commander_ability/soviet/commander/passive/zis_6_supply_truck.rgd", "ZIS-6 Supply Truck", None), a("attrib/commander_ability/soviet/commander/passive/kv2_unlock.rgd", "KV-2 Heavy Assault Tank", None), a("attrib/commander_ability/soviet/commander/passive/repair_bunker.rgd", "Repair Station", None), a("attrib/commander_ability/soviet/commander/ability/il-2_recon.rgd", "Recon Overflight", Some(K::Il2ReconSmoke)), a("attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd", "KV-8 Flamethrower Tank", Some(K::CallInKv8))], None),
    c("attrib/commander/soviet/soviet_lend_lease.rgd", 258974, Faction::Soviet, "Lend Lease Tactics", "Icons_commander_portrait_soviets_commander_20_small", [a("attrib/commander_ability/soviet/commander/passive/dshk_machinegun.rgd", "DShK 38 Heavy Machine Gun", None), a("attrib/commander_ability/soviet/commander/passive/conscript_repair_kit.rgd", "Conscript Repair Kit", None), a("attrib/commander_ability/soviet/commander/ability/sherman_soviet_dispatch.rgd", "M4C Sherman", None), a("attrib/commander_ability/soviet/commander/passive/assault_guards.rgd", "Assault Guards", None), a("attrib/commander_ability/soviet/commander/passive/zis_6_supply_truck.rgd", "ZIS-6 Supply Truck", None)], None),
    c("attrib/commander/soviet/soviet_no_retreat.rgd", 7544, Faction::Soviet, "Not One Step Back Tactics", "Icons_commander_portrait_soviet_commander_19", [a("attrib/commander_ability/soviet/commander/passive/order227.rgd", "No Retreat No Surrender!", None), a("attrib/commander_ability/soviet/commander/passive/manpower_blitz.rgd", "Manpower Blitz", None), a("attrib/commander_ability/soviet/commander/ability/hold_the_line.rgd", "Hold the Line!", None), a("attrib/commander_ability/soviet/commander/ability/scorched_earth_policy_mp.rgd", "Scorched Earth Policy", None), a("attrib/commander_ability/soviet/commander/passive/commissar_squad.rgd", "Commissar Squad", None)], None),
    c("attrib/commander/soviet/soviet_partisan.rgd", 7542, Faction::Soviet, "Partisan Tactics", "Icons_commander_portrait_soviets_commander_17_small", [a("attrib/commander_ability/soviet/commander/passive/partisan_commander_troops.rgd", "Partisan Troops", None), a("attrib/commander_ability/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd", "Anti-Tank Gun Ambush Tactics", Some(K::AtAmbushTactics)), a("attrib/commander_ability/soviet/commander/ability/spy_network.rgd", "Spy Network", None), a("attrib/commander_ability/soviet/commander/ability/mark_vehicle.rgd", "Mark Vehicle", Some(K::MarkVehicle)), a("attrib/commander_ability/soviet/commander/passive/radio_intercept.rgd", "Radio Intercept", None)], None),
    c("attrib/commander/soviet/soviet_tank_hunters.rgd", 7545, Faction::Soviet, "Tank Hunter Tactics", "Icons_commander_portrait_soviets_commander_22_small", [a("attrib/commander_ability/soviet/commander/passive/tank_hunter_ambush_tactics.rgd", "Tank Hunter Ambush Tactics", None), a("attrib/commander_ability/soviet/commander/ability/il-2_anti_tank_bomb.rgd", "IL-2 PTAB Anti-Tank Bombing Run", None), a("attrib/commander_ability/soviet/commander/passive/howtizer_203mm.rgd", "B-4 203mm Howitzer", None), a("attrib/commander_ability/soviet/commander/passive/light_anti_vehicle_mines.rgd", "Anti-Tank Fortifications", None), a("attrib/commander_ability/soviet/commander/passive/conscript_ptrs.rgd", "Conscript PTRS Package", None)], None),
    c("attrib/commander/soviet/soviet_urban.rgd", 7247, Faction::Soviet, "Urban Defense Tactics", "Icons_commander_portrait_soviets_commander_15_small", [a("attrib/commander_ability/soviet/commander/passive/shock_troops.rgd", "Shock Troops", Some(K::CallInShocks)), a("attrib/commander_ability/soviet/commander/passive/m-42_at_gun.rgd", "M-42 45mm AT Gun", None), a("attrib/commander_ability/soviet/commander/ability/forward_hq.rgd", "Forward Headquarters", None), a("attrib/commander_ability/soviet/commander/ability/booby_trap.rgd", "Booby Trap Territory", None), a("attrib/commander_ability/soviet/commander/passive/kv2_unlock.rgd", "KV-2 Heavy Assault Tank", None)], None),
    c("attrib/commander/soviet/soviet_war_machine.rgd", 5923, Faction::Soviet, "Armored Assault Tactics", "Icons_commander_portrait_soviets_commander_09_small", [a("attrib/commander_ability/soviet/commander/passive/radio_intercept.rgd", "Radio Intercept", None), a("attrib/commander_ability/soviet/commander/passive/vehicle_self_repair_training.rgd", "Vehicle Crew Repair Training", Some(K::VehicleCrewRepair)), a("attrib/commander_ability/soviet/commander/passive/is-2_support.rgd", "IS-2 Heavy Tank", Some(K::CallInIs2)), a("attrib/commander_ability/soviet/commander/passive/t34_85_unlock.rgd", "T-34/85 Medium Tank", Some(K::CallInT3485)), a("attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack.rgd", "IL-2 Sturmovik Attacks", None)], None),
    c("attrib/commander/soviet/terror_tactics.rgd", 5925, Faction::Soviet, "Terror Tactics", "Icons_commander_portrait_soviets_commander_10_small", [a("attrib/commander_ability/soviet/commander/passive/guards_airbourne_troops.rgd", "Airbourne Guards Troops", None), a("attrib/commander_ability/soviet/commander/ability/il-2_bomb_strike.rgd", "IL-2 Precision Bombing Strike", None), a("attrib/commander_ability/soviet/commander/ability/fear_propaganda.rgd", "Fear Propaganda Artillery", None), a("attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd", "KV-8 Flamethrower Tank", Some(K::CallInKv8)), a("attrib/commander_ability/soviet/commander/passive/ml_20_howitzer_unlock.rgd", "ML-20 152mm Gun-Howitzer", None)], None),
    c("attrib/commander/west_german/okw_battlefield_reconnaissance_doctrine.rgd", 450495, Faction::Okw, "Overwatch Doctrine", "Icons_commander_portrait_west_german_commander_23_small", [a("attrib/commander_ability/west_german/commander/ability/for_the_father_land.rgd", "For The Fatherland!", None), a("attrib/commander_ability/west_german/commander/ability/okw_sector_assault.rgd", "Sector Assault", None), a("attrib/commander_ability/west_german/commander/passive/early_warning_systems.rgd", "Early Warning Systems", None), a("attrib/commander_ability/west_german/commander/passive/howitzer_105mm_emplacement_okw.rgd", "leFH 18 Artillery", None), a("attrib/commander_ability/west_german/commander/ability/jaeger_light_infantry_recon_dispatch.rgd", "Jaeger Light Infantry Recon Squad", None)], None),
    c("attrib/commander/west_german/okw_breakthrough_doctrine.rgd", 186419, Faction::Okw, "Breakthrough Doctrine", "Icons_commander_portrait_west_german_commander_03_small", [a("attrib/commander_ability/west_german/commander/ability/assault_artillery.rgd", "Assault Artillery", Some(K::AssaultArtillery)), a("attrib/commander_ability/west_german/commander/passive/breakthrough_tactics.rgd", "Breakthrough Tactics", Some(K::BreakthroughTactics)), a("attrib/commander_ability/west_german/commander/ability/panzerfusiler_dispatch.rgd", "Panzerfüsiliers", Some(K::PanzerfusilierDispatch)), a("attrib/commander_ability/west_german/commander/ability/jagdtiger.rgd", "\"Jagdtiger\" Panzerjäger Tiger Ausf. B", Some(K::CallInKingTiger)), a("attrib/commander_ability/west_german/commander/ability/terror_officer.rgd", "Sturm Offizier", Some(K::TerrorOfficer))], Some(CommanderId::Breakthrough)),
    c("attrib/commander/west_german/okw_elite_armored_doctrine.rgd", 257800, Faction::Okw, "Elite Armored Doctrine", "Icons_commander_portrait_west_german_commander_06_small", [a("attrib/commander_ability/west_german/commander/ability/scout_car_221_dispatch.rgd", "Sd.KFz. 221", None), a("attrib/commander_ability/west_german/commander/passive/vehicle_critical_repair.rgd", "Emergency Repairs", None), a("attrib/commander_ability/west_german/commander/passive/tank_commander_unlock.rgd", "Panzer Commander", None), a("attrib/commander_ability/west_german/commander/ability/heat_shells.rgd", "High Explosive Anti-Tank (HEAT) Shells", None), a("attrib/commander_ability/west_german/commander/ability/sturmtiger_dispatch.rgd", "Sturmtiger", None)], None),
    c("attrib/commander/west_german/okw_firestorm_doctrine.rgd", 450494, Faction::Okw, "Feuersturm Doctrine", "Icons_commander_portrait_west_german_commander_07_small", [a("attrib/commander_ability/west_german/commander/passive/pyro_volks.rgd", "Assault Package", None), a("attrib/commander_ability/west_german/commander/passive/incendiary_munitions.rgd", "Incendiary Munitions", None), a("attrib/commander_ability/west_german/commander/ability/opel_blitz_dispatch.rgd", "Opel Blitz Truck", None), a("attrib/commander_ability/west_german/commander/ability/flammpanzer_38t_hetzer.rgd", "Flammpanzer 38 'Hetzer'", None), a("attrib/commander_ability/west_german/commander/ability/rocket_artillery_support.rgd", "Rocket Barrage", None)], None),
    c("attrib/commander/west_german/okw_fortifications_doctrine.rgd", 259929, Faction::Okw, "Fortifications Doctrine", "Icons_commander_portrait_west_german_commander_05_small", [a("attrib/commander_ability/west_german/commander/passive/heavy_fortifications.rgd", "Heavy Fortifications", Some(K::HeavyFortifications)), a("attrib/commander_ability/german/commander/passive/pak_43_emplacement.rgd", "Pak 43 Emplacement", Some(K::Pak43Emplacement)), a("attrib/commander_ability/west_german/commander/ability/zeroing_artillery.rgd", "Zeroing Artillery", None), a("attrib/commander_ability/west_german/commander/passive/howitzer_105mm_emplacement_okw.rgd", "leFH 18 Artillery", None), a("attrib/commander_ability/west_german/commander/ability/for_the_father_land.rgd", "For The Fatherland!", None)], None),
    c("attrib/commander/west_german/okw_grand_offensive_doctrine.rgd", 452452, Faction::Okw, "Grand Offensive Doctrine", "Icons_commander_portrait_west_german_commander_grand", [a("attrib/commander_ability/west_german/commander/ability/panzerfusiler_dispatch.rgd", "Panzerfüsiliers", Some(K::PanzerfusilierDispatch)), a("attrib/commander_ability/west_german/commander/ability/stuka_smoke_bomb_okw.rgd", "Stuka Smoke Drop", Some(K::StukaSmoke)), a("attrib/commander_ability/west_german/commander/passive/infrared_stg44.rgd", "Infrared StG44 Package", Some(K::InfraredStg44)), a("attrib/commander_ability/west_german/commander/passive/tank_commander_unlock.rgd", "Panzer Commander", None), a("attrib/commander_ability/west_german/commander/passive/tiger_tank_okw.rgd", "Tiger Tank", None)], None),
    c("attrib/commander/west_german/okw_luftwaffe_ground_forces_doctrine.rgd", 186418, Faction::Okw, "Luftwaffe Ground Forces Doctrine", "Icons_commander_portrait_west_german_commander_02_small", [a("attrib/commander_ability/west_german/commander/ability/fallschrimjager_dispatch.rgd", "Fallschirmjäger", Some(K::Fallschirmjager)), a("attrib/commander_ability/west_german/commander/ability/stuka_smoke_bomb_okw.rgd", "Stuka Smoke Drop", Some(K::StukaSmoke)), a("attrib/commander_ability/west_german/commander/ability/valiant_assault.rgd", "Valiant Assault", Some(K::ValiantAssault)), a("attrib/commander_ability/west_german/commander/passive/heavy_fortifications.rgd", "Heavy Fortifications", Some(K::HeavyFortifications)), a("attrib/commander_ability/west_german/commander/ability/airborne_assault.rgd", "Airborne Assault", Some(K::AirborneAssault))], Some(CommanderId::LuftwaffeGround)),
    c("attrib/commander/west_german/okw_scavenge_doctrine.rgd", 259657, Faction::Okw, "Scavenge Doctrine", "Icons_commander_portrait_west_german_commander_04_small", [a("attrib/commander_ability/west_german/commander/passive/infiltration_tactics.rgd", "Infiltration Tactics", Some(K::InfiltrationTactics)), a("attrib/commander_ability/west_german/commander/passive/through_salvage.rgd", "Thorough Salvage", None), a("attrib/commander_ability/west_german/commander/ability/howitzer_105mm_offmap_barrage.rgd", "105mm Howitzer Barrage", None), a("attrib/commander_ability/west_german/commander/ability/jaeger_light_infantry_recon_dispatch.rgd", "Jaeger Light Infantry Recon Squad", None), a("attrib/commander_ability/west_german/commander/ability/ostwind_dispatch.rgd", "Flakpanzer IV Ostwind", None)], None),
    c("attrib/commander/west_german/okw_special_operations_doctrine.rgd", 186417, Faction::Okw, "Special Operations Doctrine", "Icons_commander_portrait_west_german_commander_01_small", [a("attrib/commander_ability/west_german/commander/ability/terror_officer.rgd", "Sturm Offizier", Some(K::TerrorOfficer)), a("attrib/commander_ability/west_german/commander/passive/infiltration_tactics.rgd", "Infiltration Tactics", Some(K::InfiltrationTactics)), a("attrib/commander_ability/west_german/commander/passive/radio_silence.rgd", "Radio Silence", Some(K::RadioSilence)), a("attrib/commander_ability/west_german/commander/ability/command_panther.rgd", "Panther Command Tank", Some(K::CommandPanther)), a("attrib/commander_ability/west_german/commander/passive/infrared_stg44.rgd", "Infrared StG44 Package", Some(K::InfraredStg44))], Some(CommanderId::SpecialOperations)),
];

/// Every retail multiplayer intel bulletin, in archive path order (332 rows: the 320
/// multiplayer bulletins plus the 12 US Forces Ardennes Assault rewards).
#[rustfmt::skip]
pub static RETAIL_BULLETINS: &[RetailBulletin] = &[
    // Ardennes Assault reward bulletins (`ardennes_rewards`): retail lists them for US Forces
    // multiplayer loadouts with rarity `reward`.
    b("attrib/intel_bulletin/ardennes_rewards/airborne/assassinate.rgd", 395920, &[Faction::UsForces], "Assassinate", "Pathfinders have 5% increased sight range and 2% increased accuracy.", "Icons_intel_bulletins_infantry_aef_pathfinder_assassinate", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/airborne/extra_munitions.rgd", 395921, &[Faction::UsForces], "Extra Munitions", "Munitions Caches are 5% cheaper and 10% quicker to build.", "Icons_intel_bulletins_buildings_aef_cache_munitions_cost", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/airborne/fast_capture.rgd", 395919, &[Faction::UsForces], "Fast Capture", "Pathfinders and Paratroopers capture and decapture territory 5% faster.", "Icons_intel_bulletins_infantry_aef_paratrooper_capture", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/mechanized/backbone_army.rgd", 395923, &[Faction::UsForces], "Backbone of the Army", "Riflemen and Rear Echelon Troops train and reinforce 10% faster.", "Icons_intel_bulletins_infantry_aef_riflemen_build", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/mechanized/lmg_supplies.rgd", 395922, &[Faction::UsForces], "LMG & Bazooka Supplies", "Unlocking the M1918A2 Browning Automatic Rifle and Bazooka costs 10% less.", "Icons_intel_bulletins_infantry_aef_bazooka_lmg_cost", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/mechanized/priority_fuel.rgd", 395924, &[Faction::UsForces], "Priority Fuel", "Fuel Caches are 5% cheaper and 10% faster to build.", "Icons_intel_bulletins_buildings_aef_cache_fuel_cost", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/ranger/grenade_supplies.rgd", 395927, &[Faction::UsForces], "Grenade Supplies", "Riflemen, Lieutenant, and Paratrooper grenades cost 7% less to use and recharge 5% faster.", "Icons_intel_bulletins_infantry_aef_grenade_cost", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/ranger/officer_rally.rgd", 395926, &[Faction::UsForces], "Officer Rally", "The Lieutenant, Captain, and Major reduce the suppression taken by nearby infantry units by 6%.", "Icons_intel_bulletins_infantry_aef_officer_rally", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/ranger/veteran_medic.rgd", 395925, &[Faction::UsForces], "Veteran Medic", "The WC51 Ambulance's build time is 10% faster.", "Icons_intel_bulletins_lightvehicle_aef_ambulance_build_time", "light_vehicles", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/support/abundant_team_weapons.rgd", 395930, &[Faction::UsForces], "Abundant Team Weapons", "The M1 57mm Anti-Tank Gun, M1 75mm Pack Howitzer, and M2HB .50 cal Heavy Machine Gun are 8% faster to build.", "Icons_intel_bulletins_teamweapons_aef_team_weapons_build", "at_guns", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/support/bazooka_stores.rgd", 395931, &[Faction::UsForces], "Bazooka Range", "Bazooka's get a 5% range increase", "Icons_intel_bulletins_infantry_aef_bazooka_range", "infantry", "reward"),
    b("attrib/intel_bulletin/ardennes_rewards/support/cheap_team_weapons.rgd", 395929, &[Faction::UsForces], "Cheap Team Weapons", "The M1 57mm Anti-Tank Gun, M1 75mm Pack Howitzer, and M2HB .50 cal Heavy Machine Gun are 5% cheaper.", "Icons_intel_bulletins_teamweapons_aef_team_weapons_cost", "at_guns", "reward"),
    b("attrib/intel_bulletin/artillery/b4/kill_tanks_b4.rgd", 18438, &[Faction::Soviet], "BOOM", "Scatter is reduced by 3% for the B4 Howitzer", "Icons_intel_bulletins_artillery_sov_b4_acc", "artillery", "rare"),
    b("attrib/intel_bulletin/artillery/build_katyusha_panzerwerfer.rgd", 5857, &[Faction::Soviet, Faction::Wehrmacht], "Artillery Production I", "BM-13 Katyushas and Panzerwerfers build 50% faster.", "Icons_intel_bulletins_artillery_artillery10", "light_vehicles", "common"),
    b("attrib/intel_bulletin/artillery/build_ml20_fh18.rgd", 5858, &[Faction::Soviet, Faction::Wehrmacht], "Artillery Production II", "ML-20 152mm Gun-Howitzers and leFH 18 Artillery build 50% faster.", "Icons_intel_bulletins_artillery_artillery11", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/fh18/kill_mortar_hmg_fh18.rgd", 5805, &[Faction::Wehrmacht], "Sitting Ducks", "leFH 18 Artillery Barrage ability recharges 5% faster.", "Icons_intel_bulletins_artillery_ger_lefh18_recharge", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/fh18/kill_vehicles_fh18.rgd", 5804, &[Faction::Wehrmacht], "Wrong Place, Wrong Time", "leFH 18 Howitzer gains veterancy 10% faster.", "Icons_intel_bulletins_artillery_ger_lefh18_vet", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/katyusha/ability_squad_kills_katyusha.rgd", 5807, &[Faction::Soviet], "Missiles Everywhere!", "BM-13 Katyushas gain veterancy 10% faster.", "Icons_intel_bulletins_artillery_sov_katyusha_vet", "light_vehicles", "common"),
    b("attrib/intel_bulletin/artillery/katyusha/kill_building_infantry_katyusha.rgd", 5806, &[Faction::Soviet], "Blow It All Up!", "BM-13 Katyushas rockets have 4% increased penetration.", "Icons_intel_bulletins_artillery_sov_katyusha_ap", "light_vehicles", "common"),
    b("attrib/intel_bulletin/artillery/ml20/kill_elefant_ml20.rgd", 5800, &[Faction::Soviet], "Long Distance Combat", "ML-20 152mm Gun-Howitzers barrage ability fires 3% more accurately.", "Icons_intel_bulletins_artillery_sov_ml20_acc", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/ml20/kill_fh18_ml20.rgd", 5802, &[Faction::Soviet], "Outranged", "ML-20 152mm Gun-Howitzers fire 4% faster.", "Icons_intel_bulletins_artillery_sov_ml20_reload", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/ml20/kill_infantry_ml20.rgd", 5801, &[Faction::Soviet], "Never Know What Hit 'Em", "ML-20 152mm Gun-Howitzer recharges 5% faster.", "Icons_intel_bulletins_artillery_sov_ml20_recharge", "artillery", "common"),
    b("attrib/intel_bulletin/artillery/panzerwerfer/ability_panzerwerfer.rgd", 5809, &[Faction::Wehrmacht], "Rocket Siege", "Panzerwerfers have 4% increased armor penetration.", "Icons_intel_bulletins_artillery_ger_panzerwerfer_ap", "light_vehicles", "common"),
    b("attrib/intel_bulletin/artillery/panzerwerfer/kill_infantry_panzerwerfer.rgd", 5808, &[Faction::Wehrmacht], "Death from Above", "Panzerwerfers recharges 5% faster.", "Icons_intel_bulletins_artillery_ger_panzerwerfer_recharge", "light_vehicles", "common"),
    b("attrib/intel_bulletin/assault_guns/brummbar/kill_conscripts_infantry_brummbar.rgd", 5822, &[Faction::Wehrmacht], "Infantry Annihilator", "Sturmpanzer IV \"Brummbars\" reload 4% faster.", "Icons_intel_bulletins_assault_gun_assaultgun16", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/brummbar/vet_squad_kills_brummbar.rgd", 5823, &[Faction::Wehrmacht], "Sturmpanzer IV Specialist", "Sturmpanzer IV \"Brummbars\" gain veterancy 10% faster.", "Icons_intel_bulletins_assault_gun_assaultgun15", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/build_brummbar_isu152_su85.rgd", 5855, &[Faction::Soviet, Faction::Wehrmacht], "Assault Gun Production I", "Sturmpanzer IV \"Brummbars\" and SU-85s build 10% faster, and the ISU-152 dispatch ability recharges 10% faster.", "Icons_intel_bulletins_assault_gun_assaultgun10", "medium_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/build_su75_stug.rgd", 5856, &[Faction::Soviet, Faction::Wehrmacht], "Assault Gun Production II", "SU-76s and StuG IIIs build 10% faster.", "Icons_intel_bulletins_assault_gun_assaultgun11", "medium_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/isu152/kill_buildings_vehicles_isu152.rgd", 5826, &[Faction::Soviet], "Nothing Left Standing", "ISU-152s reload 4% faster.", "Icons_intel_bulletins_assault_gun_sov_isu152_reload", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/assault_guns/isu152/kill_panther_tiger_isu152.rgd", 5827, &[Faction::Soviet], "Beast Killer", "ISU-152s have 4% increased armor and a 5% faster rotation rate.", "Icons_intel_bulletins_assault_gun_sov_isu152_armor_rotation", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/assault_guns/officer_assault.rgd", 6105, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Assault Gun", "StuG III's and SU-76s have 6% increased rotation rate", "Icons_intel_bulletins_assault_gun_assaultgun13", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/assault_guns/recruit_assault.rgd", 6104, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Assault Gun", "The StuG III and SU-76 reload 4% faster.", "Icons_intel_bulletins_assault_gun_assaultgun19", "light_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/stug/build_kill_vehicles_stug.rgd", 5825, &[Faction::Wehrmacht], "StuG Lover", "StuG IIIs build 5% faster and gain veterancy 5% faster.", "Icons_intel_bulletins_assault_gun_ger_stug_build_vet", "medium_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/stug/kill_200_units_stuge.rgd", 18435, &[Faction::Wehrmacht], "Makeshift Artillery", "Reload time for the Stug III E is reduced by 3%", "Icons_intel_bulletins_assault_gun_ger_stug_e_reload", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/assault_guns/stug/kill_t3476_stug.rgd", 5824, &[Faction::Wehrmacht], "Destined for Destruction", "StuG IIIs have 4% increased armor penetration.", "Icons_intel_bulletins_assault_gun_ger_stug_ap", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/assault_guns/su76/ability_kill_vehicles_su76.rgd", 5830, &[Faction::Soviet], "Indirect but Deadly", "The SU-76 Barrage recharges 5% faster.", "Icons_intel_bulletins_assault_gun_assaultgun09", "light_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/su76/vet_kill_medtank_su76.rgd", 5829, &[Faction::Soviet], "SU-76 Specialist", "SU-76s gain veterancy 10% faster.", "Icons_intel_bulletins_assault_gun_assaultgun08", "light_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/su85/kill_heavytank_su85.rgd", 5828, &[Faction::Soviet], "Tank Destroyer", "SU-85s have 4% increased armor penetration.", "Icons_intel_bulletins_assault_gun_assaultgun18", "medium_tanks", "common"),
    b("attrib/intel_bulletin/assault_guns/veteran_assault.rgd", 6106, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Assault Gun", "The StuG III and SU-76 reload 2% faster and have 6% increased rotation rate.", "Icons_intel_bulletins_assault_gun_assaultgun20", "light_tanks", "rare"),
    b("attrib/intel_bulletin/at-guns/build_pak40_pak43_zis3.rgd", 5859, &[Faction::Soviet, Faction::Wehrmacht], "Anti-tank Gun Production I", "Pak40, Pak43, and ZiS-3 Field Guns build 50% faster.", "Icons_intel_bulletins_at_gun_atgun09", "at_guns", "common"),
    b("attrib/intel_bulletin/at-guns/m-42/kill_5_tigers.rgd", 18439, &[Faction::Soviet], "Size Doesn't Matter", "Reload time reduced by 3% for M-42 AT guns", "Icons_intel_bulletins_at_gun_atgun16", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/at-guns/officer_atgun.rgd", 6109, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Anti-tank Gun", "Pak40 and ZiS-3 76mm Divisional Field Guns have 3% increased armor penetration.", "Icons_intel_bulletins_at_gun_atgun12", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/at-guns/pak40/build_kill_mediumtank_pak40.rgd", 5797, &[Faction::Wehrmacht], "\"Pak\"s Quite a Punch", "Pak40 Anti-tank Guns build 10% faster.", "Icons_intel_bulletins_at_gun_atgun06", "at_guns", "common"),
    b("attrib/intel_bulletin/at-guns/pak40/kill_lightvehicles_pak40.rgd", 5796, &[Faction::Wehrmacht], "Knife through Butter", "Pak40 Anti-tank Guns have 4% faster weapon reload speed.", "Icons_intel_bulletins_at_gun_atgun05", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/at-guns/pak43/build_kill_is2_pak43.rgd", 5799, &[Faction::Wehrmacht], "Unstoppable Force", "Pak43 Anti-Tank Guns build 10% faster.", "Icons_intel_bulletins_at_gun_atgun15", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/at-guns/pak43/vet_pak43.rgd", 5798, &[Faction::Wehrmacht], "Pak43 Specialist", "Pak43 Anti-tank Guns gain veterancy 10% faster.", "Icons_intel_bulletins_at_gun_atgun07", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/at-guns/recruit_atgun.rgd", 5918, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Anti-tank Gun", "Pak40 and ZiS-3 76mm Divisional Field Guns have 2% increased armor penetration.", "Icons_intel_bulletins_at_gun_atgun17", "at_guns", "common"),
    b("attrib/intel_bulletin/at-guns/veteran_atgun.rgd", 6110, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Anti-tank Gun", "Pak40 and ZiS-3 76mm Divisional Field Guns have 4% increased armor penetration.", "Icons_intel_bulletins_at_gun_atgun19", "at_guns", "rare"),
    b("attrib/intel_bulletin/at-guns/zis3/ability_he_rounds_zis3.rgd", 5795, &[Faction::Soviet], "Explosivist", "The ZiS-3 Field Gun Light Artillery Barrage ability costs 3% less to use.", "Icons_intel_bulletins_at_gun_atgun04", "at_guns", "common"),
    b("attrib/intel_bulletin/at-guns/zis3/kill_medtank_zis3.rgd", 5794, &[Faction::Soviet], "Penetrating Performance", "ZiS-3 Field Guns reload 4% faster.", "Icons_intel_bulletins_at_gun_atgun16", "at_guns", "common"),
    b("attrib/intel_bulletin/brits_units/assault_guns/sexton/vet_sexton.rgd", 450293, &[Faction::British], "Say your Prayers", "Sexton Self-Propelled Artillery gains veterancy 10% faster.", "Icons_intel_bulletins_artillery_british_sexton_vet", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/brits_units/atguns/atgun_officer_6lb.rgd", 450225, &[Faction::British], "Officer Training: Anti-tank Gun", "The Ordnance QF 6-Pounder Anti-tank Gun has a 3% increased armor penetration.", "Icons_intel_bulletins_at_gun_british_6pounder02", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/brits_units/atguns/atgun_recruit_6lb.rgd", 450226, &[Faction::British], "Recruit Training: Anti-tank Gun", "The Ordnance QF 6-Pounder Anti-tank Gun has a 2% increased armor penetration.", "Icons_intel_bulletins_at_gun_british_6pounder01", "at_guns", "common"),
    b("attrib/intel_bulletin/brits_units/atguns/atgun_veteran_6lb.rgd", 450227, &[Faction::British], "Veteran Training: Anti-tank Gun", "The Ordnance QF 6-Pounder Anti-tank Gun has a 4% increased armor penetration.", "Icons_intel_bulletins_at_gun_british_6pounder03", "at_guns", "rare"),
    b("attrib/intel_bulletin/brits_units/emplacements/17_pounder/17_pounder_reload.rgd", 450283, &[Faction::British], "Ground & Pound!", "QF 17 Pounder AT Gun Emplacements reload 5% faster.", "Icons_intel_bulletins_at_gun_british_17pounder_reload", "artillery", "uncommon"),
    b("attrib/intel_bulletin/brits_units/emplacements/3_mortar/3_mortar_he_shell.rgd", 450515, &[Faction::British], "10-lb High Explosive Shell", "Unlocks the \"10-lb High Explosive Shells\" for the 3-Inch Mortar Emplacement.", "Icons_abilities_ability_british_load_he_mortar_shells", "artillery", "rare"),
    b("attrib/intel_bulletin/brits_units/emplacements/3_mortar/3_mortar_phos.rgd", 450516, &[Faction::British], "White Phosphorus Smoke Shell Mix", "Unlocks the \"White Phosphorus Barrage\" for the 3-Inch Mortar Emplacement.", "Icons_abilities_ability_british_load_white_phosperous_mortar_shells", "artillery", "rare"),
    b("attrib/intel_bulletin/brits_units/emplacements/3_mortar/3_mortar_scat.rgd", 450282, &[Faction::British], "Perry Mop Ends", "Scatter is reduced by 3% for the 3-Inch Mortar Emplacement.", "Icons_intel_bulletins_artillery_british_3inch_mortar_scat", "artillery", "rare"),
    b("attrib/intel_bulletin/brits_units/emplacements/bofors/armor_pro_bofors.rgd", 450284, &[Faction::British], "AAA Guns!", "Bofors QF 40mm Emplacements have 5% increased armor protection.", "Icons_intel_bulletins_buildings_british_bofors_armor", "artillery", "common"),
    b("attrib/intel_bulletin/brits_units/heavy_tanks/avre/build_avre.rgd", 450239, &[Faction::British], "All over a London Darby!", "The Churchill AVRE dispatch ability recharges 50% faster.", "Icons_intel_bulletins_heavytank_british_churchill_avre_dispatch", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/brits_units/heavy_tanks/churchill/armor_pen_churchill.rgd", 450246, &[Faction::British], "Knight of the Tank Table", "Churchill Mk. VII Infantry Tanks gain 4% increased armor penetration.", "Icons_intel_bulletins_heavytank_british_churchill_pen", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/brits_units/heavy_tanks/croc/croc_speed.rgd", 450240, &[Faction::British], "Jaws of Death", "Churchill Crocodiles have 5% increased maximum movement speed.", "Icons_intel_bulletins_heavytank_british_churchill_croc_speed", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/brits_units/hmgs/hmg_officer_vick.rgd", 450222, &[Faction::British], "Officer Training: Heavy Machine Gun", "Vickers Heavy Machine Guns have 3% increased accuracy.", "Icons_intel_bulletins_hmg_british_hmg02", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/brits_units/hmgs/hmg_recruit_vick.rgd", 450223, &[Faction::British], "Recruit Training: Heavy Machine Gun", "Vickers Heavy Machine Guns have 2% increased accuracy.", "Icons_intel_bulletins_hmg_british_hmg01", "hmgs", "common"),
    b("attrib/intel_bulletin/brits_units/hmgs/hmg_veteran_vick.rgd", 450224, &[Faction::British], "Veteran Training: Heavy Machine Gun", "Vickers Heavy Machine Guns reload 10% faster.", "Icons_intel_bulletins_hmg_british_hmg03", "hmgs", "rare"),
    b("attrib/intel_bulletin/brits_units/infantry/commando/commando_rifle_speed.rgd", 450256, &[Faction::British], "Hungry like the Bears!", "Commando submachine guns cool down 5% faster between shots.", "Icons_intel_bulletins_infantry_british_commando_cooldown", "infantry", "rare"),
    b("attrib/intel_bulletin/brits_units/infantry/commando/demo_cost_commando.rgd", 450285, &[Faction::British], "Bombshell", "The Commando's Demolition Charge ability costs 5% less.", "Icons_intel_bulletins_infantry_british_commando_cost", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/infantry_officer_tommy.rgd", 450205, &[Faction::British], "Officer Training: Infantry", "Infantry Section Squads will reload 3% faster.", "Icons_intel_bulletins_infantry_british_tommy02", "infantry", "uncommon"),
    b("attrib/intel_bulletin/brits_units/infantry/infantry_recruit_tommy.rgd", 450206, &[Faction::British], "Recruit Training: Infantry", "Infantry Section Squads have 3% increased accuracy.", "Icons_intel_bulletins_infantry_british_tommy01", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/infantry_veteran_tommy.rgd", 450207, &[Faction::British], "Veteran Training: Infantry", "Infantry Section rifles cool down 2% faster between shots and reload 2% faster.", "Icons_intel_bulletins_infantry_british_tommy03", "infantry", "rare"),
    b("attrib/intel_bulletin/brits_units/infantry/medic/medic_speed.rgd", 450318, &[Faction::British], "Valor & Gallantry!", "Medics have 5% increased maximum movement speed.", "Icons_intel_bulletins_infantry_british_medic_speed", "infantry", "uncommon"),
    b("attrib/intel_bulletin/brits_units/infantry/officer/vet_increase_officer.rgd", 450255, &[Faction::British], "Two Cuts!!", "Officers will gain 5% more experience.", "Icons_intel_bulletins_infantry_british_officer_vet", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/sappers/construct_defense_sappers.rgd", 450290, &[Faction::British], "Bob's my Uncle!", "Royal Engineers can build mines, razor wire and the Forward Assembly 10% faster.", "Icons_intel_bulletins_infantry_british_sapper_build", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/sappers/upgrade_hazard_cost.rgd", 450266, &[Faction::British], "Duke of Hazard Removal", "The Royal Engineer's Hazard Removal Package upgrade costs 5% less.", "Icons_intel_bulletins_infantry_british_sapper_cost", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/sappers/vet_increase_sappers.rgd", 450292, &[Faction::British], "Royal Education", "Royal Engineers will gain 5% more experience.", "Icons_intel_bulletins_infantry_british_sapper_vet", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/sniper/ability_recharge_sniper.rgd", 450261, &[Faction::British], "Boys will be Boys", "Sniper's Critical Shot ability recharges 25% faster.", "Icons_intel_bulletins_infantry_british_sniper_charge", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/infantry/tommy/throw_distance_tommy.rgd", 450260, &[Faction::British], "Scary kind of spice", "Infantry Sections can throw 'Mills Bomb' grenades 7% farther.", "Icons_intel_bulletins_infantry_british_mills_range", "infantry", "common"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/aec/aec_speed.rgd", 450265, &[Faction::British], "Rolling Squire", "AEC Mk. III Armored Cars have 5% increased maximum movement speed.", "Icons_intel_bulletins_lightvehicle_british_aec_speed", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/aec/smoke_cost_reduce.rgd", 450267, &[Faction::British], "London Fog", "The AEC Mk. III Armored Car's Smoke Screen ability costs 6% less.", "Icons_intel_bulletins_lightvehicle_british_aec_cost", "light_vehicles", "common"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/comet/comet_vet.rgd", 450247, &[Faction::British], "Haley, Is that you?", "Comets gain veterancy 5% faster.", "Icons_intel_bulletins_mediumtank_british_comet_vet", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/m3/m3_halftrack_pro.rgd", 450319, &[Faction::British], "Armored Convoy", "M3 Half-tracks have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_british_m3_protect", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/universal/armor_pro_universal.rgd", 450249, &[Faction::British], "Take it to the Car Wash!", "Universal Carrier has 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_british_universal_armor", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/universal/upgrade_costs_universal.rgd", 450250, &[Faction::British], "A Universal Savings!", "The Universal Carrier's weapon upgrades cost 5% less.", "Icons_intel_bulletins_lightvehicle_british_universal_cost", "light_vehicles", "common"),
    b("attrib/intel_bulletin/brits_units/light_vehicles/valentine/valentine_speed.rgd", 450294, &[Faction::British], "Victory or Death!", "Valentines have 5% increased maximum movement speed.", "Icons_intel_bulletins_mediumtank_british_valentine_speed", "medium_tanks", "common"),
    b("attrib/intel_bulletin/brits_units/medium_tanks/centaur/centaur_reload_speed.rgd", 450238, &[Faction::British], "Iron Centurion", "Centaur AA Mk. II's have 5% faster weapon reload.", "Icons_intel_bulletins_mediumtank_british_centaur_reload", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/brits_units/medium_tanks/sherman_firefly/armor_pen_sherman_firefly.rgd", 450237, &[Faction::British], "Warpath", "Sherman Firefly gains 4% increased armor penetration.", "Icons_intel_bulletins_mediumtank_british_firefly_pen", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/brits_units/medium_tanks/tank_officer_crom.rgd", 450231, &[Faction::British], "Officer Training: Tank", "Cromwell Mk. IV's have 4% increased armor protection.", "Icons_intel_bulletins_mediumtank_british_cromwell02", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/brits_units/medium_tanks/tank_recruit_crom.rgd", 450232, &[Faction::British], "Recruit Training: Tank", "Cromwell Mk. IV's gain a 3% increased vehicle rotation.", "Icons_intel_bulletins_mediumtank_british_cromwell01", "medium_tanks", "common"),
    b("attrib/intel_bulletin/brits_units/medium_tanks/tank_veteran_crom.rgd", 450233, &[Faction::British], "Veteran Training: Tank", "The Cromwell Mk. IV's main weapon reloads 5% faster.", "Icons_intel_bulletins_mediumtank_british_cromwell03", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/content_update/aef/artillery/howizter_range.rgd", 388298, &[Faction::UsForces], "Star Pitcher", "M1 75mm Howitzers gain 5% increased range.", "Icons_intel_bulletins_artillery_aef_pack_range", "mortars", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/artillery/priest_range.rgd", 389802, &[Faction::UsForces], "Gift from Above", "M7B1 Priests gain 6% increased range.", "Icons_intel_bulletins_artillery_aef_priest_range", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/content_update/aef/at-guns/57mm_ap.rgd", 387933, &[Faction::UsForces], "Shooting Tin Cans", "M1 57mm Anti-Tank Guns have 2% increased armor penetration and reload 2% faster.", "Icons_intel_bulletins_at_gun_aef_m157mm_ap", "at_guns", "rare"),
    b("attrib/intel_bulletin/content_update/aef/hmgs/m2hb_supp.rgd", 394328, &[Faction::UsForces], "Hailstorm", "The M2HB .50Cal heavy machine gun deals 5% more suppression.", "Icons_intel_bulletins_hmg_aef_m2hb_supp", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/infantry/echelon_acc_cooldown.rgd", 387931, &[Faction::UsForces], "See The World, They Said!", "Rear Echelon Troops fire 1% more accurately and their rifles cool down 2% faster between shots.", "Icons_intel_bulletins_infantry_aef_echelon_acc_cool", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/infantry/paratroopers_defense.rgd", 389804, &[Faction::UsForces], "Survival Instincts", "Paratroopers are 3% harder to hit.", "Icons_intel_bulletins_infantry_aef_paratroopers_defense", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/greyhound_canister_cost.rgd", 389803, &[Faction::UsForces], "Mass Production", "The M8 Greyhound's Canister Shot costs 6% less.", "Icons_intel_bulletins_lightvehicle_aef_greyhound_ability_cost", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/m15a1_ap.rgd", 387932, &[Faction::UsForces], "It's All Just Metal", "M15A1 AA Half-tracks have 3% increased armor penetration.", "Icons_intel_bulletins_lightvehicle_aef_m15aa_ap", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/m15a1_mobility.rgd", 388296, &[Faction::UsForces], "Watch Your Six!", "M15A1 AA Half-tracks gain 5% faster vehicle rotation and 3% faster acceleration.", "Icons_intel_bulletins_lightvehicle_aef_m15aa_mobility", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/m20_sight_range.rgd", 388783, &[Faction::UsForces], "Put Those Eyes To Good Use", "M20 Utility Cars gain 3% increased range and 5% increased sight.", "Icons_intel_bulletins_lightvehicle_aef_m20_sight_range", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/m21_mortar_scatter.rgd", 394319, &[Faction::UsForces], "Learn To Throw!", "The M21 Mortar Halftrack fires 5% more accurately.", "Icons_intel_bulletins_lightvehicle_aef_mortar_halftrack_scatter", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/stuart_mobility.rgd", 388297, &[Faction::UsForces], "Keep On Rolling", "M5A1 Stuarts have 3% increased movement speed and 4% increased vehicle rotation.", "Icons_intel_bulletins_lightvehicle_aef_stuart_mobility", "light_tanks", "common"),
    b("attrib/intel_bulletin/content_update/aef/light-vehicles/wc51_acc.rgd", 394318, &[Faction::UsForces], "Smooth Ride", "The WC51 Military Truck fires 2% more accurately.", "Icons_intel_bulletins_lightvehicle_aef_wc51_acc", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/aef/medium-tanks/m36_ap.rgd", 393781, &[Faction::UsForces], "General Jackson", "M36 Jacksons have 4% increased armor penetration.", "Icons_intel_bulletins_mediumtank_aef_m36_ap", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/content_update/german/artillery/panzerfwerfer_ability_range.rgd", 388301, &[Faction::Wehrmacht], "Shooting The Breeze", "The Panzerwerfer's Barrage ability has 5% increased range.", "Icons_intel_bulletins_artillery_ger_panzerwerfer_range", "light_vehicles", "rare"),
    b("attrib/intel_bulletin/content_update/german/assault-gun/stug_mobility.rgd", 388299, &[Faction::Wehrmacht], "Hit 'Em Where It Hurts", "StuG IIIs have 4% increased movement speed and 3% increased vehicle rotation.", "Icons_intel_bulletins_assault_gun_ger_stug_mobility", "medium_tanks", "common"),
    b("attrib/intel_bulletin/content_update/german/heavy-tanks/tiger_turret_sight.rgd", 389793, &[Faction::Wehrmacht], "Cunning Tiger", "Tigers have 5% faster turret rotation and 5% increased sight.", "Icons_intel_bulletins_heavytank_ger_tiger_turret_sight", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update/german/infantry/osttruppen_defense.rgd", 389741, &[Faction::Wehrmacht], "Fight Another Day", "Osttruppen squads are 3% harder to hit.", "Icons_intel_bulletins_infantry_ger_osttruppen_defense", "infantry", "rare"),
    b("attrib/intel_bulletin/content_update/german/infantry/panzergrenadier_evade.rgd", 387938, &[Faction::Wehrmacht], "Duck And Cover!", "Panzergrenadiers are 2% harder to hit.", "Icons_intel_bulletins_infantry_ger_panzergrenadiers_evade", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/german/infantry/stormtroopers_acc_speed.rgd", 389740, &[Faction::Wehrmacht], "Storm Their Lines!", "Stormtroopers have 2% increased accuracy and move 3% faster.", "Icons_intel_bulletins_infantry_ger_stormtroopers_acc_speed", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/german/light-vehicles/221_upgrade_cost.rgd", 388827, &[Faction::Wehrmacht], "Get to the Guns!", "The 222 Scout Car's now costs 3% less.", "Icons_intel_bulletins_lightvehicle_ger_221_scout_autocannon_cost", "light_vehicles", "rare"),
    b("attrib/intel_bulletin/content_update/german/light-vehicles/sdkfz251_mobility.rgd", 387939, &[Faction::Wehrmacht], "Drag Racing", "The 251 Halftrack has 4% increased movement speed and 2% faster vehicle rotation.", "Icons_intel_bulletins_lightvehicle_ger_sdkfz251_speed_rotation", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/german/mortar/grw_34_reload.rgd", 388300, &[Faction::Wehrmacht], "Follow It Up", "GrW 34 Mortar teams reload their weapons 4% faster.", "Icons_intel_bulletins_mortar_ger_grw34_reload", "mortars", "uncommon"),
    b("attrib/intel_bulletin/content_update/german/mortar/grw_34_scatter.rgd", 387937, &[Faction::Wehrmacht], "Hole In One", "GrW 34 8cm Mortars are 5% more accurate.", "Icons_intel_bulletins_mortar_ger_grw34_acc", "mortars", "uncommon"),
    b("attrib/intel_bulletin/content_update/soviet/artillery/katyusha_ability_range.rgd", 388304, &[Faction::Soviet], "Face the Music", "The Katyusha's barrage abilities have 4% increased range.", "Icons_intel_bulletins_artillery_sov_katyusha_range", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/soviet/at-guns/zis3_rotation.rgd", 387936, &[Faction::Soviet], "Turn It Around!", "ZiS-3 Field Guns gain 5% increased rotation.", "Icons_intel_bulletins_at_gun_sov_zis3_rotation", "at_guns", "common"),
    b("attrib/intel_bulletin/content_update/soviet/heavy-tank/is2_turn_accel.rgd", 389796, &[Faction::Soviet], "A Dance with Tanks", "IS-2s have 4% increased turn speed and accelerate 4% faster.", "Icons_intel_bulletins_heavytank_sov_is2_mobility", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/content_update/soviet/infantry/guards_defense_sight.rgd", 389794, &[Faction::Soviet], "Guardians of the Nation", "Guard Troops are 2% harder to hit and have 3% increased sight.", "Icons_intel_bulletins_infantry_sov_guards_defense_sight", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/soviet/infantry/penal_ability_range.rgd", 387935, &[Faction::Soviet], "Hot Potato", "Penal Battalion's Satchel Charge can be thrown 6% further.", "Icons_intel_bulletins_infantry_sov_satchel_range", "infantry", "common"),
    b("attrib/intel_bulletin/content_update/soviet/infantry/scout_sniper_sight_cooldown.rgd", 387934, &[Faction::Soviet], "Point And Click", "Scout Snipers gain 5% increased sight and their rifles cool down 2% faster between shots.", "Icons_intel_bulletins_infantry_sov_sniper_sight_cool", "infantry", "common"),
    b("attrib/intel_bulletin/content_update/soviet/infantry/t35_mine_price.rgd", 388789, &[Faction::Soviet], "Expert Mine Crafting", "TM-35 mines cost 6% less.", "Icons_intel_bulletins_infantry_sov_t35_cost", "infantry", "common"),
    b("attrib/intel_bulletin/content_update/soviet/light-vehicles/scout_car_mobility.rgd", 388302, &[Faction::Soviet], "Get In, Get Out", "M3A1 Scout Cars gain 4% increased acceleration and 5% increased speed.", "Icons_intel_bulletins_lightvehicle_sov_scoutcar_mobility", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/soviet/medium-tank/t34_85_armor.rgd", 389795, &[Faction::Soviet], "Good Enough for Army Work", "T-34/85s have 3% increased armor.", "Icons_intel_bulletins_mediumtank_sov_t34_85_armor", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/content_update/soviet/mortar/pm_41_scatter.rgd", 388303, &[Faction::Soviet], "Let the Motherland Guide You", "PM-41 Mortar Teams fire 5% more accurately.", "Icons_intel_bulletins_mortar_sov_pm41_scatter", "mortars", "uncommon"),
    b("attrib/intel_bulletin/content_update/west_german/artillery/ig18_ability_recharge.rgd", 388307, &[Faction::Okw], "Ready For Another Round", "The le.IG 18 Support Gun's Barrage ability recharges 25% faster.", "Icons_intel_bulletins_artillery_wgr_leig18_recharge", "mortars", "common"),
    b("attrib/intel_bulletin/content_update/west_german/artillery/ig18_reload.rgd", 387941, &[Faction::Okw], "Quick Support", "The le.IG 18 Support Gun reloads 4% faster.", "Icons_intel_bulletins_artillery_wgr_leig18_reload", "mortars", "common"),
    b("attrib/intel_bulletin/content_update/west_german/heavy_tank/jagdtiger_penetration.rgd", 389801, &[Faction::Okw], "Sharpen Those Claws", "Jagdtigers have 3% faster reload.", "Icons_intel_bulletins_heavytank_west_german_jagtiger_reload", "heavy_tanks", "rare"),
    b("attrib/intel_bulletin/content_update/west_german/infantry/jaeger_acc_sight.rgd", 389797, &[Faction::Okw], "Seasoned Hunters", "Jaeger Light Infantry squads have 2% more accuracy and 3% increased sight.", "Icons_intel_bulletins_infantry_wgr_jaeger_light_acc_sight", "infantry", "common"),
    b("attrib/intel_bulletin/content_update/west_german/infantry/obersoldaten_accuracy.rgd", 387940, &[Faction::Okw], "Über Accurate", "Obersoldaten have 3% increased accuracy.", "Icons_intel_bulletins_infantry_wgr_obersoldaten_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update/west_german/light-vehicles/flak_halftrack_turret.rgd", 394349, &[Faction::Okw], "Lead Your Target!", "The SdKfz 251 Flak Halftrack has 6% faster turret rotation.", "Icons_intel_bulletins_lightvehicle_wgr_flak_halftrack_turret", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/west_german/light-vehicles/infrared_search_speed.rgd", 388788, &[Faction::Okw], "The All-Seeing Eye", "SdKfz 251 w/ Infrared Searchlights have their searchlight rotation speed increased by 8%.", "Icons_intel_bulletins_lightvehicle_wgr_infrared_search_speed", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/west_german/light-vehicles/kuebelwagen_mobility.rgd", 388305, &[Faction::Okw], "Kicking the Bucket", "Kübelwagens gain 5% faster acceleration and 4% increased movement speed.", "Icons_intel_bulletins_lightvehicle_wgr_kuebelwagen_mobility", "light_vehicles", "common"),
    b("attrib/intel_bulletin/content_update/west_german/light-vehicles/panzerii_reload.rgd", 394344, &[Faction::Okw], "Wildcat", "The Panzer II 'Luchs' has 3% faster weapon reload.", "Icons_intel_bulletins_lightvehicle_wgr_panzerii_reload", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update/west_german/light-vehicles/puma_reload.rgd", 387942, &[Faction::Okw], "This Cat Has Claws", "The 234 'Puma' reloads 4% faster.", "Icons_intel_bulletins_lightvehicle_wgr_puma_reload", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update/west_german/medium-tanks/ostwind_armor.rgd", 389800, &[Faction::Okw], "Bulletproof", "Ostwind tanks have 3% increased armor.", "Icons_intel_bulletins_mediumtank_wgr_ostwind_armor", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update/west_german/tank-destroyers/jagdpanzer_mobility.rgd", 388306, &[Faction::Okw], "Swift Hunter", "Jagdpanzers receive 3% increased movement speed and 4% faster vehicle rotation.", "Icons_intel_bulletins_mediumtank_wgr_jagdpanzer_mobility", "medium_tanks", "common"),
    b("attrib/intel_bulletin/content_update_october/aef/artillery/hmc_barrage_recharge.rgd", 396513, &[Faction::UsForces], "Area Denial", "The M8A1 Howitzer Motor Carriage's barrage ability recharges 25% faster.", "Icons_intel_bulletins_artillery_aef_hmc_barrage_recharge", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/aef/infantry/riflemen_vet.rgd", 396514, &[Faction::UsForces], "Live and Learn", "Riflemen gain veterancy 10% faster.", "Icons_intel_bulletins_infantry_aef_riflemen_veterancy", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/aef/light_vehicle/ambulance_cost.rgd", 396515, &[Faction::UsForces], "Army Healthcare", "The WC54 Ambulance costs 5% less.", "Icons_intel_bulletins_lightvehicle_aef_ambulance_cost", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/aef/light_vehicle/greyhound_ap.rgd", 396516, &[Faction::UsForces], "Hunting Dogs", "The M8 Greyhound's main weapon has 3% increased armor penetration.", "Icons_intel_bulletins_lightvehicle_aef_greyhound_ap", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/aef/medium_tank/m10_reload.rgd", 396518, &[Faction::UsForces], "Repeat as Necessary", "The M10 'Wolverine' Tank Destroyer has 4% faster weapon reloading.", "Icons_intel_bulletins_mediumtank_aef_m10_reload", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/aef/medium_tank/sherman_e8_speed_accel.rgd", 396517, &[Faction::UsForces], "Easy Handling", "The M4A3E8 Sherman 'Easy Eight' moves 5% faster and accelerates 5% faster.", "Icons_intel_bulletins_mediumtank_aef_sherman_e8_speed_accel", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/german/assault_gun/brummbar_reload.rgd", 396533, &[Faction::Wehrmacht], "Angry Grouch", "The Sturmpanzer IV 'Brummbär' has 3% faster weapon reloading.", "Icons_intel_bulletins_assault_gun_ger_brummbar_reload", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/german/assault_gun/stug_e_armor.rgd", 396532, &[Faction::Wehrmacht], "Patch It Up", "The StuG III Ausf. E has 3% increased armor.", "Icons_intel_bulletins_assault_gun_ger_stug_e_armor", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/german/infantry/artillery_officer_aura.rgd", 396535, &[Faction::Wehrmacht], "Shoot for the Stars", "The Artillery Field Officer increases the range of his Coordinated Barrage ability by 8%.", "Icons_intel_bulletins_infantry_ger_artillery_field_officer_range_aura", "infantry", "rare"),
    b("attrib/intel_bulletin/content_update_october/german/infantry/pioneer_defense.rgd", 396536, &[Faction::Wehrmacht], "Keep Your Head Down", "Pioneers are 2% harder to hit.", "Icons_intel_bulletins_infantry_ger_pioneer_defense", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/german/light_vehicles/sdkfz_250_mortar_reload.rgd", 396534, &[Faction::Wehrmacht], "Keep Them Pinned", "The SdKfz 251/7 mortar half-track has 2% faster weapon reload.", "Icons_intel_bulletins_lightvehicle_ger_mortar_halftrack_reload", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/german/medium_tanks/ostwind_vet.rgd", 396531, &[Faction::Wehrmacht], "The Art of Flak", "The Flakpanzer IV Ostwind gains veterancy 10% faster.", "Icons_intel_bulletins_mediumtank_ger_ostwind_vet", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/assault_gun/su76_reload.rgd", 396519, &[Faction::Soviet], "Sustained Fire", "The SU-76 has 3% faster weapon reload.", "Icons_intel_bulletins_assault_gun_sov_su76_reload", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/assault_gun/su85_ap.rgd", 396520, &[Faction::Soviet], "Shieldbreaker", "The SU-85 has 3% increased armor penetration.", "Icons_intel_bulletins_assault_gun_sov_su85_ap", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/heavy_tank/kv1_armor.rgd", 396523, &[Faction::Soviet], "Thicker Skin", "The KV-1 heavy tank has 4% increased defense.", "Icons_intel_bulletins_heavytank_sov_kv1_defense", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/heavy_tank/kv8_speed_rotation.rgd", 396524, &[Faction::Soviet], "Blazing the Trail", "The KV-8 moves 5% faster and accelerates 5% faster.", "Icons_intel_bulletins_heavytank_sov_kv8_speed_rotate", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/hmg/maxim_suppression.rgd", 396521, &[Faction::Soviet], "Spray and Pray", "The M1910 Maxim Heavy Machine Gun deals 5% increased suppression.", "Icons_intel_bulletins_hmg_sov_maxim_suppression", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/soviet/mortar/hm38_scatter.rgd", 396522, &[Faction::Soviet], "Like a Surgeon", "The HM-38 120mm mortar squad fires 5% more accurately.", "Icons_intel_bulletins_mortar_sov_hm38_scatter", "mortars", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/at_guns/raketenwerfer_reload.rgd", 396530, &[Faction::Okw], "New Year's Rockets", "The Raketenwerfer has 3% increased weapon reload.", "Icons_intel_bulletins_at_gun_wgr_raketenwerfer_reload", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/hmg/mg34.rgd", 396525, &[Faction::Okw], "Hold Still!", "The MG34 Heavy Machine Gun fires 2% more accurately.", "Icons_intel_bulletins_infantry_wgr_mg34_acc", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/infantry/panzerfusilier_cooldown.rgd", 396527, &[Faction::Okw], "Learned It at Bootcamp", "Panzerfüsilier weapons cool down 2% faster.", "Icons_intel_bulletins_infantry_wgr_panzerfusiliers_cooldown", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/infantry/sturmoffizier_acc_aura.rgd", 396526, &[Faction::Okw], "Make Every Shot Count", "The Sturmoffizier increases the accuracy of nearby infantry by 2%.", "Icons_intel_bulletins_infantry_wgr_sturmofficier_acc_aura", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/infantry/sturmpioneer_medikit_cost.rgd", 396528, &[Faction::Okw], "Leave it to the Engineer", "The Sturmpioneer's Medical Supplies ability costs 7% less.", "Icons_intel_bulletins_infantry_wgr_sturmpioneer_medpack_cost", "infantry", "uncommon"),
    b("attrib/intel_bulletin/content_update_october/west_german/medium_tanks/panther_speed_acceleration.rgd", 396529, &[Faction::Okw], "Cruising the Autobahn", "The Panther PzKpfw V moves 5% faster and accelerates 5% faster.", "Icons_intel_bulletins_mediumtank_wgr_panther_speed_accel", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/build_tiger_is2_elefant.rgd", 5849, &[Faction::Soviet, Faction::Wehrmacht], "Heavy Tank Production I", "Tiger PzKpfw VI , IS-2, and Elefant dispatch abilities recharge 25% faster.", "Icons_intel_bulletins_heavytank_heavytank13", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/heavy_tanks/elefant/kill_heavytank_elefant.rgd", 5772, &[Faction::Wehrmacht], "Can't Repel Firepower of this Magnitude!", "Elefants reload 4% faster.", "Icons_intel_bulletins_heavytank_heavytank11", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/elefant/kill_t3476_elefant.rgd", 5773, &[Faction::Wehrmacht], "Death from Afar", "Elefants' rotation speed is increased by 11%.", "Icons_intel_bulletins_heavytank_heavytank11", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/elefant/squad_kills_elefant.rgd", 5774, &[Faction::Wehrmacht], "Elefant Frenzy", "Elefants gain veterancy 10% faster.", "Icons_intel_bulletins_heavytank_heavytank12", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/is-2/build_vet_is2.rgd", 5762, &[Faction::Soviet], "IS-2 Specialist", "The IS-2 gains veterancy 10% faster.", "Icons_intel_bulletins_heavytank_heavytank01", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/is-2/kill_infantry_vehicles_is2.rgd", 5763, &[Faction::Soviet], "One Tank Army", "The IS-2 reloads 4% faster.", "Icons_intel_bulletins_heavytank_heavytank14", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/is-2/kill_tiger_is2.rgd", 5764, &[Faction::Soviet], "Sibling Rivalry (Soviet)", "The IS-2 gains 4% increased armor penetration.", "Icons_intel_bulletins_heavytank_heavytank17", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/kv-1/vet_3_kv1.rgd", 18437, &[Faction::Soviet], "Just a Scratch!", "Armor on KV1 increased by 3%", "Icons_intel_bulletins_heavytank_kv1_intel_bulletin", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/kv-2/kill_100_kv2.rgd", 18441, &[Faction::Soviet], "We're Going to Need a Bigger Gun", "Reload Time reduced by 3% for KV2s", "Icons_intel_bulletins_heavytank_vehicle_soviet_kv2_heavy_tank_bulletin", "heavy_tanks", "rare"),
    b("attrib/intel_bulletin/heavy_tanks/kv-8/vet_kill_infantry_kv8.rgd", 5771, &[Faction::Soviet], "KV-8 Specialist", "The KV-8 gains veterancy 10% faster.", "Icons_intel_bulletins_heavytank_heavytank15", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/tiger/kill_200_tiger_ace.rgd", 18449, &[Faction::Wehrmacht], "He’s not Called Ace for Nothing!", "The Tiger Ace's sight range is increased by 10%", "Icons_intel_bulletins_heavytank_cmdr_german_tiger_ace_bulletin", "heavy_tanks", "rare"),
    b("attrib/intel_bulletin/heavy_tanks/tiger/kill_is2_tiger.rgd", 5765, &[Faction::Wehrmacht], "Sibling Rivalry (German)", "Tiger PzKpfw VIs gain veterancy 10% faster.", "Icons_intel_bulletins_heavytank_heavytank04", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/tiger/kill_t3476_kv1_tiger.rgd", 5766, &[Faction::Wehrmacht], "Top of the Food Chain", "Tiger PzKpfw VIs have 4% increased armor penetration.", "Icons_intel_bulletins_heavytank_heavytank05", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/heavy_tanks/tiger/squad_kills_tiger.rgd", 5767, &[Faction::Wehrmacht], "King Tiger", "Tiger PzKpfw VIs have 2% more armor.", "Icons_intel_bulletins_heavytank_heavytank16", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/hmgs/build_maxim_mg42.rgd", 5861, &[Faction::Soviet, Faction::Wehrmacht], "Heavy Machine Gun Production I", "M1910 Maxim Heavy Machine Gun teams and MG42 Heavy Machine Gun teams build 10% faster.", "Icons_intel_bulletins_hmg_hmg09", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/dshk/kill_vehicles_dshk.rgd", 18458, &[Faction::Soviet], "Rapid Fire Anti-Tank", "DShK armor penetration increased by 3%.", "Icons_intel_bulletins_hmg_vehicle_soviet_dshk_38_50_cal_hmg_bulletin", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/hmgs/kill_infantry_hmg.rgd", 5843, &[Faction::Soviet, Faction::Wehrmacht], "Hit the Deck!", "Heavy Machine Guns gain 10% more experience.", "Icons_intel_bulletins_hmg_hmg15", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/kill_lightvehicle_hmg.rgd", 5844, &[Faction::Soviet, Faction::Wehrmacht], "Tougher Meat", "Heavy Machine Guns have 3% increased armor penetration.", "Icons_intel_bulletins_hmg_hmg08", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/maxim/kill_hmg_grenadier_maxim.rgd", 5834, &[Faction::Soviet], "Brotherly Love", "M1910 Maxim Heavy Machine Guns have a 4% increased rate of fire.", "Icons_intel_bulletins_hmg_sov_maxim_rof", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/maxim/kill_infantry_maxim.rgd", 5833, &[Faction::Soviet], "Shooting Gallery", "M1910 Maxim Heavy Machine Guns gain 10% more experience.", "Icons_intel_bulletins_hmg_sov_maxim_vet", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/maxim/squad_kills_maxim.rgd", 5842, &[Faction::Soviet], "Heavy Machine Gun Hero", "M1910 Maxim Heavy Machine Guns cooldown 2% faster between shots.", "Icons_intel_bulletins_hmg_sov_maxim_rof", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/mg42/ability_kill_lightvehicles_mg42.rgd", 5831, &[Faction::Wehrmacht], "Special Ingredients", "MG42 Incendiary Armor Piercing rounds cost 2% less to use.", "Icons_intel_bulletins_hmg_ger_mg42_ability_cost", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/mg42/kill_maxim_conscripts_mg42.rgd", 5832, &[Faction::Wehrmacht], "Brotherly Love", "MG42 Heavy Machine Guns have a 4% increased rate of fire.", "Icons_intel_bulletins_hmg_ger_mg42_rof", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/mg42/vet_mg42.rgd", 5841, &[Faction::Wehrmacht], "MG42 Specialist", "MG42 Heavy Machine Guns cooldown 2% faster between shots.", "Icons_intel_bulletins_hmg_ger_mg42_rof", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/officer_hmg.rgd", 6102, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Heavy Machine Gun", "MG42 Heavy Machine Guns and M1910 Maxim Heavy Machine Guns have 3% increased accuracy.", "Icons_intel_bulletins_hmg_hmg17", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/hmgs/recruit_hmg.rgd", 5916, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Heavy Machine Gun", "MG42 Heavy Machine Guns and M1910 Maxim Heavy Machine Guns have 2% increased accuracy", "Icons_intel_bulletins_hmg_hmg10", "hmgs", "common"),
    b("attrib/intel_bulletin/hmgs/veteran_hmg.rgd", 6103, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Heavy Machine Gun", "MG42 Heavy Machine Guns and M1910 Maxim Heavy Machine Guns reload 10% faster.", "Icons_intel_bulletins_hmg_hmg19", "hmgs", "rare"),
    b("attrib/intel_bulletin/infantry/assault_grenadiers/kill_50_enemy_one_squad.rgd", 18371, &[Faction::Wehrmacht], "Offense is the Best Defense", "Assault Grenadier accuracy is increased by 3%", "Icons_intel_bulletins_infantry_ger_assault_grenadier_acc", "infantry", "rare"),
    b("attrib/intel_bulletin/infantry/build_conscripts_grenadiers_pzgrenadiers.rgd", 5863, &[Faction::Soviet, Faction::Wehrmacht], "Infantry Production I", "Conscripts, Grenadiers, and Panzer Grenadiers build 10% faster.", "Icons_intel_bulletins_infantry_infantry17", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/build_shock_guard_penal.rgd", 5864, &[Faction::Soviet], "Infantry Production II", "Penal Battalions build 10% faster, Shock Troop and Guard dispatch abilities recharge 10% faster.", "Icons_intel_bulletins_infantry_infantry18", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/conscripts/ability_molotov_kill_infantry_conscripts.rgd", 5813, &[Faction::Soviet], "Burn Baby Burn", "Conscripts' Molotov Cocktails can be thrown 7% farther.", "Icons_intel_bulletins_infantry_sov_conscript_ability_range", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/conscripts/ability_oorah_conscripts.rgd", 5812, &[Faction::Soviet], "Oorah!", "Conscript rifles cooldown 5% faster between shots.", "Icons_intel_bulletins_infantry_sov_conscript_cooldown", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/engineer/construct_barbedfield_mine_engineer.rgd", 5909, &[Faction::Soviet], "Battlefield Menace", "Barbed Wire and TM-35 mines build 10% faster.", "Icons_intel_bulletins_infantry_infantry14", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/engineer/upgrade_kill_infantry_engineer.rgd", 5908, &[Faction::Soviet], "Never Make an Engineer Mad", "Combat Engineer rifles cooldown 5% faster between shots.", "Icons_intel_bulletins_infantry_infantry13", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/gersniper/squad_kills_gersniper.rgd", 5907, &[Faction::Wehrmacht], "Sniper Hero", "German Snipers have 4% increased armor.", "Icons_intel_bulletins_infantry_infantry12", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/grenadiers/ability_kill_lightvehicles_grenadiers.rgd", 5810, &[Faction::Wehrmacht], "A Tool for Every Occasion", "Grenadiers' Panzerfaust ability costs 4% less.", "Icons_intel_bulletins_infantry_infantry01", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/grenadiers/kill_heavytank_grenadiers.rgd", 5811, &[Faction::Wehrmacht], "With Extreme Difficulty", "Grenadier rifles cooldown 5% faster between shots.", "Icons_intel_bulletins_infantry_infantry02", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/guards/kill_ostwind_222_vehicles_guards.rgd", 5816, &[Faction::Soviet], "Heavy Weapons", "Guards have 2% increased armor penetration.", "Icons_intel_bulletins_infantry_sov_guards_ap", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/guards/kill_pzgrenadiers_guards.rgd", 5817, &[Faction::Soviet], "Stealing the Spotlight", "Guard rifles are 3% more accurate.", "Icons_intel_bulletins_infantry_sov_guards_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/irregulars/kill_100_enemy.rgd", 18442, &[Faction::Soviet], "Defend the Motherland", "Partisans are 3% harder to hit.", "Icons_intel_bulletins_infantry_sov_partisan_rec_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/officer_infantry.rgd", 6100, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Infantry", "Conscripts and Grenadiers reload 3% faster.", "Icons_intel_bulletins_infantry_infantry28", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/ostruppen/deploy_200.rgd", 18436, &[Faction::Wehrmacht], "Someone Needs to Man those Guns!", "Osttruppen squads now build 10% faster.", "Icons_intel_bulletins_infantry_ger_osttruppen_build", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/partisan/deploy_200_partisans.rgd", 18443, &[Faction::Soviet], "They're Coming Out of the Woodwork!", "The Partisan dispatch ability recharges 10% faster.", "Icons_intel_bulletins_infantry_sov_partisan_build", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/partisan/kill_20_tanks.rgd", 18444, &[Faction::Soviet], "SURPRISE!", "Partisans have 3% increased accuracy.", "Icons_intel_bulletins_infantry_sov_partisan_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/penal/ability_kill_mortar_penal.rgd", 5820, &[Faction::Soviet], "Satchel of Trouble", "Penal Battalions' Satchel Charge ability costs 3% less.", "Icons_intel_bulletins_infantry_sov_penal_ability_cost", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/penal/upgrade_kill_infantry_penal.rgd", 5821, &[Faction::Soviet], "Torched", "Penal Battalion rifles are 3% more accurate.", "Icons_intel_bulletins_infantry_sov_penal_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/pioneer/construct_bunker_pioneer.rgd", 5910, &[Faction::Wehrmacht], "Hold the Line", "Bunkers build 10% faster.", "Icons_intel_bulletins_infantry_ger_pioneer_bunker_build", "artillery", "common"),
    b("attrib/intel_bulletin/infantry/pioneer/construct_minefield_tellermine_pioneer.rgd", 5911, &[Faction::Wehrmacht], "Don't Step on the Grass", "Teller Mines and Mine Fields cost 6% less munitions.", "Icons_intel_bulletins_infantry_ger_pioneer_mine_cost", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/pzgrenadiers/squad_kills_pzgrenadiers.rgd", 5815, &[Faction::Wehrmacht], "Commando Style", "Panzergrenadiers have 3% increased accuracy.", "Icons_intel_bulletins_infantry_infantry06", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/pzgrenadiers/vet_kill_conscripts_pzgrenadiers.rgd", 5814, &[Faction::Wehrmacht], "Panzergrenadier Specialist", "Panzergrenadiers gain veterancy 10% faster.", "Icons_intel_bulletins_infantry_infantry05", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/recruit_infantry.rgd", 5913, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Infantry", "Conscripts and Grenadiers have 3% increased accuracy", "Icons_intel_bulletins_infantry_infantry19", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/shock/build_kill_shock.rgd", 5818, &[Faction::Soviet], "To the Frontlines!", "Shock Troop SMG's are 3% more accurate.", "Icons_intel_bulletins_infantry_sov_shock_acc", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/shock/kill_hmg_mortar_shock.rgd", 5819, &[Faction::Soviet], "Flanking Maneuvers", "Shock Troops receive 10% less suppression.", "Icons_intel_bulletins_infantry_sov_shock_supp", "infantry", "uncommon"),
    b("attrib/intel_bulletin/infantry/sovsniper/kill_hmg_mortar_sovsniper.rgd", 5906, &[Faction::Soviet], "Master Flanker", "Soviet Sniper Teams reload 5% faster.", "Icons_intel_bulletins_infantry_infantry30", "infantry", "common"),
    b("attrib/intel_bulletin/infantry/veteran_infantry.rgd", 6101, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Infantry", "Conscript and Grenadier rifles cooldown 2% faster between shots and reload 2% faster.", "Icons_intel_bulletins_infantry_infantry29", "infantry", "rare"),
    b("attrib/intel_bulletin/light_vehicles/222/kill_hmg_mortar_222.rgd", 5786, &[Faction::Wehrmacht], "It's Super Effective!", "SdKfz 221/222 Scout Cars have 4% increased accuracy.", "Icons_intel_bulletins_lightvehicle_lightvehicle03", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/222/kill_sniper_222.rgd", 5787, &[Faction::Wehrmacht], "Sniper Hunter", "SdKfz 221/222 Scout Cars have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_lightvehicle16", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/light_vehicles/250_halftrack/deploy_5_250_halftrack.rgd", 18423, &[Faction::Wehrmacht], "BLITZKRIEG", "Armor on 250 Halftrack increased by 3%", "Icons_intel_bulletins_lightvehicle_cmdr_german_mechanized_assault_group_bulletin", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/light_vehicles/250mortarht/ability_x3_mortarht.rgd", 5905, &[Faction::Wehrmacht], "Mobile Bombardment", "The SdKfz 250/7 Mortar Half-track's abilities recharge 25% faster.", "Icons_intel_bulletins_lightvehicle_lightvehicle05", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/light_vehicles/251_halftrack/upgrade_flammenwerfer_251halftrack.rgd", 5788, &[Faction::Wehrmacht], "Flame On!", "SdKfz 251 Half-track's Flame Projector upgrade costs 5% less.", "Icons_intel_bulletins_lightvehicle_lightvehicle06", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/build_m5_251.rgd", 5854, &[Faction::Soviet, Faction::Wehrmacht], "Light Vehicle Production II", "M5 Half-tracks and SdKfz 251 Half-tracks build 25% faster.", "Icons_intel_bulletins_lightvehicle_lightvehicle12", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/build_t70_222_m3a1.rgd", 5853, &[Faction::Soviet, Faction::Wehrmacht], "Light Vehicle Production I", "T-70s, SdKfz 221/222 Scout Cars, and M3A1 Scout Cars build 10% faster.", "Icons_intel_bulletins_lightvehicle_lightvehicle11", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/m3a1/squad_kills_m3a1.rgd", 5791, &[Faction::Soviet], "Now That's What I Call Recon", "M3A1 Scout Cars have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_lightvehicle09", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/m3a1/vet_m3a1.rgd", 5792, &[Faction::Soviet], "M3A1 Specialist", "M3A1 Scout Cars gain veterancy 10% faster.", "Icons_intel_bulletins_lightvehicle_lightvehicle10", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/m5_halftrack/kill_infantry_m5.rgd", 5789, &[Faction::Soviet], "More Than Just a Personnel Carrier", "M5 Half-tracks have 4% increased accuracy.", "Icons_intel_bulletins_lightvehicle_lightvehicle07", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/m5_halftrack/upgrade_m17quad_m5.rgd", 5790, &[Faction::Soviet], "No-Fly Zone", "M5 Half-track's M17 Quad AA package builds 5% faster and costs 3% less.", "Icons_intel_bulletins_lightvehicle_lightvehicle08", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/officer_halftrack.rgd", 6107, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Half-track", "SdKfz 251 Half-tracks and M5 Half-tracks have 6% increased movement speed", "Icons_intel_bulletins_lightvehicle_lightvehicle14", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/light_vehicles/recruit_halftrack.rgd", 5914, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Half-track", "Sdkfz 251 Half-tracks and M5 Half-tracks have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_lightvehicle18", "light_vehicles", "common"),
    b("attrib/intel_bulletin/light_vehicles/t70/kill_atguns_t70.rgd", 5785, &[Faction::Soviet], "Up Close and Personal", "T-70s have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_sov_t70_armor", "light_tanks", "common"),
    b("attrib/intel_bulletin/light_vehicles/t70/kill_lightvehicle_t70.rgd", 5784, &[Faction::Soviet], "Outrun and Outgun", "T-70s have 4% increased weapon penetration.", "Icons_intel_bulletins_lightvehicle_sov_t70_ap", "light_tanks", "common"),
    b("attrib/intel_bulletin/light_vehicles/veteran_halftrack.rgd", 6108, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Half-track", "Sdkfz 251 Half-tracks and M5 Half-tracks gain 5% increased vehicle rotation.", "Icons_intel_bulletins_lightvehicle_lightvehicle19", "light_vehicles", "rare"),
    b("attrib/intel_bulletin/medium_tanks/build_panther_t3485.rgd", 5851, &[Faction::Soviet, Faction::Wehrmacht], "Medium Tank Production I", "Panther PzKpfw Vs and the T-34/85 build 10% faster.", "Icons_intel_bulletins_mediumtank_mediumtank12", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/build_t3476_panzeriv_ostwind.rgd", 5852, &[Faction::Soviet, Faction::Wehrmacht], "Medium Tank Production II", "T-34/76s, Panzer IVs, and Flakpanzer IV Ostwinds build 10% faster.", "Icons_intel_bulletins_mediumtank_mediumtank13", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/officer_tank.rgd", 6111, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Tank", "T-34/76s and Panzer IVs have 4% increased armor protection.", "Icons_intel_bulletins_mediumtank_mediumtank23", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/medium_tanks/ostwind/kill_hmg_mortar_ostwind.rgd", 5782, &[Faction::Wehrmacht], "Massacre", "The Flakpanzer IV Ostwind forward facing machine guns now inflict a small amount of suppression.", "Icons_intel_bulletins_mediumtank_ger_ostwind_supp", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/ostwind/kill_lightvehicles_ostwind.rgd", 5783, &[Faction::Wehrmacht], "Not Simply Anti-Air", "Flakpanzer IV Ostwinds have 5% faster weapon reload.", "Icons_intel_bulletins_mediumtank_ger_ostwind_reload", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/panther/kill_katyusha_panther.rgd", 5903, &[Faction::Wehrmacht], "Armored Assassin", "Panther PzKpfw Vs have 5% increased maximum movement speed.", "Icons_intel_bulletins_mediumtank_ger_panther_speed", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/panther/kill_medtank_heavytank_panther.rgd", 5775, &[Faction::Wehrmacht], "Tank Hunter", "Panther PzKpfw Vs have 3% increased armor protection.", "Icons_intel_bulletins_mediumtank_ger_panther_armor", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/medium_tanks/panther/vet_kill_t70_panther.rgd", 5904, &[Faction::Wehrmacht], "Invulnerable", "Panther PzKpfw Vs gain veterancy 10% faster.", "Icons_intel_bulletins_mediumtank_ger_panther_vet", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/panzeriv/build_vet_panzeriv.rgd", 5781, &[Faction::Wehrmacht], "Panzer IV Specialist", "Panzer IVs build 10% faster.", "Icons_intel_bulletins_mediumtank_ger_panzeriv_build", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/panzeriv/kill_t34_panzeriv.rgd", 5780, &[Faction::Wehrmacht], "Evenly Matched", "Panzer IVs gain veterancy 10% faster.", "Icons_intel_bulletins_mediumtank_ger_panzeriv_vet", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/panzeriv/kill_t70_panzeriv.rgd", 5779, &[Faction::Wehrmacht], "Light Snack", "Panzer IVs have 4% increased weapon penetration.", "Icons_intel_bulletins_mediumtank_ger_panzeriv_ap", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/recruit_tank.rgd", 5915, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Tank", "T-34/76s and Panzer IVs gain 3% increased vehicle rotation.", "Icons_intel_bulletins_mediumtank_mediumtank22", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/t-34_76/ability_t3476.rgd", 5777, &[Faction::Soviet], "Ramming Speed!", "T-34/76's ramming ability has 10% increased range.", "Icons_intel_bulletins_mediumtank_sov_t34_76_ramming", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/t-34_76/kill_infantry_vehicles_t3476.rgd", 5778, &[Faction::Soviet], "Multi-talented", "T-34/76s gain 4% increased weapon penetration.", "Icons_intel_bulletins_mediumtank_sov_t34_76_ap", "medium_tanks", "common"),
    b("attrib/intel_bulletin/medium_tanks/t-34_85/build_kill_heavytank_t3485.rgd", 5776, &[Faction::Soviet], "Deadly Purpose", "T-34/85s gain veterancy 10% faster.", "Icons_intel_bulletins_mediumtank_sov_t34_85_vet", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/medium_tanks/veteran_tank.rgd", 6112, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Tank", "T-34/76s and Panzer IVs main weapon reloads 5% faster.", "Icons_intel_bulletins_mediumtank_mediumtank24", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/mortars/120mm/build_kill_infantry_120mm.rgd", 5839, &[Faction::Soviet], "Bigger is Better", "HM-38 120mm Mortar team dispatch recharges 50% faster.", "Icons_intel_bulletins_mortar_mortar15", "mortars", "uncommon"),
    b("attrib/intel_bulletin/mortars/120mm/vet_kill_buildings_120mm.rgd", 5847, &[Faction::Soviet], "HM-38 120mm Mortar Specialist", "HM-38 120mm Mortars gains veterancy 10% faster.", "Icons_intel_bulletins_mortar_mortar14", "mortars", "uncommon"),
    b("attrib/intel_bulletin/mortars/81mm/kill_infantry_81mm.rgd", 5838, &[Faction::Wehrmacht], "Target Practice", "GrW 34 8cm Mortars abilities recharge 10% faster.", "Icons_intel_bulletins_mortar_mortar01", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/81mm/kill_mortars_81mm.rgd", 5837, &[Faction::Wehrmacht], "Kinslayer", "GrW 34 8cm Mortars gain veterancy 10% faster.", "Icons_intel_bulletins_mortar_mortar03", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/81mm/squad_kills_81mm.rgd", 5846, &[Faction::Wehrmacht], "Mortar Hero", "GrW 34 8cm Mortars auto-fires 5% more accurately.", "Icons_intel_bulletins_mortar_mortar13", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/82mm/build_ability_barrage_82mm.rgd", 5835, &[Faction::Soviet], "Direct Indirect Fire", "The PM-41 82mm Mortar abilities recharge 10% faster.", "Icons_intel_bulletins_mortar_mortar01", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/82mm/kill_222_82mm.rgd", 5836, &[Faction::Soviet], "Lucky Shot", "PM-41 82mm Mortars have 4% increased armor penetration.", "Icons_intel_bulletins_mortar_mortar02", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/82mm/vet_82mm.rgd", 5845, &[Faction::Soviet], "PM-41 82mm Mortar Specialist", "PM-41 82mm Mortars gain veterancy 10% faster.", "Icons_intel_bulletins_mortar_mortar03", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/build_81mm_82mm_120mm.rgd", 5862, &[Faction::Soviet, Faction::Wehrmacht], "Mortar Production I", "GrW 34 8cm and PM-41 82mm mortars build 10% faster, and the HM-38 120mm mortar dispatch ability recharges 10% faster.", "Icons_intel_bulletins_mortar_mortar09", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/officer_mortar.rgd", 6113, &[Faction::Soviet, Faction::Wehrmacht], "Officer Training: Mortar", "PM-41 82mm and GrW 34 8cm Mortars have 4% increased armor penetration.", "Icons_intel_bulletins_mortar_mortar11", "mortars", "uncommon"),
    b("attrib/intel_bulletin/mortars/recruit_mortar.rgd", 5917, &[Faction::Soviet, Faction::Wehrmacht], "Recruit Training: Mortar", "PM-41 82mm and GrW 34 8cm Mortars auto-barrage fires 2% more accurately.", "Icons_intel_bulletins_mortar_mortar17", "mortars", "common"),
    b("attrib/intel_bulletin/mortars/veteran_mortar.rgd", 6114, &[Faction::Soviet, Faction::Wehrmacht], "Veteran Training: Mortar", "PM-41 82mm and GrW 34 8cm Mortars auto-fire 3% more accurately.", "Icons_intel_bulletins_mortar_mortar16", "mortars", "rare"),
    b("attrib/intel_bulletin/war_effort/aef/m1_57mm_pen_reload.rgd", 388389, &[Faction::UsForces], "Big Gun Salute", "M1 57mm Anti-Tank Guns have 3% faster reloading and 5% faster rotation.", "Icons_intel_bulletins_at_gun_aef_wareffort_m157mm_ap_reload", "at_guns", "event"),
    b("attrib/intel_bulletin/war_effort/aef/m36_sight_speed.rgd", 388393, &[Faction::UsForces], "Clear Skies", "M36 Tank Destroyers gain 5% increased sight range and 4% increased speed.", "Icons_intel_bulletins_mediumtank_aef_m36_sight_speed", "medium_tanks", "event"),
    b("attrib/intel_bulletin/war_effort/aef/riflemen_bazooka_ap.rgd", 388394, &[Faction::UsForces], "Punching Above Your Weight", "The M6 Bazooka have 2% increased armor penetration.", "Icons_intel_bulletins_infantry_aef_wareffort_riflemen_zook_ap", "infantry", "event"),
    b("attrib/intel_bulletin/war_effort/german/grenadier_panzerfaust_range.rgd", 388397, &[Faction::Wehrmacht], "Closed Fist", "The Grenadier's Panzerfaust ability has 7% increased range.", "Icons_intel_bulletins_infantry_ger_wareffort_grenadier_panzerfaust_range", "infantry", "event"),
    b("attrib/intel_bulletin/war_effort/german/pak40_ap_acc.rgd", 388396, &[Faction::Wehrmacht], "Stick to Your Guns", "Pak40 Anti-tank Guns have 2% increased armor penetration and are 2% harder to hit.", "Icons_intel_bulletins_at_gun_ger_wareffort_pak40_ap_received_acc", "at_guns", "event"),
    b("attrib/intel_bulletin/war_effort/german/stug_pen_armor.rgd", 388395, &[Faction::Wehrmacht], "Stay on Target", "StuG IIIs have 2% increased armor penetration and 2% increased armor.", "Icons_intel_bulletins_assault_gun_ger_wareffort_stug_ap_armor", "medium_tanks", "event"),
    b("attrib/intel_bulletin/war_effort/soviet/conscript_at_grenade_range.rgd", 388400, &[Faction::Soviet], "Catch This!", "The Conscript's RPG-43 Anti-tank Grenade ability has 7% increased range.", "Icons_intel_bulletins_infantry_sov_wareffort_conscripts_at_grenade_range", "infantry", "event"),
    b("attrib/intel_bulletin/war_effort/soviet/su85_armor_speed.rgd", 388399, &[Faction::Soviet], "A Job Well Done", "SU-85 tank destroyers gain 2% increased armor protection and 3% increased movement speed.", "Icons_intel_bulletins_assault_gun_sov_wareffort_su85_armor_speed", "medium_tanks", "event"),
    b("attrib/intel_bulletin/war_effort/soviet/zis3_ap_rotation.rgd", 388398, &[Faction::Soviet], "Expert Construction", "ZiS-3 Field Guns gain 2% armor penetration and 3% faster rotation.", "Icons_intel_bulletins_at_gun_sov_wareffort_zis3_ap_rotation", "at_guns", "event"),
    b("attrib/intel_bulletin/war_effort/west_german/jagdpanzer_reload_rotation.rgd", 388402, &[Faction::Okw], "Did Somebody Say Duck?", "Jagdpanzers gain 3% faster reloading and 3% faster rotation.", "Icons_intel_bulletins_mediumtank_wgr_wareffort_jagdpanzer_reload_rotation", "medium_tanks", "event"),
    b("attrib/intel_bulletin/war_effort/west_german/raketenwerfer_ap_rotation.rgd", 388401, &[Faction::Okw], "Steady Aim", "Raketenwerfers gain 2% increased armor penetration and 3% faster vehicle rotation.", "Icons_intel_bulletins_at_gun_wgr_wareffort_raketenwerfer_ap_rotation", "at_guns", "event"),
    b("attrib/intel_bulletin/war_effort/west_german/volksgrenadier_panzerschrek_ap.rgd", 388403, &[Faction::Okw], "Reverse Engineering", "The Volksgrenadier's Panzerschreck has 2% increased armor penetration.", "Icons_intel_bulletins_infantry_wgr_wareffort_volksgrenadiers_panzerschreck_ap", "infantry", "event"),
    b("attrib/intel_bulletin/xp1_units/artillery/hmc/scatter_hmc.rgd", 261306, &[Faction::UsForces], "Boom II", "The M8A1 Howitzer Motor Carriage barrage ability fires 3% more accurately.", "Icons_intel_bulletins_artillery_aef_hmc_scatter", "light_tanks", "common"),
    b("attrib/intel_bulletin/xp1_units/artillery/ig18_support_gun/scatter_ig18_support_gun.rgd", 274720, &[Faction::Okw], "Long Bombs", "The le.IG 18 Infantry Support Gun barrage ability fires 3% more accurately.", "Icons_intel_bulletins_mortar_ig18_scatter", "mortars", "common"),
    b("attrib/intel_bulletin/xp1_units/artillery/pack_howitzer/ability_recharge_pack.rgd", 259869, &[Faction::UsForces], "The 6 Pack", "The M1 75mm Pack Howitzer recharges 5% faster.", "Icons_intel_bulletins_artillery_aef_pack01", "mortars", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/artillery/walkingstuka/ability_recharge.rgd", 259861, &[Faction::Okw], "Previously on the Walking Stuka..", "Walking Stuka Barrages recharge 5% faster.", "Icons_intel_bulletins_artillery_wg_walkstuka01", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/assault_guns/priest/vet_priest.rgd", 259809, &[Faction::UsForces], "Gone to Heaven", "The 105mm Howitzer Motor Carriage M7 can gain veterancy 10% faster.", "Icons_intel_bulletins_artillery_aef_priest01", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/xp1_units/atguns/atgun_officer.rgd", 259228, &[Faction::UsForces, Faction::Okw], "Officer Training: Anti-tank Gun", "M1 57mm Anti-Tank Gun and the Raketenwerfer 43 Anti-Tank Rocket Launcher have 3% increased armor penetration.", "Icons_intel_bulletins_at_gun_aef_atgun02", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/atguns/atgun_recruit.rgd", 259229, &[Faction::UsForces, Faction::Okw], "Recruit Training: Anti-tank Gun", "M1 57mm Anti-Tank Gun and the Raketenwerfer 43 Anti-Tank Rocket Launcher have 2% increased armor penetration.", "Icons_intel_bulletins_at_gun_aef_atgun01", "at_guns", "common"),
    b("attrib/intel_bulletin/xp1_units/atguns/atgun_veteran.rgd", 259230, &[Faction::UsForces, Faction::Okw], "Veteran Training: Anti-tank Gun", "M1 57mm Anti-Tank Gun and the Raketenwerfer 43 Anti-Tank Rocket Launcher have 4% increased armor penetration.", "Icons_intel_bulletins_at_gun_aef_atgun03", "at_guns", "rare"),
    b("attrib/intel_bulletin/xp1_units/atguns/wg_pak43/wg_pak43_reload.rgd", 348146, &[Faction::Okw], "PaK it Up, PaK it In!", "Pak43 Anti-Tank Guns reload 5% faster.", "Icons_intel_bulletins_at_gun_wg_pak43_reload", "at_guns", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/heavy_tanks/command_panther/command_panther_speed.rgd", 260824, &[Faction::Okw], "Armor Overdrive", "Panther PzKpfw V Command Tanks have 5% increased maximum movement speed.", "Icons_intel_bulletins_heavytank_cmd_panther_speed", "medium_tanks", "common"),
    b("attrib/intel_bulletin/xp1_units/heavy_tanks/jagdtiger/build_jagdtiger.rgd", 260767, &[Faction::Okw], "The Harder You'll Fall!", "The \"Jagdtiger\" Panzerjager Tiger Ausf. B dispatch ability recharges 10% faster.", "Icons_intel_bulletins_heavytank_wgr_jagdtiger_build", "heavy_tanks", "common"),
    b("attrib/intel_bulletin/xp1_units/heavy_tanks/king_tiger/king_tiger_vet.rgd", 259746, &[Faction::Okw], "He's Great!", "King Tigers gain veterancy 10% faster.", "Icons_intel_bulletins_heavytank_wg_ktiger01", "heavy_tanks", "rare"),
    b("attrib/intel_bulletin/xp1_units/heavy_tanks/sturmtigerr/sturmtiger_reload_speed.rgd", 261278, &[Faction::Okw], "My Ears Are Still Ringing!", "Sturmtigers have 5% faster weapon reload.", "Icons_intel_bulletins_heavytank_sturmtiger_reload", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/hmgs/hmg_officer.rgd", 259251, &[Faction::UsForces, Faction::Okw], "Officer Training: Heavy Machine Gun", "MG34 Heavy Machine Guns and M2HB .50Cal Heavy Machine Guns have 3% increased accuracy.", "Icons_intel_bulletins_hmg_aef_hmg02", "hmgs", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/hmgs/hmg_recruit.rgd", 259252, &[Faction::UsForces, Faction::Okw], "Recruit Training: Heavy Machine Gun", "MG34 Heavy Machine Guns and M2HB .50Cal Heavy Machine Guns have 2% increased accuracy", "Icons_intel_bulletins_hmg_aef_hmg01", "hmgs", "common"),
    b("attrib/intel_bulletin/xp1_units/hmgs/hmg_veteran.rgd", 259253, &[Faction::UsForces, Faction::Okw], "Veteran Training: Heavy Machine Gun", "MG34 Heavy Machine Guns and M2HB .50Cal  Heavy Machine Guns reload 10% faster.", "Icons_intel_bulletins_hmg_aef_hmg03", "hmgs", "rare"),
    b("attrib/intel_bulletin/xp1_units/infantry/assault_engineers/upgrade_flame_cost.rgd", 274502, &[Faction::UsForces], "Fire it Up!", "The Assault Engineer's Flamethrower upgrade costs 5% less.", "Icons_intel_bulletins_infantry_aef_assault_eng_upgrade_cost", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/captain/vet_increase.rgd", 259628, &[Faction::UsForces], "General Some Day...", "Captain will gain 5% more experience.", "Icons_intel_bulletins_infantry_aef_capt01", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/fallschirmjaeger/ability_cost_fallschirmjaeger.rgd", 274590, &[Faction::Okw], "Blown Away", "Fallschirmjäger's Grenade and Panzerfaust costs are 5% less.", "Icons_intel_bulletins_infantry_wgr_fallschrim_ability_cost", "infantry", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/infantry/infantry_officer.rgd", 259098, &[Faction::UsForces, Faction::Okw], "Officer Training: Infantry", "Riflemen and Volksgrenadiers reload 3% faster.", "Icons_intel_bulletins_infantry_aef_infantry02", "infantry", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/infantry/infantry_recruit.rgd", 259078, &[Faction::UsForces, Faction::Okw], "Recruit Training: Infantry", "Riflemen and Volksgrenadiers have 3% increased accuracy", "Icons_intel_bulletins_infantry_aef_infantry01", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/infantry_veteran.rgd", 259099, &[Faction::UsForces, Faction::Okw], "Veteran Training: Infantry", "Riflemen and Volksgrenadiers rifles cooldown 2% faster between shots and reload 2% faster.", "Icons_intel_bulletins_infantry_aef_infantry03", "infantry", "rare"),
    b("attrib/intel_bulletin/xp1_units/infantry/lt/throw_distance.rgd", 259623, &[Faction::UsForces], "Frag Out!", "Lieutenants and Riflemen can throw grenades 7% farther.", "Icons_intel_bulletins_infantry_aef_mk2_01", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/major/ability_art_cost_major.rgd", 274587, &[Faction::UsForces], "Blow it up real Good!", "The Major's Artillery Strike ability costs 5% less.", "Icons_intel_bulletins_infantry_aef_major_cost", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/panzerfusiliers/build_panzerfusiliers.rgd", 260768, &[Faction::Okw], "Hurry Up and Move!", "Panzerfusiliers build 10% faster.", "Icons_intel_bulletins_infantry_wgr_panzerfusiliers_dispatch", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/paratroopers/upgrade_costs.rgd", 274563, &[Faction::UsForces], "Guns, Guns, Guns!", "The Paratrooper's Light Machine Gun & Sub Machine Gun upgrades costs 5% less.", "Icons_intel_bulletins_infantry_aef_paratrooper_cost", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/pathfinders/pathfinder_rifle_speed.rgd", 260215, &[Faction::UsForces], "Be Quick or Be Dead!", "Pathfinder rifles cooldown 5% faster between shots.", "Icons_intel_bulletins_infantry_aef_pathfinder_cooldown", "infantry", "rare"),
    b("attrib/intel_bulletin/xp1_units/infantry/rear_echelon/construct_barbedfield_mine_echelon.rgd", 260923, &[Faction::UsForces], "Hammers & Nails!", "Rear Echelon Squads build all Defensive Structures 10% faster.", "Icons_intel_bulletins_infantry_aef_echelon_build", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/sturmpioneer/construct_barbedfield_mine_sturmpioneer.rgd", 260918, &[Faction::Okw], "Defensive Rush!", "Sturmpioneers build all Defensive Structures 10% faster.", "Icons_intel_bulletins_infantry_wgr_sturmpioneer_build", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/terror_officer/vet_increase_up.rgd", 259631, &[Faction::Okw], "Knight’s Cross", "Sturm Offizier receive 10% less suppression.", "Icons_intel_bulletins_infantry_wgr_sturmoffizier_supp", "infantry", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/infantry/volks/ability_faust_volks.rgd", 274749, &[Faction::Okw], "Grim Reaper Tool", "The Sturmpioneer's Combat Package costs 5% less.", "Icons_intel_bulletins_infantry_wgr_volks_ability_cost", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/volks/volks_suppress.rgd", 274748, &[Faction::Okw], "Complete Disregard for Safety", "Volksgrenadiers receive 10% less suppression.", "Icons_intel_bulletins_infantry_wgr_volks_supp", "infantry", "common"),
    b("attrib/intel_bulletin/xp1_units/infantry/waffen_honor_guard/waffen_rifle_speed.rgd", 260218, &[Faction::Okw], "Hail of Gunfire!", "Obersoldaten rifles cooldown 5% faster between shots.", "Icons_intel_bulletins_infantry_wgr_obersoldaten_cooldown", "infantry", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/251_infrared_halftrack/build_251_infra_halftrack.rgd", 274726, &[Faction::Okw], "Search & No Rescue!", "251/20 Infrared Halftracks build 75% faster.", "Icons_intel_bulletins_lightvehicle_infrared_build", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/ambulance/ambulance_speed.rgd", 260224, &[Faction::UsForces], "Saint Else Where", "WC54 Ambulances have 5% increased maximum movement speed.", "Icons_intel_bulletins_lightvehicle_aef_ambulance_speed", "light_vehicles", "rare"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/flak_halftrack/armor_pro_flak_halftrack.rgd", 260244, &[Faction::Okw], "Flak Armor Support", "SdKfz 251/17 Flak Half-tracks have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_flak_armor", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/greyhound/ability_recharge_greyhound.rgd", 274584, &[Faction::UsForces], "Five in the Eye", "The M8 Greyhound's Canister Shot ability recharges 5% faster.", "Icons_intel_bulletins_lightvehicle_aef_greyhound_recharge", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/kubelwagen/kubelwagen_speed.rgd", 260227, &[Faction::Okw], "Love my Turbocharger", "Kübelwagens have 5% increased maximum movement speed.", "Icons_intel_bulletins_lightvehicle_kubel_speed", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/m15_aa_halftrack/build_m15_aa_halftrack.rgd", 261290, &[Faction::UsForces], "Unfriendly Skies", "M15A1 AA Half-tracks build 10% faster.", "Icons_intel_bulletins_lightvehicle_aef_m15aa_build", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/m20_car/mine_cost_reduce.rgd", 274560, &[Faction::UsForces], "Mine your own business", "The M20 Utility Car's M6 Anti-Tank Mine ability costs 6% less.", "Icons_intel_bulletins_lightvehicle_m20_cost", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/m21_mortar_halftrack/build_m21_mortar_halftrack.rgd", 260742, &[Faction::UsForces], "Double Time!", "The M21 Mortar Half-track dispatch ability recharges 10% faster.", "Icons_intel_bulletins_lightvehicle_aef_m21_dispatch", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/m3_halftrack/build_m3_halftrack.rgd", 348140, &[Faction::UsForces], "… & Roll Out!", "The M3 Half-tracks now build 50% faster.", "Icons_intel_bulletins_lightvehicle_m3_dispatch", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/panzer_ii/armor_pro_panzer_ii.rgd", 260789, &[Faction::Okw], "Armored Luchs Support", "Panzer II Ausf. L \"Luchs\" Light Tanks have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_panzer_ii_armor", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/puma/armor_pen_puma.rgd", 260911, &[Faction::Okw], "Extra Punch", "234 Puma's gains 4% increased armor penetration.", "Icons_intel_bulletins_lightvehicle_puma_armor_pen", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/stuart/armor_pro_stuart.rgd", 260238, &[Faction::UsForces], "Small, but Tough!", "M5A1 Stuarts have 5% increased armor protection.", "Icons_intel_bulletins_lightvehicle_aef_stuart_armor", "light_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/sws_halftrack/sws_halftrackspeed.rgd", 274744, &[Faction::Okw], "Swift Move", "sWS Supply Halftracks have 5% increased maximum movement speed.", "Icons_intel_bulletins_lightvehicle_sws_speed", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp1_units/light_vehicles/wc51/wc51_speed.rgd", 348137, &[Faction::UsForces], "Hound Dog", "WC51 Military Trucks have 5% increased maximum movement speed.", "Icons_intel_bulletins_lightvehicle_aef_wc51_speed", "light_vehicles", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/build_sheman_bull.rgd", 260730, &[Faction::UsForces], "Plow your way through!", "The 105mm Bulldozer Sherman dispatch ability recharges 50% faster.", "Icons_intel_bulletins_mediumtank_aef_sherman_bulldozer_build", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/jagdpanzer_iv/build_vet_jagdpanzer_iv.rgd", 261287, &[Faction::Okw], "Maximum Blitz", "Jagdpanzer IVs build 10% faster.", "Icons_intel_bulletins_mediumtank_wgr_jagdpanzer_build", "medium_tanks", "common"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/m10/armor_pen_m10.rgd", 260907, &[Faction::UsForces], "Thick Metal Skin?", "M10 Tank Destroyers gain 4% increased armor penetration.", "Icons_intel_bulletins_mediumtank_aef_m10_ap", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/m36_tank_destroyer/m36_reload_speed.rgd", 261275, &[Faction::UsForces], "Shell Rush", "M36 Tank Destroyers have 5% faster weapon reload.", "Icons_intel_bulletins_mediumtank_aef_m36_reload", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/sherman_easy8/armor_pen_sherman_easy8.rgd", 260910, &[Faction::UsForces], "Big Gun, I'm #1", "Sherman Easy Eights gains 4% increased armor penetration.", "Icons_intel_bulletins_mediumtank_aef_sherman_e8_ap", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/tank_officer.rgd", 259272, &[Faction::UsForces, Faction::Okw], "Officer Training: Tank", "M4A3 Shermans and Panthers have 4% increased armor protection.", "Icons_intel_bulletins_mediumtank_aef_tank02", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/tank_recruit.rgd", 259273, &[Faction::UsForces, Faction::Okw], "Recruit Training: Tank", "M4A3 Shermans and Panthers gain 3% increased vehicle rotation.", "Icons_intel_bulletins_mediumtank_aef_tank01", "medium_tanks", "common"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/tank_veteran.rgd", 259274, &[Faction::UsForces, Faction::Okw], "Veteran Training: Tank", "M4A3 Shermans and Panthers main weapon reloads 5% faster.", "Icons_intel_bulletins_mediumtank_aef_tank03", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/wg_ostwind/wg_ostwind_reload_speed.rgd", 348143, &[Faction::Okw], "Jazz Hans", "Flakpanzer IV Ostwinds have 5% faster weapon reload.", "Icons_intel_bulletins_mediumtank_wgr_ostwind_reload", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp1_units/medium_tanks/wg_panzeriv/armor_wg_panzeriv.rgd", 348149, &[Faction::Okw], "An Iron Hide", "Panzer IVs have 5% increased armor protection.", "Icons_intel_bulletins_mediumtank_wgr_panzeriv_armor", "medium_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp2dlc_units/assault_guns/land_matt/vet_land_matt.rgd", 450405, &[Faction::British], "I feel asleep...", "Land Mattress Multipe Rocket Launchers gain veterancy 10% faster.", "Icons_intel_bulletins_artillery_british_landmatt_vet", "mortars", "rare"),
    b("attrib/intel_bulletin/xp2dlc_units/heavy_tanks/pershing/armor_pen_pershing.rgd", 450409, &[Faction::UsForces], "Tiger Grass!", "M26 Pershing Tanks gain 4% increased armor penetration.", "Icons_intel_bulletins_heavytank_pershing_ap", "heavy_tanks", "uncommon"),
    b("attrib/intel_bulletin/xp2dlc_units/light_vehicles/goliath/goliath_speed.rgd", 450528, &[Faction::Okw], "Boom goes Me!", "Goliath's have a 5% increased maximum movement speed.", "Icons_intel_bulletins_artillery_goliath_speed", "light_vehicles", "common"),
    b("attrib/intel_bulletin/xp2dlc_units/medium_tanks/calliope/calliope_scat.rgd", 450529, &[Faction::UsForces], "Champagne or a Super Nova?", "Scatter is reduced by 3% on the Sherman Calliope.", "Icons_intel_bulletins_mediumtank_colliope_scatter", "medium_tanks", "rare"),
    b("attrib/intel_bulletin/xp2dlc_units/medium_tanks/hetzer/hetzer_reload_speed.rgd", 450408, &[Faction::Okw], "Hetzer 57", "The Flammpanzer 38 'Hetzer' has a 50% faster weapon reload.", "Icons_intel_bulletins_mediumtank_hetzer_flame_reload", "medium_tanks", "uncommon"),
];

// ─── Retail intel-bulletin effects ──────────────────────────────────────────────────────
//
// A retail bulletin's `intel_bag.reward_upgrade` names an `attrib/upgrade/intel_bulletins/**`
// upgrade, and that upgrade's `upgrade_bag.actions` are the whole effect: `filter_action`s
// (units picked by `deprecated_unit_class_type`, `deprecated_squad_class_type` or a
// `required_unit_type` target requirement) and `player_target_action`s (the owner's squad
// types, entity types, abilities and upgrades), each carrying `apply_modifiers_action`
// modifiers or a `change_move_data_action`. [`RETAIL_BULLETIN_EFFECTS`] holds those rows as
// the installed game states them (decoded 2026-11-30; `stats::decode_retail_bulletin_effects`
// reads them live and the stats tests compare). Two bulletins name no upgrade and a few name
// one with no actions: those do nothing in retail either.
//
// A sim squad knows its retail squad blueprint (`UnitBlueprintStats::retail_squad`), and
// [`RETAIL_UNIT_IDENTITIES`] carries that blueprint's `squad_type_list`, its first entity's
// `unit_type_list` and which hardpoint this build models as the squad's weapon. A modifier
// is applied only where it lands on something the sim models with the same meaning
// ([`ModifierReach::Applied`]); a bulletin is equippable only when every modifier aimed at
// the player's army is applied or aims at a unit, ability or structure this build does not
// field. A modifier that reaches a fielded unit through a mechanic the sim lacks (burst rate,
// turret traverse, auras, a second weapon) locks the bulletin instead of being approximated.

/// Which units a bulletin modifier reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulletinFilter {
    /// `player_target_action` on the owner: `target` names the squad type, entity type,
    /// ability, upgrade or weapon it changes.
    Player,
    /// Entities whose `type_ext.unit_type_list` holds this type
    /// (`deprecated_unit_class_type`, or a `required_unit_type` target requirement).
    UnitType(&'static str),
    /// Squads whose `squad_type_ext.squad_type_list` holds this type.
    SquadType(&'static str),
    /// A target requirement this build does not decode (`required_any_in_list`).
    Unsupported,
}

/// The stat a modifier changes, named after the retail modifier file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BulletinStat {
    /// `reload_weapon_modifier`.
    Reload,
    /// `cooldown_weapon_modifier`.
    Cooldown,
    /// `accuracy_weapon_modifier`.
    Accuracy,
    /// `weapon_penetration_modifier`.
    Penetration,
    /// `weapon_scatter`.
    Scatter,
    /// `range_weapon_modifier`.
    Range,
    /// `weapon_suppression_modifier`.
    Suppression,
    /// `weapon_burst_rate_of_fire_modifier`.
    BurstRateOfFire,
    /// `horizontal_speed_weapon_modifier` (turret traverse).
    TurretTraverse,
    /// `armor_modifier`.
    Armor,
    /// `speed_maximum_modifier`.
    MaxSpeed,
    /// `rotation_speed_modifier`.
    Rotation,
    /// `sight_radius_modifier`.
    Sight,
    /// `received_accuracy_modifier`.
    ReceivedAccuracy,
    /// `health_maximum_modifier`.
    MaxHealth,
    /// `received_suppression_squad_modifier`.
    ReceivedSuppression,
    /// `received_experience_squad_modifier`.
    Experience,
    /// `squad_build_time_modifier`.
    SquadBuildTime,
    /// `cost_ticks_modifier` (build time of an entity type).
    BuildTime,
    /// `cost_manpower_modifier`.
    CostManpower,
    /// `cost_fuel_modifier`.
    CostFuel,
    /// `cost_munition_modifier`.
    CostMunition,
    /// `ability_recharge_time_modifier`.
    AbilityRecharge,
    /// `ability_max_range_modifier`.
    AbilityRange,
    /// `ability_cost_munition_multiplier`.
    AbilityMunitionCost,
    /// `ability_duration_time_modifier`.
    AbilityDuration,
    /// `upgrade_cost_munition_modifier`.
    UpgradeMunitionCost,
    /// `upgrade_production_speed_modifier`.
    UpgradeTime,
    /// `change_move_data_action` acceleration and deceleration multiplier.
    Acceleration,
    /// `add_aura` action.
    Aura,
    /// `capture_rate_squad_modifier`.
    CaptureRate,
    /// `capture_revert_rate_squad_modifier`.
    DecaptureRate,
    /// `enable_capture_entity_modifier` (usage `enable`).
    EnableCapture,
    /// `upgrade_cost_manpower_modifier`.
    UpgradeManpowerCost,
    /// `upgrade_cost_fuel_modifier`.
    UpgradeFuelCost,
}

impl BulletinStat {
    /// Retail modifier file stem (`modifiers\<stem>.lua`), or the action stem for the two
    /// effects that are actions.
    pub fn retail_modifier(self) -> &'static str {
        match self {
            Self::Reload => "reload_weapon_modifier",
            Self::Cooldown => "cooldown_weapon_modifier",
            Self::Accuracy => "accuracy_weapon_modifier",
            Self::Penetration => "weapon_penetration_modifier",
            Self::Scatter => "weapon_scatter",
            Self::Range => "range_weapon_modifier",
            Self::Suppression => "weapon_suppression_modifier",
            Self::BurstRateOfFire => "weapon_burst_rate_of_fire_modifier",
            Self::TurretTraverse => "horizontal_speed_weapon_modifier",
            Self::Armor => "armor_modifier",
            Self::MaxSpeed => "speed_maximum_modifier",
            Self::Rotation => "rotation_speed_modifier",
            Self::Sight => "sight_radius_modifier",
            Self::ReceivedAccuracy => "received_accuracy_modifier",
            Self::MaxHealth => "health_maximum_modifier",
            Self::ReceivedSuppression => "received_suppression_squad_modifier",
            Self::Experience => "received_experience_squad_modifier",
            Self::SquadBuildTime => "squad_build_time_modifier",
            Self::BuildTime => "cost_ticks_modifier",
            Self::CostManpower => "cost_manpower_modifier",
            Self::CostFuel => "cost_fuel_modifier",
            Self::CostMunition => "cost_munition_modifier",
            Self::AbilityRecharge => "ability_recharge_time_modifier",
            Self::AbilityRange => "ability_max_range_modifier",
            Self::AbilityMunitionCost => "ability_cost_munition_multiplier",
            Self::AbilityDuration => "ability_duration_time_modifier",
            Self::UpgradeMunitionCost => "upgrade_cost_munition_modifier",
            Self::UpgradeTime => "upgrade_production_speed_modifier",
            Self::Acceleration => "change_move_data_action",
            Self::Aura => "add_aura",
            Self::CaptureRate => "capture_rate_squad_modifier",
            Self::DecaptureRate => "capture_revert_rate_squad_modifier",
            Self::EnableCapture => "enable_capture_entity_modifier",
            Self::UpgradeManpowerCost => "upgrade_cost_manpower_modifier",
            Self::UpgradeFuelCost => "upgrade_cost_fuel_modifier",
        }
    }

    /// Short label for lock reasons and reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reload => "reload",
            Self::Cooldown => "cooldown",
            Self::Accuracy => "accuracy",
            Self::Penetration => "penetration",
            Self::Scatter => "scatter",
            Self::Range => "weapon range",
            Self::Suppression => "suppression",
            Self::BurstRateOfFire => "burst rate of fire",
            Self::TurretTraverse => "turret traverse",
            Self::Armor => "armor",
            Self::MaxSpeed => "speed",
            Self::Rotation => "rotation",
            Self::Sight => "sight",
            Self::ReceivedAccuracy => "received accuracy",
            Self::MaxHealth => "health",
            Self::ReceivedSuppression => "received suppression",
            Self::Experience => "veterancy gain",
            Self::SquadBuildTime => "build time",
            Self::BuildTime => "construction time",
            Self::CostManpower => "manpower cost",
            Self::CostFuel => "fuel cost",
            Self::CostMunition => "munition cost",
            Self::AbilityRecharge => "ability recharge",
            Self::AbilityRange => "ability range",
            Self::AbilityMunitionCost => "ability cost",
            Self::AbilityDuration => "ability duration",
            Self::UpgradeMunitionCost => "upgrade cost",
            Self::UpgradeTime => "upgrade time",
            Self::Acceleration => "acceleration",
            Self::Aura => "aura",
            Self::CaptureRate => "capture rate",
            Self::DecaptureRate => "decapture rate",
            Self::EnableCapture => "capture",
            Self::UpgradeManpowerCost => "upgrade manpower cost",
            Self::UpgradeFuelCost => "upgrade fuel cost",
        }
    }
}

/// `application_type` of a modifier. `Weapon` carries the 1-based hardpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulletinApply {
    Weapon(u8),
    WeaponType,
    Entity,
    Squad,
    SquadType,
    EntityType,
    Ability,
    Upgrade,
}

/// `usage_type` of a modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierOp {
    Multiply,
    Add,
    /// `enable`: a switch the modifier turns on (`value` 1); it leaves numbers alone.
    Enable,
}

/// One retail bulletin modifier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BulletinModifier {
    pub filter: BulletinFilter,
    pub stat: BulletinStat,
    pub apply: BulletinApply,
    /// `target_type_name` of a type-wide modifier (squad or entity blueprint, ability,
    /// upgrade, weapon); empty for hardpoint and entity modifiers.
    pub target: &'static str,
    pub op: ModifierOp,
    pub value: f32,
    /// Armies whose units this modifier is for. Two-army bulletins carry one modifier per
    /// army (the Katyusha half of "Artillery Production I" is the Soviet one).
    pub armies: &'static [Faction],
}

/// The modifiers one retail bulletin's reward upgrade applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailBulletinEffects {
    /// `intel_bag.server_item.server_id`, the [`RetailBulletin::server_id`] it belongs to.
    pub server_id: u32,
    /// `intel_bag.reward_upgrade`; empty when the bulletin names none.
    pub reward_upgrade: &'static str,
    pub modifiers: &'static [BulletinModifier],
}

/// How a modifier lands for one army in this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModifierReach {
    /// The sim applies it with its retail meaning.
    Applied,
    /// It aims at a unit, structure, ability or upgrade this build does not field for the
    /// army, so retail would change nothing the sim has.
    Absent,
    /// It reaches something the sim fields through a mechanic the sim does not model.
    Unrepresented,
}

/// Whether a player of an army can equip a retail bulletin in this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulletinSupport {
    /// Every modifier for the army is applied, or aims at content this build does not field,
    /// and at least one is applied.
    Supported,
    /// The retail bulletin applies no modifiers at all; equipping it is faithful and inert.
    NoRetailEffect,
    /// The army cannot slot the bulletin.
    WrongArmy,
    /// Every modifier for the army aims at units, abilities or structures this build does
    /// not field. Equippable and inert, as in retail when the army never fields them.
    NotInThisBuild,
    /// A modifier reaches a fielded unit through this mechanic, which the sim lacks.
    MechanicMissing(BulletinStat),
}

impl BulletinSupport {
    /// Whether a player may equip it.
    pub fn is_equippable(self) -> bool {
        matches!(
            self,
            Self::Supported | Self::NoRetailEffect | Self::NotInThisBuild
        )
    }

    /// Whether equipping it changes something the sim fields.
    pub fn has_sim_effect(self) -> bool {
        self == Self::Supported
    }

    /// Why an equippable bulletin changes nothing in this build, for the picker.
    pub fn inert_reason(self) -> Option<&'static str> {
        match self {
            Self::NoRetailEffect => Some("no effect in retail either"),
            Self::NotInThisBuild => Some("its units or weapons are not in this build yet"),
            _ => None,
        }
    }

    /// Why it is locked, for the picker.
    pub fn lock_reason(self) -> Option<String> {
        match self {
            Self::Supported | Self::NoRetailEffect | Self::NotInThisBuild => None,
            Self::WrongArmy => Some("another army's bulletin".to_string()),
            Self::MechanicMissing(stat) => Some(format!("{} is not simulated", stat.label())),
        }
    }
}

/// What the sim models of a retail unit's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UnitBody {
    Infantry,
    /// Crewed team weapon: the sim models the crew, the gun's weapon and the gun entity's
    /// pivot rate, not the gun entity's armor, health, sight or speed.
    TeamWeapon,
    Vehicle,
}

/// A retail squad blueprint this build fields, as its files describe it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailUnitIdentity {
    /// `attrib/sbps/**` stem, the value of `UnitBlueprintStats::retail_squad`.
    pub sbps: &'static str,
    /// The squad's weapon entity: its first `squad_loadout_ext` entity typed `team_weapon`
    /// (the gun of a team weapon), else its first.
    pub ebps: &'static str,
    pub faction: Faction,
    pub body: UnitBody,
    /// Fires through the sim's indirect path (mortars, rocket artillery): shells land by
    /// scatter, and accuracy, cooldown, suppression and penetration play no part.
    pub indirect: bool,
    /// 1-based `combat_ext` hardpoint of the weapon this build models as the squad's
    /// weapon. `None` when the sim's weapon matches no single retail hardpoint.
    pub weapon_hardpoint: Option<u8>,
    /// Hardpoints the squad's barrage ability fires.
    pub barrage_hardpoints: &'static [u8],
    /// Retail ability this build's barrage for the squad stands for.
    pub barrage_ability: Option<&'static str>,
    pub squad_types: &'static [&'static str],
    pub unit_types: &'static [&'static str],
}

impl RetailUnitIdentity {
    /// The identity of a retail squad blueprint stem.
    pub fn by_sbps(sbps: &str) -> Option<&'static Self> {
        RETAIL_UNIT_IDENTITIES.iter().find(|unit| unit.sbps == sbps)
    }

    /// Whether `filter` picks this unit. `Player` picks every unit of the owner.
    pub fn matches(&self, filter: BulletinFilter) -> bool {
        match filter {
            BulletinFilter::Player => true,
            BulletinFilter::UnitType(t) => self.unit_types.contains(&t),
            BulletinFilter::SquadType(t) => self.squad_types.contains(&t),
            BulletinFilter::Unsupported => false,
        }
    }

    /// Whether a unit-level modifier aimed at this unit has a sim meaning.
    fn unit_reach(&self, m: &BulletinModifier) -> ModifierReach {
        use BulletinStat as S;
        use ModifierReach::{Applied, Unrepresented};
        match (m.apply, m.stat) {
            (BulletinApply::Weapon(hp), stat) if Some(hp) == self.weapon_hardpoint => match stat {
                S::Reload | S::Range => Applied,
                S::Cooldown
                | S::Accuracy
                | S::Penetration
                | S::Suppression
                | S::BurstRateOfFire
                    if !self.indirect =>
                {
                    Applied
                }
                // Indirect fire spreads its shells, a cannon its scatter angle and distance
                // (`UnitBulletinMods::direct_scatter`).
                S::Scatter => Applied,
                // `Squad::turret_traverse_rad_per_sec` turns the modeled turret.
                S::TurretTraverse if self.body == UnitBody::Vehicle => Applied,
                // Indirect shells hurt armor by an expected-penetration factor
                // (`SimWorld::apply_aoe_blast`), which the modifier scales.
                S::Penetration if self.indirect => Applied,
                _ => Unrepresented,
            },
            // The barrage gun's reload sets how fast its shells follow each other
            // (`UnitBulletinMods::barrage_reload`, Milestone 70).
            (BulletinApply::Weapon(hp), S::Scatter | S::Penetration | S::Reload)
                if self.barrage_hardpoints.contains(&hp) =>
            {
                Applied
            }
            // The barrage weapon exists, but only its spread is simulated.
            (BulletinApply::Weapon(hp), _) if self.barrage_hardpoints.contains(&hp) => {
                Unrepresented
            }
            // Milestone 70: a vehicle whose gun hangs on hardpoint 2 turns it with the mount
            // on hardpoint 1 (the 251/17's `flak38_dummy_vet2`).
            (BulletinApply::Weapon(1), S::TurretTraverse)
                if self.body == UnitBody::Vehicle && self.weapon_hardpoint == Some(2) =>
            {
                Applied
            }
            (BulletinApply::Weapon(hp), S::Suppression)
                if crate::abilities::bulletin_effects::SECONDARY_GUN_BULLETINS.contains(&(self.sbps, hp)) =>
            {
                Applied
            }
            // Smoke, flare, victor-target and other hardpoint weapons this build does not
            // fire at all.
            (BulletinApply::Weapon(_), _) => ModifierReach::Absent,
            (
                BulletinApply::Entity,
                S::Armor | S::MaxHealth | S::ReceivedAccuracy | S::Sight | S::MaxSpeed,
            ) if self.body != UnitBody::TeamWeapon => Applied,
            // Milestone 70 (BUG-290): the sim's one hit body of a team weapon is its crew, so
            // the gun entity's received accuracy makes the crew harder to hit.
            (BulletinApply::Entity, S::ReceivedAccuracy) => Applied,
            (BulletinApply::Entity, S::Rotation | S::Acceleration)
                if self.body == UnitBody::Vehicle =>
            {
                Applied
            }
            // The gun entity's `moving_ext.rotation_rate` pivots the team weapon
            // (`team_weapon_pivot_rad`).
            (BulletinApply::Entity, S::Rotation) if self.body == UnitBody::TeamWeapon => Applied,
            (
                BulletinApply::Squad | BulletinApply::SquadType,
                S::Experience | S::ReceivedSuppression,
            ) => Applied,
            (BulletinApply::SquadType, S::SquadBuildTime) => Applied,
            // A slot weapon this unit type carries or picks up (a Panzerschreck) is fitted
            // with the modifier (`WeaponTypeBulletinMods`, Milestone 70).
            (
                BulletinApply::WeaponType,
                S::Range | S::Penetration | S::Accuracy | S::Reload | S::Cooldown,
            ) if crate::stats::retail_slot_weapon(crate::abilities::bulletin_effects::fielded_slot_weapon(m.target))
                .is_some() =>
            {
                Applied
            }
            (BulletinApply::WeaponType, _) => ModifierReach::Absent,
            (
                BulletinApply::EntityType,
                S::BuildTime | S::CostManpower | S::CostFuel | S::CostMunition,
            ) => Applied,
            _ => Unrepresented,
        }
    }

    /// Whether `m` reaches this unit at all (ignoring army).
    pub fn is_reached_by(&self, m: &BulletinModifier) -> bool {
        match (m.filter, m.apply) {
            (BulletinFilter::Player, BulletinApply::SquadType) => m.target == self.sbps,
            (BulletinFilter::Player, BulletinApply::EntityType) => m.target == self.ebps,
            (
                BulletinFilter::Player,
                BulletinApply::Ability | BulletinApply::Upgrade | BulletinApply::WeaponType,
            ) => false,
            (filter, _) => self.matches(filter),
        }
    }
}

/// Commander abilities whose sim behavior is the retail ability file a bulletin names.
/// Call-ins this build binds to another unit's file (its Tiger reads `elefant_unlock`, its
/// King Tiger `jagdtiger`, its Churchill `churchill_avre`) are left out on purpose.
pub const BULLETIN_COMMANDER_ABILITIES: [(CommanderAbilityKind, &str, Faction); 6] = [
    (
        CommanderAbilityKind::CallInGuards,
        "cmd_guard_troops",
        Faction::Soviet,
    ),
    (
        CommanderAbilityKind::CallInShocks,
        "cmd_shock_troops",
        Faction::Soviet,
    ),
    (
        CommanderAbilityKind::HeavyMortarBarrage,
        "cmd_120mm_mortar_crew",
        Faction::Soviet,
    ),
    (
        CommanderAbilityKind::CallInIs2,
        "cmd_is2_heavy_tank",
        Faction::Soviet,
    ),
    (
        CommanderAbilityKind::MortarHalftrackUs,
        "m21_mortar_halftrack_dispatch",
        Faction::UsForces,
    ),
    (
        CommanderAbilityKind::ShermanBulldozer,
        "sherman_bulldozer_dispatch",
        Faction::UsForces,
    ),
];

/// Squad grenade abilities this build throws, by retail ability file
/// (`ArmyStatsDb::grenade_for_faction`).
pub const BULLETIN_GRENADE_ABILITIES: [(&str, Faction); 2] = [
    ("conscript_molotov_cocktail_mp", Faction::Soviet),
    // US Riflemen's Mk 2 (`squad_grenade`): cost, recharge and range read the bulletins.
    ("mk2_fragmentation_grenade_mp", Faction::UsForces),
];

/// Squad-kit abilities (`retail_squad_kits.json`) whose cast pays and recharges with the
/// owner's bulletin `ability_cost_munition_multiplier` and `ability_recharge_time_modifier`
/// (`SimWorld::pay_kit_ability`). Ardennes Assault "Grenade Supplies" names these.
pub const BULLETIN_KIT_ABILITIES: [(&str, Faction); 4] = [
    (
        "paratrooper_mk2_fragmentation_grenade_mp",
        Faction::UsForces,
    ),
    ("m23_smoke_stream_rifle_grenade_mp", Faction::UsForces),
    ("m23_smoke_stream_rifle_grenade_vet_mp", Faction::UsForces),
    ("m23_smoke_stream_echelon_grenade_vet_mp", Faction::UsForces),
];

/// Unit types of the one `required_any_in_list` capture requirement retail bulletins carry:
/// Ardennes Assault "Fast Capture" (`ardennes_rewards/airborne/fast_capture`) speeds the
/// capture and decapture of squads holding `aef_paratroopers` or `aef_pathfinder`.
pub const BULLETIN_CAPTURE_UNIT_TYPES: [&str; 2] = ["aef_paratroopers", "aef_pathfinder"];

/// Squad upgrades this build fits, by retail upgrade file.
pub const BULLETIN_SQUAD_UPGRADES: [(SquadUpgrade, &str, Faction); 1] = [(
    SquadUpgrade::QuadFifty,
    "m5_halftrack_72k_aa_gun_package_mp",
    Faction::Soviet,
)];

/// Field defenses whose placed entity is the exact retail blueprint an engineer menu
/// (`squad_engineer_ext`) builds. Bulletins naming another blueprint of the same kind (the
/// Soviet engineer bulletin names `aef_barbed_wire_fence_mp`, Soviet engineers place
/// `barbed_wire_fence__construction__mp`) do not reach them.
pub const BULLETIN_FIELD_DEFENSES: [(Faction, FieldDefenseKind, &str); 15] = [
    (
        Faction::Soviet,
        FieldDefenseKind::LandMine,
        "soviet_mine_mp",
    ),
    (
        Faction::Soviet,
        FieldDefenseKind::BarbedWire,
        "barbed_wire_fence__construction__mp",
    ),
    (
        Faction::Wehrmacht,
        FieldDefenseKind::LandMine,
        "mine_field_mp",
    ),
    (
        Faction::Wehrmacht,
        FieldDefenseKind::BarbedWire,
        "barbed_wire_fence__construction__mp",
    ),
    (Faction::Wehrmacht, FieldDefenseKind::Bunker, "bunker_mp"),
    (
        Faction::Wehrmacht,
        FieldDefenseKind::TankTrap,
        "tank_trap__construction__",
    ),
    (
        Faction::UsForces,
        FieldDefenseKind::BarbedWire,
        "aef_barbed_wire_fence__construction__mp",
    ),
    (
        Faction::UsForces,
        FieldDefenseKind::TankTrap,
        "aef_tank_trap__construction__mp",
    ),
    // Rear Echelon caches (Ardennes "Extra Munitions" and "Priority Fuel").
    (
        Faction::UsForces,
        FieldDefenseKind::MunitionsCache,
        "observation_post_munition_aef_mp",
    ),
    (
        Faction::UsForces,
        FieldDefenseKind::FuelCache,
        "observation_post_fuel_aef_mp",
    ),
    (Faction::Okw, FieldDefenseKind::LandMine, "schu_mine_42_mp"),
    (
        Faction::Okw,
        FieldDefenseKind::BarbedWire,
        "reinforced_barbed_wire_fence__construction__mp",
    ),
    (
        Faction::Okw,
        FieldDefenseKind::TankTrap,
        "tank_trap__construction__",
    ),
    (Faction::British, FieldDefenseKind::LandMine, "brit_mine_mp"),
    (
        Faction::British,
        FieldDefenseKind::BarbedWire,
        "barbed_wire_fence__construction__mp",
    ),
];

impl BulletinModifier {
    /// `base` with this modifier applied.
    pub fn apply_to(&self, base: f32) -> f32 {
        match self.op {
            ModifierOp::Multiply => base * self.value,
            ModifierOp::Add => base + self.value,
            ModifierOp::Enable => base,
        }
    }

    /// Whether the modifier is for `faction`'s units.
    pub fn is_for(&self, faction: Faction) -> bool {
        self.armies.contains(&faction)
    }

    /// How the modifier lands for `faction` in this build.
    pub fn reach(&self, faction: Faction) -> ModifierReach {
        use BulletinStat as S;
        if self.stat == S::Aura {
            // Milestone 70 (BUG-290): the two officer auras (`crate::abilities::bulletin_effects::OFFICER_AURAS`).
            return if crate::abilities::bulletin_effects::officer_aura(faction).is_some() {
                ModifierReach::Applied
            } else {
                ModifierReach::Unrepresented
            };
        }
        if crate::abilities::bulletin_effects::emplacement_modifier(faction, self) {
            return ModifierReach::Applied;
        }
        if self.filter == BulletinFilter::Unsupported
            && matches!(
                self.stat,
                S::CaptureRate | S::DecaptureRate | S::EnableCapture
            )
        {
            // Fast Capture's `required_any_in_list` (`BULLETIN_CAPTURE_UNIT_TYPES`) is
            // modeled in `step_capture_points`; the units already capture, so `enable` holds.
            let fielded = RETAIL_UNIT_IDENTITIES.iter().any(|unit| {
                unit.faction == faction
                    && unit
                        .unit_types
                        .iter()
                        .any(|t| BULLETIN_CAPTURE_UNIT_TYPES.contains(t))
            });
            return if fielded {
                ModifierReach::Applied
            } else {
                ModifierReach::Absent
            };
        }
        if self.filter == BulletinFilter::Unsupported {
            // The requirement cannot be read, so whatever it reaches is not simulated; a
            // target this build does not field at all is still absent.
            let as_player = Self {
                filter: BulletinFilter::Player,
                ..*self
            };
            return match self.apply {
                BulletinApply::Ability
                | BulletinApply::Upgrade
                | BulletinApply::EntityType
                | BulletinApply::WeaponType
                    if as_player.reach(faction) == ModifierReach::Absent =>
                {
                    ModifierReach::Absent
                }
                // The requirement only names the squad that owns the ability (the Artillery
                // Field Officer's Coordinated Barrage), so the ability modifier is enough.
                BulletinApply::Ability => as_player.reach(faction),
                _ => ModifierReach::Unrepresented,
            };
        }
        if self.filter == BulletinFilter::Player {
            match self.apply {
                BulletinApply::Ability => {
                    let barrage = RETAIL_UNIT_IDENTITIES.iter().any(|unit| {
                        unit.faction == faction && unit.barrage_ability == Some(self.target)
                    });
                    let grenade = BULLETIN_GRENADE_ABILITIES
                        .iter()
                        .any(|(name, f)| *name == self.target && *f == faction);
                    let kit = BULLETIN_KIT_ABILITIES
                        .iter()
                        .any(|(name, f)| *name == self.target && *f == faction)
                        || crate::abilities::bulletin_effects::fielded_kit_ability(faction, self.target);
                    if kit && !grenade {
                        // Every cast path reads `SimWorld::effective_ability` (Milestone 70).
                        return match self.stat {
                            S::AbilityRecharge
                            | S::AbilityMunitionCost
                            | S::AbilityRange
                            | S::AbilityDuration => ModifierReach::Applied,
                            _ => ModifierReach::Unrepresented,
                        };
                    }
                    let commander = BULLETIN_COMMANDER_ABILITIES
                        .iter()
                        .any(|(_, name, f)| *name == self.target && *f == faction)
                        || crate::doctrine::doctrine_names_for(faction)
                            .any(|name| name == self.target);
                    return match self.stat {
                        S::AbilityRecharge | S::AbilityMunitionCost
                            if barrage || grenade || commander =>
                        {
                            ModifierReach::Applied
                        }
                        // The doctrine engine scales how long its buffs, recon and loiters run.
                        S::AbilityDuration if commander => ModifierReach::Applied,
                        S::AbilityRange if barrage || grenade => ModifierReach::Applied,
                        _ if barrage || grenade || commander => ModifierReach::Unrepresented,
                        _ => ModifierReach::Absent,
                    };
                }
                BulletinApply::Upgrade => {
                    let fitted = BULLETIN_SQUAD_UPGRADES
                        .iter()
                        .any(|(_, name, f)| *name == self.target && *f == faction)
                        || crate::abilities::bulletin_effects::fielded_kit_upgrade(faction, self.target);
                    // HQ research (`SimWorld::faction_tech_cost`) pays with the cost modifiers.
                    let researched = FactionTech::for_faction(faction)
                        .iter()
                        .any(|t| t.retail_blueprint() == self.target);
                    if researched && !fitted {
                        return match self.stat {
                            S::UpgradeManpowerCost
                            | S::UpgradeMunitionCost
                            | S::UpgradeFuelCost => ModifierReach::Applied,
                            _ => ModifierReach::Unrepresented,
                        };
                    }
                    return match self.stat {
                        S::UpgradeMunitionCost | S::UpgradeTime if fitted => ModifierReach::Applied,
                        _ if fitted => ModifierReach::Unrepresented,
                        _ => ModifierReach::Absent,
                    };
                }
                BulletinApply::EntityType => {
                    let defense = BULLETIN_FIELD_DEFENSES
                        .iter()
                        .any(|(f, _, name)| *f == faction && *name == self.target);
                    if defense {
                        return match self.stat {
                            S::BuildTime | S::CostManpower | S::CostFuel | S::CostMunition => {
                                ModifierReach::Applied
                            }
                            _ => ModifierReach::Unrepresented,
                        };
                    }
                }
                // A slot weapon (`stats::retail_slot_weapon`) the squad picks up carries the
                // owner's weapon-type modifiers (`WeaponTypeBulletinMods`).
                BulletinApply::WeaponType => {
                    if crate::stats::retail_slot_weapon(self.target).is_none() {
                        return ModifierReach::Absent;
                    }
                    return match self.stat {
                        S::Range | S::Penetration | S::Accuracy | S::Reload | S::Cooldown => {
                            ModifierReach::Applied
                        }
                        _ => ModifierReach::Unrepresented,
                    };
                }
                _ => {}
            }
        }
        let mut reach = ModifierReach::Absent;
        for unit in RETAIL_UNIT_IDENTITIES
            .iter()
            .filter(|unit| unit.faction == faction && unit.is_reached_by(self))
        {
            match unit.unit_reach(self) {
                ModifierReach::Unrepresented => return ModifierReach::Unrepresented,
                ModifierReach::Applied => reach = ModifierReach::Applied,
                ModifierReach::Absent => {}
            }
        }
        reach
    }
}

/// Bulletin folders of Tier 4 / heavy artillery units: the retail `inventory_item_category`
/// files them with the chassis (`medium_tanks` for the Priest, Sexton and Calliope,
/// `light_vehicles` for the Katyusha, Panzerwerfer and Walking Stuka, `mortars` for the Land
/// Mattress), but each is its army's late-game artillery piece.
pub const BULLETIN_ARTILLERY_UNIT_DIRS: [&str; 10] = [
    "b4",
    "calliope",
    "fh18",
    "katyusha",
    "land_matt",
    "ml20",
    "panzerwerfer",
    "priest",
    "sexton",
    "walkingstuka",
];

/// Unit names in the file stem of a bulletin kept loose in an `artillery` folder
/// (`artillery/build_katyusha_panzerwerfer`, `content_update/aef/artillery/priest_range`).
const BULLETIN_ARTILLERY_UNIT_STEMS: [&str; 6] = [
    "katyusha",
    "panzerwerfer",
    "panzerfwerfer",
    "priest",
    "ml20",
    "fh18",
];

impl RetailBulletin {
    /// Loadout grouping category: the retail `category`, except that bulletins of a Tier 4
    /// artillery unit ([`BULLETIN_ARTILLERY_UNIT_DIRS`]: Priest, Sexton, Calliope, Katyusha,
    /// Panzerwerfer, Walking Stuka, Land Mattress, B-4, ML-20, leFH 18) group as
    /// `artillery` (Tier 4) instead of their chassis category. `category` stays the retail
    /// value the installed-game parity test checks.
    pub fn tier_category(&self) -> &'static str {
        let path = self.rgd_path.trim_end_matches(".rgd");
        let mut parts: Vec<&str> = path.split('/').collect();
        let stem = parts.pop().unwrap_or("");
        let in_unit_dir = parts
            .iter()
            .any(|d| BULLETIN_ARTILLERY_UNIT_DIRS.contains(d));
        let loose_in_artillery = parts.last() == Some(&"artillery")
            && BULLETIN_ARTILLERY_UNIT_STEMS
                .iter()
                .any(|u| stem.contains(u));
        if in_unit_dir || loose_in_artillery {
            "artillery"
        } else {
            self.category
        }
    }

    /// The retail row with this `server_id`.
    pub fn by_server_id(server_id: u32) -> Option<&'static RetailBulletin> {
        RETAIL_BULLETINS
            .iter()
            .find(|row| row.server_id == server_id)
    }

    /// The modifiers this bulletin's reward upgrade applies.
    pub fn effects(&self) -> &'static RetailBulletinEffects {
        RETAIL_BULLETIN_EFFECTS
            .iter()
            .find(|fx| fx.server_id == self.server_id)
            .expect("every retail bulletin has an effects row")
    }

    /// The modifiers aimed at `faction`'s units.
    pub fn modifiers_for(
        &self,
        faction: Faction,
    ) -> impl Iterator<Item = &'static BulletinModifier> {
        self.effects()
            .modifiers
            .iter()
            .filter(move |m| m.is_for(faction))
    }

    /// Whether a `faction` player can equip it in this build, and why not.
    pub fn support(&self, faction: Faction) -> BulletinSupport {
        if !self.serves(faction) {
            return BulletinSupport::WrongArmy;
        }
        if self.effects().modifiers.is_empty() {
            return BulletinSupport::NoRetailEffect;
        }
        let mut applied = false;
        for m in self.modifiers_for(faction) {
            match m.reach(faction) {
                ModifierReach::Applied => applied = true,
                ModifierReach::Absent => {}
                ModifierReach::Unrepresented => return BulletinSupport::MechanicMissing(m.stat),
            }
        }
        if applied {
            BulletinSupport::Supported
        } else {
            BulletinSupport::NotInThisBuild
        }
    }
}

impl Faction {
    /// The retail bulletins this army can equip in this build.
    pub fn equippable_bulletins(self) -> Vec<&'static RetailBulletin> {
        self.bulletin_roster()
            .into_iter()
            .filter(|row| row.support(self).is_equippable())
            .collect()
    }
}

/// Bulletin multipliers one squad carries, folded from its owner's equipped bulletins.
///
/// Body and weapon values are written into the squad's blueprint when it spawns; the squad
/// keeps the whole set so a weapon fitted later (the M5 Quad .50) and the paths that read
/// stats at use time (indirect scatter, barrages, veterancy, suppression) use them too.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct UnitBulletinMods {
    pub reload: f32,
    pub cooldown: f32,
    /// `weapon_burst_rate_of_fire_modifier`: rounds per burst for the same burst time.
    #[serde(default = "one_f32")]
    pub burst_rate: f32,
    pub accuracy: f32,
    pub penetration: f32,
    pub range: f32,
    pub suppression: f32,
    /// Indirect-fire scatter of the squad's own weapon.
    pub scatter: f32,
    pub barrage_scatter: f32,
    /// Reload of the barrage gun: seconds between its shells (Milestone 70).
    #[serde(default = "one_f32")]
    pub barrage_reload: f32,
    pub barrage_recharge: f32,
    pub barrage_range: f32,
    pub barrage_cost: f32,
    pub armor_mult: f32,
    pub armor_add: f32,
    pub health: f32,
    pub received_accuracy: f32,
    pub sight: f32,
    pub speed: f32,
    pub rotation: f32,
    pub acceleration: f32,
    pub experience: f32,
    pub received_suppression: f32,
    /// `horizontal_speed_weapon_modifier` on the modeled turret weapon.
    #[serde(default = "one_f32")]
    pub turret_traverse: f32,
    /// Scatter angle and distance of the squad's own direct-fire gun (Milestone 70).
    #[serde(default = "one_f32")]
    pub direct_scatter: f32,
}

fn one_f32() -> f32 {
    1.0
}

impl Default for UnitBulletinMods {
    fn default() -> Self {
        Self {
            reload: 1.0,
            cooldown: 1.0,
            burst_rate: 1.0,
            accuracy: 1.0,
            penetration: 1.0,
            range: 1.0,
            suppression: 1.0,
            scatter: 1.0,
            barrage_scatter: 1.0,
            barrage_reload: 1.0,
            barrage_recharge: 1.0,
            barrage_range: 1.0,
            barrage_cost: 1.0,
            armor_mult: 1.0,
            armor_add: 0.0,
            health: 1.0,
            received_accuracy: 1.0,
            sight: 1.0,
            speed: 1.0,
            rotation: 1.0,
            acceleration: 1.0,
            experience: 1.0,
            received_suppression: 1.0,
            turret_traverse: 1.0,
            direct_scatter: 1.0,
        }
    }
}

impl UnitBulletinMods {
    /// Fold the modifiers of `bulletins` (retail server ids) that a `faction` player's
    /// `unit` receives. Only [`ModifierReach::Applied`] combinations count, so this is the
    /// same rule [`RetailBulletin::support`] reports.
    pub fn for_unit(faction: Faction, bulletins: &[u32], unit: &RetailUnitIdentity) -> Self {
        use BulletinStat as S;
        let mut mods = Self::default();
        for m in bulletins
            .iter()
            .filter_map(|id| RetailBulletin::by_server_id(*id))
            .flat_map(|row| row.modifiers_for(faction))
        {
            if m.filter == BulletinFilter::Player && m.apply == BulletinApply::Ability {
                if unit.barrage_ability == Some(m.target) {
                    match m.stat {
                        S::AbilityRecharge => {
                            mods.barrage_recharge = m.apply_to(mods.barrage_recharge)
                        }
                        S::AbilityRange => mods.barrage_range = m.apply_to(mods.barrage_range),
                        S::AbilityMunitionCost => mods.barrage_cost = m.apply_to(mods.barrage_cost),
                        _ => {}
                    }
                }
                continue;
            }
            if !unit.is_reached_by(m) || unit.unit_reach(m) != ModifierReach::Applied {
                continue;
            }
            // Only the slot weapon it names, never the rifles beside it
            // (`WeaponTypeBulletinMods`).
            if m.apply == BulletinApply::WeaponType {
                continue;
            }
            let barrage_only =
                matches!(m.apply, BulletinApply::Weapon(hp) if Some(hp) != unit.weapon_hardpoint);
            let slot = match m.stat {
                // `weapon_suppression` on a hull gun: `SimWorld::fit_secondary_bulletins`.
                S::Suppression if barrage_only => continue,
                S::Reload if barrage_only => &mut mods.barrage_reload,
                S::Reload => &mut mods.reload,
                S::Cooldown => &mut mods.cooldown,
                S::BurstRateOfFire => &mut mods.burst_rate,
                S::Accuracy => &mut mods.accuracy,
                S::Penetration => &mut mods.penetration,
                S::Range => &mut mods.range,
                S::Suppression => &mut mods.suppression,
                S::Scatter if barrage_only => &mut mods.barrage_scatter,
                S::Scatter if !unit.indirect => &mut mods.direct_scatter,
                S::Scatter => &mut mods.scatter,
                S::Armor if m.op == ModifierOp::Add => &mut mods.armor_add,
                S::Armor => &mut mods.armor_mult,
                S::MaxHealth => &mut mods.health,
                S::ReceivedAccuracy => &mut mods.received_accuracy,
                S::Sight => &mut mods.sight,
                S::MaxSpeed => &mut mods.speed,
                S::Rotation => &mut mods.rotation,
                S::Acceleration => &mut mods.acceleration,
                S::Experience => &mut mods.experience,
                S::ReceivedSuppression => &mut mods.received_suppression,
                S::TurretTraverse => &mut mods.turret_traverse,
                // Production-time modifiers are read by `production_mods`.
                _ => continue,
            };
            *slot = m.apply_to(*slot);
        }
        // An indirect barrage fired from the modeled hardpoint (the Katyusha) scatters with it.
        if unit
            .barrage_hardpoints
            .iter()
            .any(|hp| Some(*hp) == unit.weapon_hardpoint)
        {
            mods.barrage_scatter *= mods.scatter;
        }
        mods
    }

    /// Whether every value is the neutral one.
    pub fn is_neutral(&self) -> bool {
        *self == Self::default()
    }

    /// Apply the weapon multipliers to the squad's modeled weapon.
    pub fn apply_weapon(&self, w: &mut crate::stats::WeaponStats) {
        w.reload_secs *= self.reload;
        w.cooldown_secs *= self.cooldown;
        if w.rounds_per_burst > 1 && self.burst_rate != 1.0 {
            w.rounds_per_burst =
                ((w.rounds_per_burst as f32 * self.burst_rate).round() as u32).max(1);
        }
        w.acc_near *= self.accuracy;
        w.acc_mid *= self.accuracy;
        w.acc_far *= self.accuracy;
        w.pen_near *= self.penetration;
        w.pen_mid *= self.penetration;
        w.pen_far *= self.penetration;
        w.range_far *= self.range;
        w.suppression_per_shot *= self.suppression;
        w.scatter_angle_deg *= self.direct_scatter;
        w.scatter_distance_max *= self.direct_scatter;
    }

    /// Apply the body and main-weapon multipliers to a squad already on the map.
    pub(crate) fn apply_squad(&self, sq: &mut crate::Squad) {
        sq.armor_front = sq.armor_front * self.armor_mult + self.armor_add;
        sq.armor_rear = sq.armor_rear * self.armor_mult + self.armor_add;
        sq.hp_per_model *= self.health;
        sq.current_model_hp *= self.health;
        for hp in &mut sq.model_hps {
            *hp *= self.health;
        }
        sq.target_size *= self.received_accuracy;
        sq.vision_radius *= self.sight;
        sq.speed *= self.speed;
        sq.rotation_rate_rad *= self.rotation;
        sq.acceleration *= self.acceleration;
        sq.deceleration *= self.acceleration;
        self.apply_weapon(&mut sq.weapon);
    }

    /// Apply the body multipliers to a blueprint about to spawn.
    pub fn apply_body(&self, bp: &mut crate::stats::UnitBlueprintStats) {
        bp.armor_front = bp.armor_front * self.armor_mult + self.armor_add;
        bp.armor_rear = bp.armor_rear * self.armor_mult + self.armor_add;
        bp.hp_per_model *= self.health;
        bp.target_size *= self.received_accuracy;
        bp.vision_radius *= self.sight;
        bp.speed *= self.speed;
        bp.rotation_rate_deg *= self.rotation;
        bp.acceleration *= self.acceleration;
        bp.deceleration *= self.acceleration;
    }
}

/// Production multipliers `(build_time, manpower, munitions, fuel)` a `faction` player's
/// bulletins give `unit`: `squad_build_time_modifier` on its squad blueprint, and
/// `cost_ticks` / cost modifiers on its entity blueprint.
pub fn production_mods(
    faction: Faction,
    bulletins: &[u32],
    unit: &RetailUnitIdentity,
) -> (f32, f32, f32, f32) {
    use BulletinStat as S;
    let (mut time, mut mp, mut mun, mut fuel) = (1.0f32, 1.0f32, 1.0f32, 1.0f32);
    for m in bulletins
        .iter()
        .filter_map(|id| RetailBulletin::by_server_id(*id))
        .flat_map(|row| row.modifiers_for(faction))
        .filter(|m| m.filter == BulletinFilter::Player && unit.is_reached_by(m))
    {
        match m.stat {
            S::SquadBuildTime | S::BuildTime => time = m.apply_to(time),
            S::CostManpower => mp = m.apply_to(mp),
            S::CostMunition => mun = m.apply_to(mun),
            S::CostFuel => fuel = m.apply_to(fuel),
            _ => {}
        }
    }
    (time, mp, mun, fuel)
}

/// Player-level multiplier the `faction` player's bulletins put on `stat` of the retail
/// ability, upgrade or field-defense blueprint `target`.
pub fn player_target_mult(
    faction: Faction,
    bulletins: &[u32],
    target: &str,
    stat: BulletinStat,
) -> f32 {
    bulletins
        .iter()
        .filter_map(|id| RetailBulletin::by_server_id(*id))
        .flat_map(|row| row.modifiers_for(faction))
        .filter(|m| {
            (m.filter == BulletinFilter::Player
                || (m.filter == BulletinFilter::Unsupported && m.apply == BulletinApply::Ability))
                && m.target == target
                && m.stat == stat
        })
        .fold(1.0, |acc, m| m.apply_to(acc))
}

/// Weapon-blueprint multipliers (`apply_to_weapon_type`) one player's bulletins put on a
/// slot weapon. A squad keeps them so a weapon it picks up later is fitted with them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeaponTypeBulletinMods {
    /// Retail weapon blueprint stem (`m9_bazooka_mp`).
    pub weapon: String,
    pub range: f32,
    pub penetration: f32,
    pub accuracy: f32,
    pub reload: f32,
    pub cooldown: f32,
}

impl WeaponTypeBulletinMods {
    fn neutral(weapon: &str) -> Self {
        Self {
            weapon: weapon.to_string(),
            range: 1.0,
            penetration: 1.0,
            accuracy: 1.0,
            reload: 1.0,
            cooldown: 1.0,
        }
    }

    /// One row per slot weapon a `faction` player's `bulletins` change.
    pub fn for_player(faction: Faction, bulletins: &[u32]) -> Vec<Self> {
        Self::for_unit(faction, bulletins, None)
    }

    /// [`Self::for_player`] plus the modifiers aimed at `unit` alone (the Volksgrenadiers'
    /// Panzerschreck, "Reverse Engineering").
    pub fn for_unit(
        faction: Faction,
        bulletins: &[u32],
        unit: Option<&RetailUnitIdentity>,
    ) -> Vec<Self> {
        use BulletinStat as S;
        let mut out: Vec<Self> = Vec::new();
        for m in bulletins
            .iter()
            .filter_map(|id| RetailBulletin::by_server_id(*id))
            .flat_map(|row| row.modifiers_for(faction))
            .filter(|m| {
                (m.filter == BulletinFilter::Player || unit.is_some_and(|u| u.matches(m.filter)))
                    && m.apply == BulletinApply::WeaponType
                    && m.reach(faction) == ModifierReach::Applied
            })
        {
            let target = crate::abilities::bulletin_effects::fielded_slot_weapon(m.target);
            let i = match out.iter().position(|w| w.weapon == target) {
                Some(i) => i,
                None => {
                    out.push(Self::neutral(target));
                    out.len() - 1
                }
            };
            let row = &mut out[i];
            let slot = match m.stat {
                S::Range => &mut row.range,
                S::Penetration => &mut row.penetration,
                S::Accuracy => &mut row.accuracy,
                S::Reload => &mut row.reload,
                S::Cooldown => &mut row.cooldown,
                _ => continue,
            };
            *slot = m.apply_to(*slot);
        }
        out
    }

    /// Fit the multipliers to `w` when it is this row's weapon.
    pub fn apply(&self, stem: &str, w: &mut crate::stats::WeaponStats) {
        if stem != self.weapon {
            return;
        }
        w.range_far *= self.range;
        w.pen_near *= self.penetration;
        w.pen_mid *= self.penetration;
        w.pen_far *= self.penetration;
        w.acc_near *= self.accuracy;
        w.acc_mid *= self.accuracy;
        w.acc_far *= self.accuracy;
        w.reload_secs *= self.reload;
        w.cooldown_secs *= self.cooldown;
    }
}

/// Retail entity blueprint of a `faction` field defense, when this build places the exact one.
pub fn retail_field_defense_entity(
    faction: Faction,
    kind: FieldDefenseKind,
) -> Option<&'static str> {
    BULLETIN_FIELD_DEFENSES
        .iter()
        .find(|(f, k, _)| *f == faction && *k == kind)
        .map(|(_, _, name)| *name)
}

/// Retail ability file of a commander ability, when the sim ability is that ability.
pub fn retail_commander_ability(kind: CommanderAbilityKind) -> Option<&'static str> {
    BULLETIN_COMMANDER_ABILITIES
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map(|(_, name, _)| *name)
}

/// Retail upgrade file of a squad upgrade, when the sim upgrade is that upgrade.
pub fn retail_squad_upgrade(upgrade: SquadUpgrade, faction: Faction) -> Option<&'static str> {
    BULLETIN_SQUAD_UPGRADES
        .iter()
        .find(|(u, _, f)| *u == upgrade && *f == faction)
        .map(|(_, name, _)| *name)
}

const fn m(
    filter: BulletinFilter,
    stat: BulletinStat,
    apply: BulletinApply,
    target: &'static str,
    op: ModifierOp,
    value: f32,
    armies: &'static [Faction],
) -> BulletinModifier {
    BulletinModifier {
        filter,
        stat,
        apply,
        target,
        op,
        value,
        armies,
    }
}

const fn fx(
    server_id: u32,
    reward_upgrade: &'static str,
    modifiers: &'static [BulletinModifier],
) -> RetailBulletinEffects {
    RetailBulletinEffects {
        server_id,
        reward_upgrade,
        modifiers,
    }
}

#[allow(clippy::too_many_arguments)]
const fn u(
    sbps: &'static str,
    ebps: &'static str,
    faction: Faction,
    body: UnitBody,
    indirect: bool,
    weapon_hardpoint: Option<u8>,
    barrage_hardpoints: &'static [u8],
    barrage_ability: Option<&'static str>,
    squad_types: &'static [&'static str],
    unit_types: &'static [&'static str],
) -> RetailUnitIdentity {
    RetailUnitIdentity {
        sbps,
        ebps,
        faction,
        body,
        indirect,
        weapon_hardpoint,
        barrage_hardpoints,
        barrage_ability,
        squad_types,
        unit_types,
    }
}

use BulletinApply as A;
use BulletinFilter as F;
use BulletinStat as S;
use ModifierOp as Op;

// @generated from the installed game's `attrib/intel_bulletin/**` `intel_bag.reward_upgrade`
// -> `attrib/upgrade/intel_bulletins/**` `upgrade_bag.actions`. Regenerate with the stats test
// `retail_bulletin_effects_match_the_installed_game` as the check.
#[rustfmt::skip]
pub static RETAIL_BULLETIN_EFFECTS: &[RetailBulletinEffects] = &[
    // Ardennes Assault reward bulletins (US Forces).
    fx(395920, "assassinate", &[m(F::UnitType("aef_pathfinder"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::UsForces]), m(F::UnitType("aef_pathfinder"), S::Sight, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(395921, "extra_munitions", &[m(F::Player, S::CostManpower, A::EntityType, "observation_post_munition_aef_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::BuildTime, A::EntityType, "observation_post_munition_aef_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(395919, "fast_capture", &[m(F::Unsupported, S::CaptureRate, A::Squad, "", Op::Multiply, 1.05, &[Faction::UsForces]), m(F::Unsupported, S::DecaptureRate, A::Squad, "", Op::Multiply, 1.05, &[Faction::UsForces]), m(F::Unsupported, S::EnableCapture, A::Entity, "", Op::Enable, 1.0, &[Faction::UsForces])]),
    fx(395923, "backbone_army", &[m(F::Player, S::BuildTime, A::EntityType, "rear_echelon_troop_mp", Op::Multiply, 0.9, &[Faction::UsForces]), m(F::Player, S::BuildTime, A::EntityType, "rifleman_soldier_mp", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(395922, "lmg_supplies", &[m(F::Player, S::UpgradeManpowerCost, A::Upgrade, "weapon_rack_upgrade_mp", Op::Multiply, 0.9, &[Faction::UsForces]), m(F::Player, S::UpgradeFuelCost, A::Upgrade, "weapon_rack_upgrade_mp", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(395924, "priority_fuel", &[m(F::Player, S::CostManpower, A::EntityType, "observation_post_fuel_aef_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::BuildTime, A::EntityType, "observation_post_fuel_aef_mp", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(395927, "grenade_supplies", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "mk2_fragmentation_grenade_mp", Op::Multiply, 0.93, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "mk2_fragmentation_grenade_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityMunitionCost, A::Ability, "paratrooper_mk2_fragmentation_grenade_mp", Op::Multiply, 0.93, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "paratrooper_mk2_fragmentation_grenade_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityMunitionCost, A::Ability, "m23_smoke_stream_rifle_grenade_mp", Op::Multiply, 0.93, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "m23_smoke_stream_rifle_grenade_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityMunitionCost, A::Ability, "m23_smoke_stream_rifle_grenade_vet_mp", Op::Multiply, 0.93, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "m23_smoke_stream_rifle_grenade_vet_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityMunitionCost, A::Ability, "m23_smoke_stream_echelon_grenade_vet_mp", Op::Multiply, 0.93, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "m23_smoke_stream_echelon_grenade_vet_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(395926, "officer_rally", &[m(F::Unsupported, S::Aura, A::Entity, "", Op::Multiply, 1.0, &[Faction::UsForces])]),
    fx(395925, "veteran_medic", &[m(F::Player, S::SquadBuildTime, A::SquadType, "dodge_wc51_ambulance_squad_mp", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(395930, "abundant_team_weapons", &[m(F::Player, S::BuildTime, A::EntityType, "m1_57mm_antitank_gun_mp", Op::Multiply, 0.92, &[Faction::UsForces]), m(F::Player, S::BuildTime, A::EntityType, "m1_75mm_pack_howitzer_mp", Op::Multiply, 0.92, &[Faction::UsForces]), m(F::Player, S::BuildTime, A::EntityType, "m2hb_50cal_machine_gun_mp", Op::Multiply, 0.92, &[Faction::UsForces])]),
    fx(395931, "bazooka_range", &[m(F::Player, S::Range, A::WeaponType, "m9_bazooka_mp", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(395929, "cheap_team_weapons", &[m(F::Player, S::CostManpower, A::EntityType, "m1_57mm_antitank_gun_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::CostManpower, A::EntityType, "m1_75mm_pack_howitzer_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::CostManpower, A::EntityType, "m2hb_50cal_machine_gun_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(18438, "scatter_b4", &[m(F::UnitType("b4_howitzer"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(5857, "build_katyusha_panzerwerfer", &[m(F::Player, S::SquadBuildTime, A::SquadType, "panzerwerfer_squad_mp", Op::Multiply, 0.5, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "katyusha_bm-13n_squad_mp", Op::Multiply, 0.5, &[Faction::Soviet])]),
    fx(5858, "build_ml20_fh18", &[m(F::Player, S::BuildTime, A::EntityType, "m1937_152mm_ml_20_artillery_mp", Op::Multiply, 0.5, &[Faction::Soviet]), m(F::Player, S::BuildTime, A::EntityType, "howitzer_105mm_le_fh18_mp", Op::Multiply, 0.5, &[Faction::Wehrmacht])]),
    fx(5805, "ability_recharge_fh18", &[m(F::Player, S::AbilityRecharge, A::Ability, "howitzer_105mm_barrage_ability_mp", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5804, "arpen_fh18", &[m(F::Player, S::Experience, A::SquadType, "howitzer_105mm_le_fh18_artillery_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5807, "gain_vet_katyusha", &[m(F::Player, S::Experience, A::SquadType, "katyusha_bm-13n_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5806, "dmg_katyusha", &[m(F::UnitType("katyusha"), S::Penetration, A::Weapon(2), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5800, "arpen_ml20", &[m(F::UnitType("ml20_artillery"), S::Scatter, A::Weapon(2), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(5802, "range_ml20", &[m(F::UnitType("ml20_artillery"), S::Reload, A::Weapon(2), "", Op::Multiply, 0.96, &[Faction::Soviet]), m(F::UnitType("ml20_artillery"), S::Reload, A::Weapon(4), "", Op::Multiply, 0.96, &[Faction::Soviet])]),
    fx(5801, "dmg_ml20", &[m(F::Player, S::AbilityRecharge, A::Ability, "ml_20_152mm_barrage_ability_mp", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(5809, "armor_panzerwerfer", &[m(F::UnitType("panzerwerfer"), S::Penetration, A::Weapon(2), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5808, "dmg_panzerwerfer", &[m(F::Player, S::AbilityRecharge, A::Ability, "panzerwerfer_rocket_barrage_mp", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5822, "acc_dmg_brummbar", &[m(F::UnitType("brummbar"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(5823, "gain_vet_dmg_brummbar", &[m(F::Player, S::Experience, A::SquadType, "brummbar_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5855, "build_brummbar_isu152_su85", &[m(F::Player, S::AbilityRecharge, A::Ability, "cmd_isu-152", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "brummbar_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "su-85_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5856, "build_su76_stug", &[m(F::Player, S::SquadBuildTime, A::SquadType, "stug_iii_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "su-76m_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5826, "dmg_isu152", &[m(F::UnitType("isu_152"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Soviet])]),
    fx(5827, "armor_rotrate_isu152", &[m(F::UnitType("isu_152"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::Soviet]), m(F::UnitType("isu_152"), S::Rotation, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(6105, "officer_rotrate_dmg_assault", &[m(F::UnitType("su_76"), S::Rotation, A::Entity, "", Op::Multiply, 1.06, &[Faction::Soviet]), m(F::UnitType("stug"), S::Rotation, A::Entity, "", Op::Multiply, 1.06, &[Faction::Wehrmacht])]),
    fx(6104, "recruit_rotrate_dmg_assault", &[m(F::UnitType("su_76"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Soviet]), m(F::UnitType("stug"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(5825, "gain_vet_build_stug", &[m(F::Player, S::Experience, A::SquadType, "stug_iii_squad_mp", Op::Multiply, 1.05, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "stug_iii_squad_mp", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(18435, "rate_of_fire_stug_e", &[m(F::UnitType("stug"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Wehrmacht])]),
    fx(5824, "arpen_stug", &[m(F::UnitType("stug"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5830, "ability_recharge_su76", &[m(F::Player, S::AbilityRecharge, A::Ability, "su-76_barrage_ability_mp", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(5829, "gain_vet_su76", &[m(F::Player, S::Experience, A::SquadType, "su-76m_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5828, "range_su85", &[m(F::UnitType("su_85"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(6106, "veteran_rotrate_dmg_assault", &[m(F::UnitType("su_76"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet]), m(F::UnitType("su_76"), S::Rotation, A::Entity, "", Op::Multiply, 1.06, &[Faction::Soviet]), m(F::UnitType("stug"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("stug"), S::Rotation, A::Entity, "", Op::Multiply, 1.06, &[Faction::Wehrmacht])]),
    fx(5859, "build_pak40_pak43_zis3", &[m(F::Player, S::BuildTime, A::EntityType, "pak43_88mm_at_gun_mp", Op::Multiply, 0.5, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "pak40_75mm_at_gun_squad_mp", Op::Multiply, 0.5, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "m1942_zis-3_76mm_at_gun_squad_mp", Op::Multiply, 0.5, &[Faction::Soviet])]),
    fx(18439, "reload_m42", &[m(F::UnitType("53k_45mm_atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(6109, "officer_acc_arpen_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(5797, "build_pak40", &[m(F::Player, S::SquadBuildTime, A::SquadType, "pak40_75mm_at_gun_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(5796, "reload_pak40", &[m(F::UnitType("pak40_atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(5799, "build_arpen_pak43", &[m(F::Player, S::BuildTime, A::EntityType, "pak43_88mm_at_gun_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(5798, "gain_vet_pak43", &[m(F::Player, S::Experience, A::SquadType, "pak43_88mm_at_gun_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5918, "recruit_acc_arpen_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(6110, "veteran_acc_arpen_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(5795, "ability_cost_zis3", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "at_76mm_he_barrage_ability_mp", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(5794, "reload_dmg_zis3", &[m(F::UnitType("zis_3_atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Soviet])]),
    fx(450293, "gain_vet_sexton", &[m(F::Player, S::Experience, A::SquadType, "sexton_spg_squad_mp", Op::Multiply, 1.1, &[Faction::British])]),
    fx(450225, "officer_atgun_6lb", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::British])]),
    fx(450226, "recruit_atgun_6lbs", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::British])]),
    fx(450227, "veteran_atgun_6lb", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::British])]),
    fx(450283, "reload_17_pounder", &[m(F::UnitType("brits_17_pounder_atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450515, "he_mortar", &[]),
    fx(450516, "white_phos_mortar", &[]),
    fx(450282, "scatter_3_mortar", &[m(F::UnitType("brits_3inch_mortar"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::British])]),
    fx(450284, "armor_pro_bofors", &[m(F::UnitType("brits_bofors"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450239, "build_avre", &[m(F::Player, S::AbilityRecharge, A::Ability, "churchill_avre", Op::Multiply, 0.5, &[Faction::British])]),
    fx(450246, "armor_pen_churchill", &[m(F::UnitType("brits_churchill_default"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::British])]),
    fx(450240, "movespeed_croc", &[m(F::UnitType("churchill_crocodile"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450222, "officer_hmg_vick", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::British])]),
    fx(450223, "recruit_hmg_vick", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::British])]),
    fx(450224, "veteran_hmg_vick", &[m(F::UnitType("hmgs"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.9, &[Faction::British])]),
    fx(450256, "rifle_commando", &[m(F::SquadType("brits_commandos"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450285, "demo_cost_commando", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "commando_demo_mp", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450205, "officer_infantry_tommy", &[m(F::UnitType("brit_tommy"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::British])]),
    fx(450206, "recruit_infantry_tommy", &[m(F::UnitType("brit_tommy"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::British])]),
    fx(450207, "veteran_infantry_tommy", &[m(F::UnitType("brit_tommy"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::British]), m(F::UnitType("brit_tommy"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::British]), m(F::UnitType("aef_riflemen"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::British]), m(F::UnitType("aef_riflemen"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::British])]),
    fx(450318, "movespeed_medic", &[m(F::UnitType("brit_medic"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450255, "officer_vet_up", &[m(F::Player, S::Experience, A::SquadType, "air_support_officer_squad_mp", Op::Multiply, 1.05, &[Faction::British]), m(F::Player, S::Experience, A::SquadType, "forward_observation_squad_mp", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450290, "build_wire_mine_sappers", &[m(F::Player, S::BuildTime, A::EntityType, "brit_forward_hq_mp", Op::Multiply, 0.9, &[Faction::British]), m(F::Player, S::BuildTime, A::EntityType, "brit_mine_mp", Op::Multiply, 0.9, &[Faction::British]), m(F::Player, S::BuildTime, A::EntityType, "brit_barbed_wire_fence_mp", Op::Multiply, 0.9, &[Faction::British])]),
    fx(450266, "upgrade_cost_hazard", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "sappers_minesweeper_upgrade_mp", Op::Multiply, 0.95, &[Faction::British]), m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "sappers_recovery_minesweeper_upgrade_mp", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450292, "sapper_vet_up", &[m(F::Player, S::Experience, A::SquadType, "sapper_squad_mp", Op::Multiply, 1.05, &[Faction::British]), m(F::Player, S::Experience, A::SquadType, "sapper_squad_demolition_mp", Op::Multiply, 1.05, &[Faction::British]), m(F::Player, S::Experience, A::SquadType, "sapper_squad_recovery_mp", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450261, "ability_recharge_sniper", &[m(F::Player, S::AbilityRecharge, A::Ability, "sniper_boys_anti_tank_critical_shot_mp", Op::Multiply, 0.75, &[Faction::British])]),
    fx(450260, "ability_range_tommy", &[m(F::Player, S::AbilityRange, A::Ability, "tommy_mills_bomb_mp", Op::Multiply, 1.07, &[Faction::British])]),
    fx(450265, "movespeed_aec_car", &[m(F::UnitType("brits_aec"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450267, "ability_cost_aec", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "aec_defensive_smoke", Op::Multiply, 0.94, &[Faction::British])]),
    fx(450247, "gain_vet_comet", &[m(F::Player, S::Experience, A::SquadType, "comet_tank_squad_mp", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450319, "m3_armor", &[m(F::UnitType("brit_m3_halftrack"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450249, "armor_pro_universal", &[m(F::UnitType("brits_universal_carrier"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450250, "upgrade_cost_universal", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "universal_carrier_vickers_k_package_upgrade_mp", Op::Multiply, 0.95, &[Faction::British]), m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "universal_carrier_wasp_package_upgrade_mp", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450294, "movespeed_valentine", &[m(F::UnitType("brits_valentine"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::British])]),
    fx(450238, "centaur_reload_speed", &[m(F::UnitType("brit_centaur"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::British])]),
    fx(450237, "armor_pen_sherman_firefly", &[m(F::UnitType("brit_sherman_firefly"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::British])]),
    fx(450231, "officer_tank_crom", &[m(F::UnitType("brit_cromwell"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::British])]),
    fx(450232, "recruit_tank_crom", &[m(F::UnitType("brit_cromwell"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::British])]),
    fx(450233, "veteran_tank_crom", &[m(F::UnitType("brit_cromwell"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::British])]),
    fx(388298, "howitzer_range", &[m(F::UnitType("artillery"), S::Range, A::Weapon(1), "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(389802, "priest_range", &[m(F::UnitType("m7b1"), S::Range, A::Weapon(1), "", Op::Multiply, 1.06, &[Faction::UsForces]), m(F::Player, S::AbilityRange, A::Ability, "m7b1_priest_105mm_barrage_ability_mp", Op::Multiply, 1.06, &[Faction::UsForces]), m(F::Player, S::AbilityRange, A::Ability, "m7b1_priest_105mm_smoke_barrage_ability_mp", Op::Multiply, 1.06, &[Faction::UsForces]), m(F::Player, S::AbilityRange, A::Ability, "priest_artillery_barrage_creeping_mp", Op::Multiply, 1.06, &[Faction::UsForces])]),
    fx(387933, "57mm_penetration", &[m(F::UnitType("atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::UsForces]), m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::UsForces])]),
    fx(394328, "m2hb_supp", &[m(F::UnitType("m2hb_hmg"), S::Suppression, A::Weapon(1), "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(387931, "echelon_acc_cooldown", &[m(F::UnitType("aef_rear_echelon"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.01, &[Faction::UsForces]), m(F::UnitType("aef_rear_echelon"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::UsForces])]),
    fx(389804, "paratroopers_defense", &[m(F::UnitType("aef_paratroopers"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.97, &[Faction::UsForces])]),
    fx(389803, "greyhound_canister_cost", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "m8_canister_shot", Op::Multiply, 0.94, &[Faction::UsForces])]),
    fx(387932, "m15a1_ap", &[m(F::UnitType("m5_halftrack"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(388296, "m15a1_mobility", &[m(F::UnitType("m5_halftrack"), S::Rotation, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces]), m(F::UnitType("m5_halftrack"), S::Acceleration, A::Entity, "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(388783, "m20_utility_sight_range", &[m(F::UnitType("222_armored_car"), S::Range, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::UsForces]), m(F::UnitType("222_armored_car"), S::Sight, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(394319, "m21_mortar_scatter", &[m(F::UnitType("mortar_halftrack"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(388297, "stuart_mobility", &[m(F::UnitType("aef_m5a1_stuart"), S::Rotation, A::Entity, "", Op::Multiply, 1.04, &[Faction::UsForces]), m(F::UnitType("aef_m5a1_stuart"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(394318, "wc51_acc", &[m(F::UnitType("aef_wc51"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::UsForces])]),
    fx(393781, "m36_ap", &[m(F::UnitType("aef_m36_tank_destroyer"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(388301, "panzerwerfer_range", &[m(F::Player, S::AbilityRange, A::Ability, "panzerwerfer_rocket_barrage_mp", Op::Multiply, 1.05, &[Faction::Wehrmacht])]),
    fx(388299, "stug_mobility", &[m(F::UnitType("stug"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Wehrmacht]), m(F::UnitType("stug"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(389793, "tiger_aiming_sight", &[m(F::UnitType("tiger"), S::TurretTraverse, A::Weapon(1), "", Op::Multiply, 1.05, &[Faction::Wehrmacht]), m(F::UnitType("tiger"), S::Sight, A::Entity, "", Op::Multiply, 1.05, &[Faction::Wehrmacht])]),
    fx(389741, "osttruppen_defense", &[m(F::UnitType("osttruppen"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.97, &[Faction::Wehrmacht])]),
    fx(387938, "panzergrenadiers_evade", &[m(F::UnitType("panzer_grenadier"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(389740, "stormtroopers_acc_speed", &[m(F::UnitType("stormtrooper"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Wehrmacht]), m(F::UnitType("stormtrooper"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.03, &[Faction::Wehrmacht])]),
    fx(388827, "autocannon_221_cost", &[m(F::Player, S::CostFuel, A::EntityType, "armored_car_sdkfz_222_mp", Op::Multiply, 0.97, &[Faction::Wehrmacht]), m(F::Player, S::CostManpower, A::EntityType, "armored_car_sdkfz_222_mp", Op::Multiply, 0.97, &[Faction::Wehrmacht])]),
    fx(387939, "251_halftrack_mobility", &[m(F::UnitType("251_halftrack"), S::Rotation, A::Entity, "", Op::Multiply, 1.02, &[Faction::Wehrmacht]), m(F::UnitType("251_halftrack"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(388300, "grw_34_reload", &[m(F::UnitType("mortar_81mm"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(387937, "grw_34_scatter", &[m(F::UnitType("mortar_81mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Wehrmacht]), m(F::UnitType("mortar_81mm"), S::Scatter, A::Weapon(2), "", Op::Multiply, 0.95, &[Faction::Wehrmacht]), m(F::UnitType("mortar_81mm"), S::Scatter, A::Weapon(3), "", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(388304, "katyusha_ability_range", &[m(F::Player, S::AbilityRange, A::Ability, "kaytusha_rocket_truck_barrage_mp", Op::Multiply, 1.04, &[Faction::Soviet]), m(F::Player, S::AbilityRange, A::Ability, "katushya_creeping_barrage_mp", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(387936, "zis3_rotation", &[m(F::UnitType("zis_3_atgun"), S::Rotation, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(389796, "is2_mobility", &[m(F::UnitType("is_2"), S::Rotation, A::Entity, "", Op::Multiply, 1.04, &[Faction::Soviet]), m(F::UnitType("is_2"), S::Acceleration, A::Entity, "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(389794, "guards_defense_sight", &[m(F::UnitType("guard_troops"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.98, &[Faction::Soviet]), m(F::UnitType("guard_troops"), S::Sight, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(387935, "penal_satchel_range", &[m(F::Player, S::AbilityRange, A::Ability, "satchel_charge_throw_ability_mp", Op::Multiply, 1.06, &[Faction::Soviet]), m(F::Player, S::AbilityRange, A::Ability, "satchel_charge_throw_ability_homing_mp", Op::Multiply, 1.06, &[Faction::Soviet])]),
    fx(387934, "scout_sniper_sight_cooldown", &[m(F::UnitType("sniper_soviet"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet]), m(F::UnitType("sniper_soviet"), S::Sight, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(388789, "t35_mine_price", &[m(F::Player, S::CostMunition, A::EntityType, "soviet_mine_mp", Op::Multiply, 0.94, &[Faction::Soviet])]),
    fx(388302, "scout_car_mobility", &[m(F::UnitType("m3a1"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet]), m(F::UnitType("m3a1"), S::Acceleration, A::Entity, "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(389795, "t34_85_armor", &[m(F::UnitType("t_34_85"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(388303, "pm_41_scatter", &[m(F::UnitType("mortar_82mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("mortar_82mm"), S::Scatter, A::Weapon(2), "", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(388307, "ig18_ability_recharge", &[m(F::Player, S::AbilityRecharge, A::Ability, "le_ig_18_barrage_wg_mp", Op::Multiply, 0.9, &[Faction::Okw]), m(F::Player, S::AbilityRecharge, A::Ability, "le_ig_18_barrage_wg_vet_mp", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(387941, "ig18_reload", &[m(F::UnitType("wg_ig18_inf_support_gun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Okw])]),
    fx(389801, "jagdtiger_ap", &[m(F::UnitType("wg_jagdtiger"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Okw])]),
    fx(389797, "jaeger_accuracy_sight", &[m(F::UnitType("jaeger_light"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Okw]), m(F::UnitType("jaeger_light"), S::Sight, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw])]),
    fx(387940, "obersoldaten_accuracy", &[m(F::UnitType("wg_obersoldaten"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Okw])]),
    fx(394349, "flak_halftrack_turret", &[m(F::UnitType("wg_flak_halftrack"), S::TurretTraverse, A::Weapon(1), "", Op::Multiply, 1.06, &[Faction::Okw])]),
    fx(388788, "infrared_search_speed", &[m(F::UnitType("infrared"), S::TurretTraverse, A::Weapon(1), "", Op::Multiply, 1.08, &[Faction::Okw])]),
    fx(388305, "kuebelwagen_mobility", &[m(F::UnitType("kubelwagen"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.04, &[Faction::Okw]), m(F::UnitType("kubelwagen"), S::Acceleration, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(394344, "panzerii_reload", &[m(F::UnitType("panzer_ii_luchs"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Okw])]),
    fx(387942, "puma_reload", &[m(F::UnitType("puma"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Okw])]),
    fx(389800, "ostwind_armor", &[m(F::UnitType("ostwind"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw])]),
    fx(388306, "jagdpanzer_mobility", &[m(F::UnitType("jagdpanzer"), S::Rotation, A::Entity, "", Op::Multiply, 1.04, &[Faction::Okw]), m(F::UnitType("jagdpanzer"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw])]),
    fx(396513, "hmc_barrage_recharge", &[m(F::Player, S::AbilityRecharge, A::Ability, "m8a1_hmc_75mm_barrage_ability_mp", Op::Multiply, 0.75, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "m8a1_hmc_smoke_barrage_mp", Op::Multiply, 0.75, &[Faction::UsForces])]),
    fx(396514, "riflemen_vet", &[m(F::UnitType("aef_riflemen"), S::Experience, A::Squad, "", Op::Multiply, 1.1, &[Faction::UsForces])]),
    fx(396515, "ambulance_cost", &[m(F::Player, S::CostFuel, A::EntityType, "dodge_wc51_ambulance_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::CostManpower, A::EntityType, "dodge_wc51_ambulance_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(396516, "greyhound_ap", &[m(F::UnitType("greyhound"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(396518, "m10_destroyer_reload", &[m(F::UnitType("aef_m10_tank_destroyer"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::UsForces])]),
    fx(396517, "sherman_e8_mobility", &[m(F::UnitType("aef_sherman_easy8"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces]), m(F::UnitType("aef_sherman_easy8"), S::Acceleration, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(396533, "brummbar_reload", &[m(F::UnitType("brummbar"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Wehrmacht]), m(F::UnitType("brummbar"), S::Reload, A::Weapon(2), "", Op::Multiply, 0.97, &[Faction::Wehrmacht])]),
    fx(396532, "stug_e_armor", &[m(F::UnitType("stug_III_E"), S::Armor, A::Entity, "", Op::Add, 1.03, &[Faction::Wehrmacht])]),
    fx(396535, "artillery_officer_aura", &[m(F::Unsupported, S::AbilityRange, A::Ability, "assault_officer_victor_target", Op::Multiply, 1.08, &[Faction::Wehrmacht])]),
    fx(396536, "pioneer_defense", &[m(F::UnitType("pioneer"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(396534, "mortar_halftrack_reload", &[m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(2), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(3), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(4), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(5), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("mortar_halftrack"), S::Reload, A::Weapon(6), "", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(396531, "ostwind_vet", &[m(F::UnitType("ostwind"), S::Experience, A::Squad, "", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(396519, "su76_reload", &[m(F::UnitType("su_76"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(396520, "su85_penetration", &[m(F::UnitType("su_85"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(396523, "kv1_defense", &[m(F::UnitType("kv_1"), S::Armor, A::Entity, "", Op::Add, 1.04, &[Faction::Soviet])]),
    fx(396524, "kv8_speed_rotation", &[m(F::UnitType("kv_8"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet]), m(F::UnitType("kv_8"), S::Acceleration, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(396521, "maxim_suppression", &[m(F::UnitType("maxim_hmg"), S::Suppression, A::Weapon(1), "", Op::Multiply, 1.01, &[Faction::Soviet])]),
    fx(396522, "hm38_scatter", &[m(F::UnitType("mortar_120mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("mortar_120mm"), S::Scatter, A::Weapon(2), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("mortar_120mm"), S::Scatter, A::Weapon(3), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("mortar_120mm"), S::Scatter, A::Weapon(4), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("mortar_120mm"), S::Scatter, A::Weapon(5), "", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(396530, "raketenwerfer_reload", &[m(F::UnitType("wg_raketenwerfer"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Okw])]),
    fx(396525, "mg34_acc", &[m(F::UnitType("wg_mg34_hmg"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Okw])]),
    fx(396527, "panzerfus_cooldown", &[m(F::UnitType("panzerfusiliers"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Okw])]),
    fx(396526, "sturmoffizier_aura", &[m(F::Unsupported, S::Aura, A::Entity, "", Op::Multiply, 1.0, &[Faction::Okw])]),
    fx(396528, "sturmpioneer_medikit_cost", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "assault_pioneer_drop_medpack_ability_mp", Op::Multiply, 0.93, &[Faction::Okw])]),
    fx(396529, "panther_speed_accel", &[m(F::UnitType("panther"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw]), m(F::UnitType("panther"), S::Acceleration, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(5849, "build_tiger_is2_elefant", &[m(F::Player, S::AbilityRecharge, A::Ability, "tiger_tank", Op::Multiply, 0.75, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRecharge, A::Ability, "elefant_unlock", Op::Multiply, 0.75, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRecharge, A::Ability, "cmd_is2_heavy_tank", Op::Multiply, 0.75, &[Faction::Soviet])]),
    fx(5772, "arpen_elefant", &[m(F::UnitType("elefant"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(5773, "rotrate_elefant", &[m(F::UnitType("elefant"), S::Rotation, A::Entity, "", Op::Multiply, 1.11, &[Faction::Wehrmacht])]),
    fx(5774, "gain_vet_elefant", &[m(F::Player, S::Experience, A::SquadType, "elefant_tank_destroyer_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5762, "gain_vet_is2", &[m(F::Player, S::Experience, A::SquadType, "is-2_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5763, "dmg_is2", &[m(F::UnitType("is_2"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.96, &[Faction::Soviet])]),
    fx(5764, "reload_speed_is2", &[m(F::UnitType("is_2"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(18437, "kv1_armor", &[m(F::UnitType("kv_1"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(18441, "kv2_reload", &[m(F::UnitType("Kv-2"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(5771, "dmg_gainvet_kv8", &[m(F::Player, S::Experience, A::SquadType, "kv-8_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(18449, "tiger_ace_sight", &[m(F::UnitType("tiger_ace"), S::Sight, A::Entity, "", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5765, "gain_vet_tiger", &[m(F::Player, S::Experience, A::SquadType, "tiger_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5766, "arpen_tiger", &[m(F::UnitType("tiger"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5767, "heath_tiger", &[m(F::UnitType("tiger"), S::Armor, A::Entity, "", Op::Multiply, 1.02, &[Faction::Wehrmacht])]),
    fx(5861, "build_maxim_mg42", &[m(F::Player, S::SquadBuildTime, A::SquadType, "m1910_maxim_heavy_machine_gun_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "mg42_heavy_machine_gun_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(18458, "penetration_dshk", &[m(F::SquadType("DSHK"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5843, "suppress_hmgs", &[m(F::Player, S::Experience, A::SquadType, "mg42_heavy_machine_gun_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht]), m(F::Player, S::Experience, A::SquadType, "m1910_maxim_heavy_machine_gun_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5844, "arpen_hmgs", &[m(F::UnitType("hmgs"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(5834, "range_rof_maxim", &[m(F::UnitType("maxim_hmg"), S::BurstRateOfFire, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5833, "suppress_maxim", &[m(F::Player, S::Experience, A::SquadType, "m1910_maxim_heavy_machine_gun_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5842, "health_accuracy_maxim", &[m(F::SquadType("maxim_hmg"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet])]),
    fx(5831, "ability_cost_mg42", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "mg42_phosphorus_rounds_mp", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(5832, "dmg_accuracy_mg42", &[m(F::UnitType("mg42_hmg"), S::BurstRateOfFire, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5841, "health_mg42", &[m(F::SquadType("mg42_hmg"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(6102, "officer_acc_dmg_hmg", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(5916, "recruit_acc_dmg_hmg", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(6103, "veteran_acc_dmg_hmg", &[m(F::UnitType("hmgs"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.9, &[Faction::Soviet, Faction::Wehrmacht])]),
    fx(18371, "accuracy_assault_grenadier", &[m(F::UnitType("assault_grenadier"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Wehrmacht])]),
    fx(5863, "build_conscripts_grens_pzgrens", &[m(F::Player, S::SquadBuildTime, A::SquadType, "grenadier_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "panzer_grenadier_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "conscript_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5864, "build_shock_guard_penal", &[m(F::Player, S::AbilityRecharge, A::Ability, "cmd_guard_troops", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::AbilityRecharge, A::Ability, "cmd_shock_troops", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "penal_battalion_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5813, "ability_range_conscripts", &[m(F::Player, S::AbilityRange, A::Ability, "conscript_molotov_cocktail_mp", Op::Multiply, 1.07, &[Faction::Soviet]), m(F::Player, S::AbilityRange, A::Ability, "conscript_molotov_cocktail_vet_mp", Op::Multiply, 1.07, &[Faction::Soviet])]),
    fx(5812, "dmg_conscripts", &[m(F::UnitType("conscripts"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(5909, "build_wirefield_sovmine_engineer", &[m(F::Player, S::BuildTime, A::EntityType, "aef_barbed_wire_fence_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::BuildTime, A::EntityType, "soviet_mine_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5908, "dmg_engineer", &[m(F::UnitType("engineer"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(5907, "armor_gersniper", &[m(F::UnitType("sniper_german"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5810, "ability_cost_grenadiers", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "grenadier_panzerfaust_mp", Op::Multiply, 0.96, &[Faction::Wehrmacht])]),
    fx(5811, "dmg_grenadiers", &[m(F::UnitType("grenadiers"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5816, "arpen_guards", &[m(F::UnitType("guard_troops"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Soviet])]),
    fx(5817, "health_guards", &[m(F::UnitType("guard_troops"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(18442, "", &[]),
    fx(6100, "officer_acc_health_infantry", &[m(F::UnitType("grenadiers"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Wehrmacht]), m(F::UnitType("conscripts"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(18436, "dispatch_time", &[m(F::Player, S::AbilityRecharge, A::Ability, "ostruppen", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(18443, "dispatch_time_partisans", &[m(F::Player, S::AbilityRecharge, A::Ability, "partisans_commander_anti_infantry", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::AbilityRecharge, A::Ability, "partisans_commander_anti_vehicle", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(18444, "accuracy_partisans", &[m(F::UnitType("partisan"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5820, "ability_cost_penal", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "satchel_charge_throw_ability_mp", Op::Multiply, 0.97, &[Faction::Soviet]), m(F::Player, S::AbilityMunitionCost, A::Ability, "satchel_charge_throw_ability_homing_mp", Op::Multiply, 0.97, &[Faction::Soviet])]),
    fx(5821, "health_dmg_penal", &[m(F::UnitType("penal_battalion"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5910, "bunker_hp_armor_pioneer", &[m(F::Player, S::BuildTime, A::EntityType, "bunker_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(5911, "ability_cost_pioneer", &[m(F::Player, S::CostMunition, A::EntityType, "teller_mine_mp", Op::Multiply, 0.94, &[Faction::Wehrmacht]), m(F::Player, S::CostMunition, A::EntityType, "mine_field_mp", Op::Multiply, 0.94, &[Faction::Wehrmacht])]),
    fx(5815, "accuracy_pzgrenadiers", &[m(F::UnitType("panzer_grenadier"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Wehrmacht])]),
    fx(5814, "gain_vet_pzgrenadiers", &[m(F::Player, S::Experience, A::SquadType, "panzer_grenadier_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5913, "recruit_acc_health_infantry", &[m(F::UnitType("grenadiers"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Wehrmacht]), m(F::UnitType("conscripts"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5818, "dmg_reduc_shock", &[m(F::UnitType("shock_troops"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5819, "suppression_reduce_shock", &[m(F::Player, S::ReceivedSuppression, A::SquadType, "shock_troops_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5906, "reload_speed_sovsniper", &[m(F::UnitType("sniper_soviet"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(6101, "veteran_acc_health_infantry", &[m(F::UnitType("grenadiers"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("grenadiers"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("conscripts"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet]), m(F::UnitType("conscripts"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet])]),
    fx(5786, "accuracy_222", &[m(F::SquadType("222_armored_car"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5787, "range_222", &[m(F::SquadType("222_armored_car"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Wehrmacht])]),
    fx(18423, "armor_250_halftracks", &[m(F::UnitType("mechanized_250"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Wehrmacht])]),
    fx(5905, "ability_recharge_250mortarht", &[m(F::Player, S::AbilityRecharge, A::Ability, "halftrack_mortar_barrage_mp", Op::Multiply, 0.75, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRecharge, A::Ability, "halftrack_smoke_barrage_mp", Op::Multiply, 0.75, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRecharge, A::Ability, "halftrack_incendiary_mortar_barrage_mp", Op::Multiply, 0.75, &[Faction::Wehrmacht])]),
    fx(5788, "upgrade_cost_251", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5854, "build_m5_251", &[m(F::Player, S::SquadBuildTime, A::SquadType, "m5_halftrack_squad_mp", Op::Multiply, 0.75, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "sdkfz_251_halftrack_squad_mp", Op::Multiply, 0.75, &[Faction::Wehrmacht])]),
    fx(5853, "build_t70_222_m3a1", &[m(F::Player, S::SquadBuildTime, A::SquadType, "scoutcar_sdkfz222_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "m3a1_scout_car_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "t-70m_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5791, "armor_m3a1", &[m(F::UnitType("m3a1"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(5792, "gain_vet_m3a1", &[m(F::Player, S::Experience, A::SquadType, "m3a1_scout_car_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5789, "accuracy_m5", &[m(F::UnitType("m5_halftrack"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5790, "ability_cost_build_m5", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "m5_halftrack_72k_aa_gun_package_mp", Op::Multiply, 0.97, &[Faction::Soviet]), m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "usf_m5_halftrack_72k_aa_gun_package_mp", Op::Multiply, 0.97, &[Faction::Soviet]), m(F::Player, S::UpgradeTime, A::Upgrade, "m5_halftrack_72k_aa_gun_package_mp", Op::Multiply, 0.95, &[Faction::Soviet])]),
    fx(6107, "officer_health_movespeed_halftrack", &[m(F::UnitType("m5_halftrack"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.06, &[Faction::Soviet]), m(F::UnitType("251_halftrack"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.06, &[Faction::Wehrmacht])]),
    fx(5914, "recruit_health_movespeed_halftrack", &[m(F::UnitType("m5_halftrack"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet]), m(F::UnitType("251_halftrack"), S::MaxHealth, A::Entity, "", Op::Multiply, 1.02, &[Faction::Wehrmacht])]),
    fx(5785, "armor_t70", &[m(F::UnitType("t_70"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet])]),
    fx(5784, "dmg_t70", &[m(F::UnitType("t_70"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(6108, "veteran_health_movespeed_halftrack", &[m(F::UnitType("m5_halftrack"), S::Rotation, A::Entity, "", Op::Multiply, 1.05, &[Faction::Soviet]), m(F::UnitType("251_halftrack"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.06, &[Faction::Wehrmacht])]),
    fx(5851, "build_panther_t3485", &[m(F::Player, S::SquadBuildTime, A::SquadType, "panther_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "t_34_85_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "t_34_85_advanced_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5852, "build_t3476_panzeriv_ostwind", &[m(F::Player, S::SquadBuildTime, A::SquadType, "t_34_76_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "panzer_iv_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "ostwind_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(6111, "officer_acc_armor_tank", &[m(F::UnitType("panzer"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::Wehrmacht]), m(F::UnitType("t_34_76"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5782, "suppress_ostwind", &[m(F::UnitType("ostwind"), S::Suppression, A::Weapon(2), "", Op::Add, 7e-05, &[Faction::Wehrmacht])]),
    fx(5783, "accuracy_ostwind", &[m(F::UnitType("ostwind"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5903, "movespeed_panther", &[m(F::UnitType("panther"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Wehrmacht])]),
    fx(5775, "armor_dmg_panther", &[m(F::UnitType("panther"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Wehrmacht])]),
    fx(5904, "armor_gain_vet_panther", &[m(F::Player, S::Experience, A::SquadType, "panther_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5781, "build_panzeriv", &[m(F::Player, S::SquadBuildTime, A::SquadType, "panzer_iv_squad_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "panzer_iv_ausf_j_ostheer_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(5780, "gain_vet_panzeriv", &[m(F::Player, S::Experience, A::SquadType, "panzer_iv_squad_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5779, "dmg_panzeriv", &[m(F::UnitType("panzer"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5915, "recruit_acc_armor_tank", &[m(F::UnitType("panzer"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Wehrmacht]), m(F::UnitType("t_34_76"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(5777, "ability_recharge_t3476", &[m(F::Player, S::AbilityRange, A::Ability, "t-34_ramming_ability_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5778, "dmg_t3476", &[m(F::UnitType("t_34_76"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5776, "gain_vet_t3485", &[m(F::Player, S::Experience, A::SquadType, "t_34_85_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet]), m(F::Player, S::Experience, A::SquadType, "t_34_85_advanced_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(6112, "veteran_acc_armor_tank", &[m(F::UnitType("t_34_76"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Soviet]), m(F::UnitType("panzer"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5839, "build_reload_120mm", &[m(F::Player, S::AbilityRecharge, A::Ability, "cmd_120mm_mortar_crew", Op::Multiply, 0.5, &[Faction::Soviet])]),
    fx(5847, "dmg_120mm", &[m(F::Player, S::Experience, A::SquadType, "hm-120_38_mortar_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5838, "dmg_81mm", &[m(F::Player, S::AbilityRecharge, A::Ability, "mortar_team_mortar_barrage_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRecharge, A::Ability, "mortar_team_smoke_barrage_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht])]),
    fx(5837, "health_sight_81mm", &[m(F::Player, S::Experience, A::SquadType, "mortar_team_81mm_mp", Op::Multiply, 1.1, &[Faction::Wehrmacht])]),
    fx(5846, "health_range_81mm", &[m(F::SquadType("81mm_german_mortar"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Wehrmacht])]),
    fx(5835, "ability_recharge_82mm", &[m(F::Player, S::AbilityRecharge, A::Ability, "sync_mortar_barrage_mp", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::AbilityRecharge, A::Ability, "smoke_sync_mortar_barrage_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(5836, "arpen_82mm", &[m(F::UnitType("mortar_82mm"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Soviet])]),
    fx(5845, "gain_vet_82mm", &[m(F::Player, S::Experience, A::SquadType, "pm-82_41_mortar_squad_mp", Op::Multiply, 1.1, &[Faction::Soviet])]),
    fx(5862, "build_81mm_82mm_120mm", &[m(F::Player, S::AbilityRecharge, A::Ability, "cmd_120mm_mortar_crew", Op::Multiply, 0.9, &[Faction::Soviet]), m(F::Player, S::SquadBuildTime, A::SquadType, "mortar_team_81mm_mp", Op::Multiply, 0.9, &[Faction::Wehrmacht]), m(F::Player, S::SquadBuildTime, A::SquadType, "pm-82_41_mortar_squad_mp", Op::Multiply, 0.9, &[Faction::Soviet])]),
    fx(6113, "officer_arpen_dmg_mortar", &[m(F::UnitType("mortar_82mm"), S::Penetration, A::Weapon(2), "", Op::Multiply, 1.04, &[Faction::Soviet]), m(F::UnitType("mortar_81mm"), S::Penetration, A::Weapon(2), "", Op::Multiply, 1.04, &[Faction::Wehrmacht])]),
    fx(5917, "recruit_arpen_dmg_mortar", &[m(F::UnitType("mortar_82mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Soviet]), m(F::UnitType("mortar_81mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Wehrmacht])]),
    fx(6114, "veteran_arpen_dmg_mortar", &[m(F::UnitType("mortar_82mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Soviet]), m(F::UnitType("mortar_81mm"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Wehrmacht])]),
    fx(388389, "m1_57mm_ap_reload", &[m(F::SquadType("at_gun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::UsForces]), m(F::SquadType("at_gun"), S::Rotation, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(388393, "m36_sight_speed", &[m(F::UnitType("aef_m36_tank_destroyer"), S::Sight, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces]), m(F::UnitType("aef_m36_tank_destroyer"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(388394, "riflemen_bazooka_ap", &[m(F::Player, S::Penetration, A::WeaponType, "m9_bazooka_mp", Op::Multiply, 1.02, &[Faction::UsForces])]),
    fx(388397, "grenadiers_panzerfaust_range", &[m(F::Player, S::AbilityRange, A::Ability, "grenadier_panzerfaust_mp", Op::Multiply, 1.07, &[Faction::Wehrmacht]), m(F::Player, S::AbilityRange, A::Ability, "osttruppen_panzerfaust_mp", Op::Multiply, 1.07, &[Faction::Wehrmacht])]),
    fx(388396, "pak40_ap_received_acc", &[m(F::UnitType("pak40_atgun"), S::ReceivedAccuracy, A::Entity, "", Op::Multiply, 0.98, &[Faction::Wehrmacht]), m(F::UnitType("pak40_atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Wehrmacht])]),
    fx(388395, "stug_ap_armor", &[m(F::UnitType("stug"), S::Armor, A::Entity, "", Op::Multiply, 1.02, &[Faction::Wehrmacht]), m(F::UnitType("stug"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Wehrmacht])]),
    fx(388400, "conscript_at_grenade_range", &[m(F::Player, S::AbilityRange, A::Ability, "conscript_anti_tank_grenade_assault_mp", Op::Multiply, 1.07, &[Faction::Soviet])]),
    fx(388399, "su85_armor_speed", &[m(F::UnitType("su_85"), S::Armor, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet]), m(F::UnitType("su_85"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet])]),
    fx(388398, "zis3_ap_rotation", &[m(F::UnitType("zis_3_atgun"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Soviet]), m(F::UnitType("zis_3_atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Soviet])]),
    fx(388402, "jagdpanzer_reload_rotation", &[m(F::UnitType("jagdpanzer"), S::Reload, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Okw]), m(F::UnitType("jagdpanzer"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw])]),
    fx(388401, "raketenwerfer_ap_rotation", &[m(F::UnitType("wg_raketenwerfer"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw]), m(F::UnitType("wg_raketenwerfer"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Okw])]),
    fx(388403, "volksgrenadier_panzerschreck_ap", &[m(F::UnitType("volksgrenadiers"), S::Penetration, A::WeaponType, "panzerschreck_atw_mp", Op::Multiply, 1.02, &[Faction::Okw])]),
    fx(261306, "scatter_hmc", &[m(F::UnitType("aef_m8a1_hmc"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::UsForces])]),
    fx(274720, "scatter_ig18", &[m(F::UnitType("wg_ig18_inf_support_gun"), S::Scatter, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Okw])]),
    fx(259869, "ability_recharge_pack", &[m(F::Player, S::AbilityRecharge, A::Ability, "pack_howitzer_75mm_barrage_ability_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "pack_howitzer_75mm_barrage_ability_vet3_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "pack_howitzer_white_phosphorous_barrage_ability_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::AbilityRecharge, A::Ability, "pack_howitzer_75mm_barrage_ability_heat_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(259861, "ability_recharge_walk_stuka", &[m(F::Player, S::AbilityRecharge, A::Ability, "walking_stuka_rocket_barrage_creeping_mp", Op::Multiply, 0.95, &[Faction::Okw]), m(F::Player, S::AbilityRecharge, A::Ability, "walking_stuka_rocket_barrage_napalm_mp", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(259809, "gain_vet_priest", &[m(F::Player, S::Experience, A::SquadType, "m7b1_priest_squad_mp", Op::Multiply, 1.1, &[Faction::UsForces])]),
    fx(259228, "officer_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Okw, Faction::UsForces])]),
    fx(259229, "recruit_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Okw, Faction::UsForces])]),
    fx(259230, "veteran_atgun", &[m(F::UnitType("atgun"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Okw, Faction::UsForces])]),
    fx(348146, "reload_wg_pak43", &[m(F::UnitType("pak43_atgun"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(260824, "movespeed_command_panther", &[m(F::UnitType("panther_command_tank"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(260767, "build_jagdtiger", &[m(F::Player, S::AbilityRecharge, A::Ability, "jagdtiger", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(259746, "gain_vet_king_tiger", &[m(F::Player, S::Experience, A::SquadType, "king_tiger_squad_mp", Op::Multiply, 1.1, &[Faction::Okw])]),
    fx(261278, "sturmtiger_reload_speed", &[m(F::Player, S::AbilityDuration, A::Ability, "sturmtiger_380mm_rocket_reload", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(259251, "officer_hmg", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Okw, Faction::UsForces])]),
    fx(259252, "recruit_hmg", &[m(F::UnitType("hmgs"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.02, &[Faction::Okw, Faction::UsForces])]),
    fx(259253, "veteran_hmg", &[m(F::UnitType("hmgs"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.9, &[Faction::Okw, Faction::UsForces])]),
    fx(274502, "upgrade_cost_flamethrower", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "assault_engineer_flamethrower", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(259628, "cap_vet_up", &[m(F::Player, S::Experience, A::SquadType, "captain_squad_mp", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(274590, "ability_cost_fallschirmjaeger", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "fallschirmjaeger_greande", Op::Multiply, 0.95, &[Faction::Okw]), m(F::Player, S::AbilityMunitionCost, A::Ability, "fallschirmjaeger_panzerfaust", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(259098, "officer_infantry", &[m(F::UnitType("volksgrenadiers"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::Okw]), m(F::UnitType("aef_riflemen"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.97, &[Faction::UsForces])]),
    fx(259078, "recruit_infantry", &[m(F::UnitType("volksgrenadiers"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::Okw]), m(F::UnitType("aef_riflemen"), S::Accuracy, A::Weapon(1), "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(259099, "veteran_infantry", &[m(F::UnitType("volksgrenadiers"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Okw]), m(F::UnitType("volksgrenadiers"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::Okw]), m(F::UnitType("aef_riflemen"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::UsForces]), m(F::UnitType("aef_riflemen"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.98, &[Faction::UsForces])]),
    fx(259623, "ability_range_lt", &[m(F::Player, S::AbilityRange, A::Ability, "mk2_fragmentation_grenade_mp", Op::Multiply, 1.07, &[Faction::UsForces])]),
    fx(274587, "ability_cost_major", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "major_artillery", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(260768, "build_panzerfusiliers", &[m(F::Player, S::SquadBuildTime, A::SquadType, "panzerfusilier_squad_mp", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(274563, "upgrade_cost_all", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "paratrooper_thompson_sub_machine_gun_upgrade_mp", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "paratrooper_m1919a6_lmg_mp", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(260215, "rifle_pathfinders", &[m(F::SquadType("aef_pathfinders"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(260923, "", &[]),
    fx(260918, "build_wirefield_sovmine_sturmpioneer", &[m(F::Player, S::BuildTime, A::EntityType, "tank_trap__construction__", Op::Multiply, 0.9, &[Faction::Okw]), m(F::Player, S::BuildTime, A::EntityType, "schu_mine_42_mp", Op::Multiply, 0.9, &[Faction::Okw]), m(F::Player, S::BuildTime, A::EntityType, "slit_trench_german_mp", Op::Multiply, 0.9, &[Faction::Okw]), m(F::Player, S::BuildTime, A::EntityType, "reinforced_barbed_wire_fence_mp", Op::Multiply, 0.9, &[Faction::Okw]), m(F::Player, S::BuildTime, A::EntityType, "flak_emplacement", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(259631, "suppression_reduce_terror", &[m(F::Player, S::ReceivedSuppression, A::SquadType, "terror_officer_squad_mp", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(274749, "ability_cost_volks", &[m(F::Player, S::UpgradeMunitionCost, A::Upgrade, "assault_pioneer_combat_upgrade", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(274748, "suppression_reduce_volks", &[m(F::Player, S::ReceivedSuppression, A::SquadType, "volksgrenadier_squad_mp", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(260218, "rifle_waffen", &[m(F::SquadType("wg_obersodaten"), S::Cooldown, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(274726, "build_251_infrared_halftrack", &[m(F::Player, S::SquadBuildTime, A::SquadType, "sdkfz_251_20_ir_searchlight_halftrack_squad_mp", Op::Multiply, 0.25, &[Faction::Okw])]),
    fx(260224, "movespeed_ambulance", &[m(F::UnitType("usf_ambulance"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(260244, "armor_pro_flak_halftrack", &[m(F::UnitType("wg_flak_halftrack"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(274584, "ability_recharge_greyhound", &[m(F::Player, S::AbilityRecharge, A::Ability, "m8_canister_shot", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(260227, "movespeed_kubelwagen", &[m(F::UnitType("kubelwagen"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(261290, "build_m15_aa_halftrack", &[m(F::Player, S::SquadBuildTime, A::SquadType, "m15a1_aa_halftrack_squad_mp", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(274560, "ability_cost_m20", &[m(F::Player, S::AbilityMunitionCost, A::Ability, "m8_lay_heavy_mine", Op::Multiply, 0.94, &[Faction::UsForces])]),
    fx(260742, "build_m21_m_halftrack", &[m(F::Player, S::AbilityRecharge, A::Ability, "m21_mortar_halftrack_dispatch", Op::Multiply, 0.9, &[Faction::UsForces])]),
    fx(348140, "build_m3_halftrack", &[m(F::Player, S::SquadBuildTime, A::SquadType, "m3_halftrack_assault_mp", Op::Multiply, 0.5, &[Faction::UsForces])]),
    fx(260789, "armor_pro_panzer_ii", &[m(F::UnitType("panzer_ii_luchs"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(260911, "armor_pen_puma", &[m(F::UnitType("puma"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::Okw])]),
    fx(260238, "armor_pro_stuart", &[m(F::UnitType("aef_m5a1_stuart"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(274744, "movespeed_sws_halftrack", &[m(F::UnitType("sws_truck"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(348137, "movespeed_wc51", &[m(F::UnitType("aef_wc51"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::UsForces])]),
    fx(260730, "build_sherman_bull", &[m(F::Player, S::AbilityRecharge, A::Ability, "sherman_bulldozer_dispatch", Op::Multiply, 0.5, &[Faction::UsForces])]),
    fx(261287, "build_jagdpanzer_iv", &[m(F::Player, S::SquadBuildTime, A::SquadType, "jagdpanzer_tank_destroyer_squad_mp", Op::Multiply, 0.9, &[Faction::Okw])]),
    fx(260907, "armor_pen_m10", &[m(F::UnitType("aef_m10_tank_destroyer"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(261275, "m36_reload_speed", &[m(F::UnitType("aef_m36_tank_destroyer"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::UsForces])]),
    fx(260910, "armor_pen_sherman_easy8", &[m(F::UnitType("aef_sherman_easy8"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(259272, "officer_tank", &[m(F::UnitType("panther"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::Okw]), m(F::UnitType("aef_m4a3_sherman"), S::Armor, A::Entity, "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(259273, "recruit_tank", &[m(F::UnitType("panther"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::Okw]), m(F::UnitType("aef_m4a3_sherman"), S::Rotation, A::Entity, "", Op::Multiply, 1.03, &[Faction::UsForces])]),
    fx(259274, "veteran_tank", &[m(F::UnitType("aef_m4a3_sherman"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::UsForces]), m(F::UnitType("panther"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(348143, "wg_ostwind_reload_speed", &[m(F::UnitType("ostwind"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.95, &[Faction::Okw])]),
    fx(348149, "armor_vet_panzeriv", &[m(F::UnitType("wg_panzeriv"), S::Armor, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(450405, "gain_vet_land_matt", &[m(F::Player, S::Experience, A::SquadType, "brit_land_mattress_launcher_squad_mp", Op::Multiply, 1.1, &[Faction::British])]),
    fx(450409, "armor_pen_pershing", &[m(F::UnitType("m26_pershing"), S::Penetration, A::Weapon(1), "", Op::Multiply, 1.04, &[Faction::UsForces])]),
    fx(450528, "movespeed_goliath", &[m(F::UnitType("german_goliath"), S::MaxSpeed, A::Entity, "", Op::Multiply, 1.05, &[Faction::Okw])]),
    fx(450529, "scatter_calliope", &[m(F::UnitType("sherman_calliope"), S::Scatter, A::Weapon(2), "", Op::Multiply, 0.97, &[Faction::UsForces])]),
    fx(450408, "hetzer_reload_speed", &[m(F::UnitType("hetzer"), S::Reload, A::Weapon(1), "", Op::Multiply, 0.5, &[Faction::Okw])]),
];

// @generated from each sim unit's retail `sbps` (`squad_type_ext.squad_type_list`) and its
// weapon entity (the first loadout entity typed `team_weapon`, else the first):
// `type_ext.unit_type_list` and `combat_ext.hardpoints`.
#[rustfmt::skip]
pub static RETAIL_UNIT_IDENTITIES: &[RetailUnitIdentity] = &[
    u("combat_engineer_squad_mp", "combat_engineer_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["combat_engineer", "infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["builder", "engineer", "infantry", "infantry_rifle", "mp_unit", "soviet_infantry", "tank_awareness"]),
    u("conscript_squad_mp", "conscript_soldier_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["conscripts", "infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["conscripts", "infantry", "infantry_rifle", "mp_unit", "soldier", "soviet_infantry", "tank_awareness"]),
    u("m1910_maxim_heavy_machine_gun_squad_mp", "m1910_maxim_heavy_machine_gun_mp", Faction::Soviet, UnitBody::TeamWeapon, false, Some(1), &[], None, &["hmg", "infantry", "maxim_hmg", "rapid_conscription", "soviet_team_weapons", "team_weapon"], &["hmg_soviet", "hmgs", "maxim_hmg", "mp_unit", "salvageable_object", "team_weapon"]),
    u("t_34_76_squad_mp", "t_34_76_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["armour", "heavy_vehicle", "medium_tank", "salvageable_object", "soviet_vehicles", "t_34", "t_34_76", "tank_awareness", "vehicle"]),
    u("m1942_zis-3_76mm_at_gun_squad_mp", "m1942_76mm_divisional_gun_zis-3_mp", Faction::Soviet, UnitBody::TeamWeapon, false, Some(1), &[2], Some("at_76mm_he_barrage_ability_mp"), &["at_gun", "soviet_team_weapons", "team_weapon", "zis-3_at_gun"], &["atgun", "mp_unit", "salvageable_object", "team_weapon", "zis_3_atgun"]),
    u("guards_troops_mp", "guard_troops_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["guard_troops", "infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["guard_troops", "infantry", "infantry_elite", "infantry_rifle", "mp_unit", "soldier", "soviet_infantry", "tank_awareness"]),
    u("shock_troops_mp", "shock_troops_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "rapid_conscription", "shock_troops", "tank_detection"], &["infantry", "infantry_elite", "infantry_rifle", "mp_unit", "shock_troops", "soldier", "soviet_infantry", "tank_awareness"]),
    u("hm-120_38_mortar_squad_mp", "hm-120_38_mortar_mp", Faction::Soviet, UnitBody::TeamWeapon, true, Some(1), &[2], Some("sync_mortar_barrage_120mm_mp"), &["120mm_soviet_mortar", "infantry", "mortar", "rapid_conscription", "soviet_team_weapons", "team_weapon"], &["mortar_120mm", "mortars", "mp_unit", "salvageable_object", "soviet_mortar", "team_weapon"]),
    u("t_34_85_squad_mp", "t_34_85_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "t3485", "vehicle"], &["heavy_vehicle", "medium_tank", "salvageable_object", "soviet_vehicles", "t_34", "t_34_85", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("kv-8_mp", "kv-8_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "kv-8", "vehicle"], &["armour", "heavy_tank", "heavy_vehicle", "kv_8", "salvageable_object", "soviet_vehicles", "tank_awareness_ally", "vehicle"]),
    u("kv-1_commander_mp", "kv-1_commander_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "kv-1", "vehicle"], &["armour", "heavy_tank", "heavy_vehicle", "kv_1", "salvageable_object", "soviet_vehicles", "tank_awareness_ally", "vehicle"]),
    u("is-2_mp", "is-2_heavy_tank_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "is-2", "vehicle"], &["armour", "heavy_tank", "heavy_vehicle", "is_2", "salvageable_object", "soviet_vehicles", "tank_awareness", "vehicle"]),
    u("penal_battalion_mp", "penal_battalion_troops_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "penal_battalion", "rapid_conscription", "tank_detection"], &["attrition_infantry", "infantry", "infantry_rifle", "mp_unit", "penal_battalion", "soviet_infantry", "tank_awareness"]),
    u("sniper_team_mp", "sniper_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "rapid_conscription", "sniper_soviet"], &["attrition_sniper", "infantry", "mp_unit", "sniper_soviet", "snipers", "soviet_infantry"]),
    u("m3a1_scout_car_squad_mp", "m3a1_scout_car_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["light_vehicle", "m3a1_scout_car", "vehicle"], &["light_vehicle", "m3a1", "salvageable_object", "soviet_vehicles", "tank_awareness_ally", "vehicle", "vehicle_garrison_type", "vehicle_self_propelled"]),
    u("pm-82_41_mortar_squad_mp", "pm41_82mm_mortar_mp", Faction::Soviet, UnitBody::TeamWeapon, true, Some(1), &[2], Some("sync_mortar_barrage_mp"), &["82mm_soviet_mortar", "infantry", "mortar", "rapid_conscription", "soviet_team_weapons", "team_weapon"], &["coho_raid_2", "mortar_82mm", "mortars", "mp_unit", "salvageable_object", "soviet_mortar", "team_weapon"]),
    u("m5_halftrack_squad_mp", "m5_halftrack_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["light_vehicle", "m5_halftrack", "vehicle"], &["attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "soviet_vehicles", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("su-76m_mp", "su_76m_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], Some("su-76_barrage_ability_mp"), &["assault_gun", "light_vehicle", "su-76", "vehicle"], &["armour", "assualt_guns", "light_vehicle", "salvageable_object", "soviet_vehicles", "su_76", "tank_awareness", "vehicle"]),
    u("su-85_mp", "su_85_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "heavy_vehicle", "su-85", "vehicle"], &["armour", "assualt_guns", "heavy_vehicle", "salvageable_object", "soviet_vehicles", "su_85", "tank_awareness", "vehicle"]),
    u("katyusha_bm-13n_squad_mp", "katyusha_bm-13n_mp", Faction::Soviet, UnitBody::Vehicle, true, Some(2), &[2], Some("kaytusha_rocket_truck_barrage_mp"), &["artillery", "katyusha", "vehicle"], &["attrition_vehicleheavy", "coho_raid_1", "katyusha", "salvageable_object", "soviet_vehicles", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("t-70m_mp", "t_70m_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["light_vehicle", "t-70m", "vehicle"], &["armour", "light_vehicle", "salvageable_object", "soviet_vehicles", "t_70", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("pioneer_squad_mp", "pioneer_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pioneer"], &["builder", "german_infantry", "infantry", "mp_unit", "pioneer"]),
    u("grenadier_squad_mp", "grenadiers_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["grenadiers", "infantry"], &["german_infantry", "grenadiers", "infantry", "infantry_rifle", "mp_unit"]),
    u("mg42_heavy_machine_gun_squad_mp", "mg42_hmg_mp", Faction::Wehrmacht, UnitBody::TeamWeapon, false, Some(1), &[], None, &["german_team_weapons", "hmg", "infantry", "mg42_hmg", "team_weapon"], &["coho_raid_2", "hmg_german", "hmgs", "mg42_hmg", "mp_unit", "salvageable_object", "team_weapon"]),
    u("panzer_iv_squad_mp", "panzer_iv_sdkfz_161_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "panzeriv", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_vehicle", "hull_down", "medium_tank", "panzer", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("pak40_75mm_at_gun_squad_mp", "pak40_75mm_at_gun_mp", Faction::Wehrmacht, UnitBody::TeamWeapon, false, Some(1), &[], None, &["at_gun", "german_team_weapons", "pak40_at_gun", "team_weapon"], &["atgun", "atgun_crew", "mp_unit", "pak40_atgun", "salvageable_object", "team_weapon"]),
    u("tiger_squad_mp", "tiger_sdkfz_181_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "tiger", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_tank", "heavy_vehicle", "hull_down", "salvageable_object", "tank_awareness_ally", "tiger", "vehicle"]),
    u("panzer_grenadier_squad_mp", "panzer_grenadiers_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["german_infantry", "infantry", "infantry_elite", "mp_unit", "panzer_grenadier"]),
    u("sniper_squad_mp", "sniper_soldier_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "sniper_german"], &["attrition_sniper", "german_infantry", "infantry", "mp_unit", "sniper_german", "snipers"]),
    u("scoutcar_sdkfz222_mp", "armored_car_sdkfz_222_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "light_vehicle", "vehicle"], &["222_armored_car", "german_vehicles", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("mortar_team_81mm_mp", "granatewerfer_34_81mm_mortar_mp", Faction::Wehrmacht, UnitBody::TeamWeapon, true, Some(1), &[2], Some("mortar_team_mortar_barrage_mp"), &["81mm_german_mortar", "german_team_weapons", "infantry", "mortar", "team_weapon"], &["coho_raid_2", "german_mortar", "mortar_81mm", "mortars", "mp_unit", "salvageable_object", "team_weapon"]),
    u("sdkfz_251_halftrack_squad_mp", "halftrack_sdkfz_251_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(2), &[], None, &["251_halftrack", "light_vehicle", "vehicle"], &["251_halftrack", "german_vehicles", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled"]),
    u("stug_iii_squad_mp", "stug_iii_g_sdkfz_141_1_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "heavy_vehicle", "stug_iii", "vehicle"], &["apcr", "armour", "assualt_guns", "german_tanks", "german_vehicles", "hull_down", "salvageable_object", "stug", "tank_awareness_ally", "vehicle"]),
    u("panther_squad_mp", "panther_sdkfz_171_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "panther", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_vehicle", "hull_down", "medium_tank", "panther", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("panzerwerfer_squad_mp", "panzerwerfer_sdkfz_4_1_mp", Faction::Wehrmacht, UnitBody::Vehicle, true, Some(2), &[], Some("panzerwerfer_rocket_barrage_mp"), &["artillery", "panzerwerfer", "vehicle"], &["armour", "german_tanks", "german_vehicles", "light_vehicle", "panzerwerfer", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle"]),
    u("rear_echelon_squad_mp", "rear_echelon_troop_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_unit", "combat_engineer", "infantry", "rapid_conscription"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_rear_echelon", "builder", "infantry", "mp_unit", "soldier", "tank_awareness"]),
    u("riflemen_squad_mp", "rifleman_soldier_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_unit", "infantry", "rapid_conscription", "tank_detection"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_riflemen", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("m2hb_50cal_hmg_squad_mp", "m2hb_50cal_machine_gun_mp", Faction::UsForces, UnitBody::TeamWeapon, false, Some(1), &[], None, &["aef_team_weapons", "aef_unit", "hmg", "infantry", "team_weapon"], &["hmgs", "m2hb_hmg", "mp_unit", "salvageable_object", "team_weapon"]),
    u("m1_57mm_at_gun_squad_mp", "m1_57mm_antitank_gun_mp", Faction::UsForces, UnitBody::TeamWeapon, false, Some(1), &[], None, &["aef_team_weapons", "aef_unit", "at_gun", "team_weapon"], &["atgun", "mp_unit", "salvageable_object", "team_weapon", "zis_3_atgun"]),
    u("m4a3_sherman_squad_mp", "m4a3_sherman_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_vehicle", "m4a3_sherman", "medium_tank", "vehicle"], &["aef_m4a3_sherman", "aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("m26_pershing_mp", "m26_pershing_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "vehicle"], &["aef_vehicle", "armour", "heavy_tank", "heavy_vehicle", "m26_pershing", "salvageable_object", "tank_awareness", "vehicle"]),
    u("paratrooper_squad_mp", "paratrooper_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_paratroopers_3_man", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_paratroopers", "infantry", "infantry_elite", "infantry_rifle", "lmg_user_fires_on_the_move", "mp_unit", "soldier"]),
    u("pathfinder_squad_mp", "pathfinder_recon_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_pathfinders", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_pathfinder", "infantry", "infantry_rifle", "mp_unit", "soldier"]),
    u("m20_utility_car_squad_mp", "m20_utility_car_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "aef_unit", "light_vehicle", "vehicle"], &["222_armored_car", "aef_vehicle", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("m1_81mm_mortar_squad_mp", "m1_81mm_mortar_mp", Faction::UsForces, UnitBody::TeamWeapon, true, Some(1), &[2], Some("m1_81mm_mortar_team_mortar_barrage_mp"), &["aef_team_weapons", "aef_unit", "infantry", "mortar", "team_weapon"], &["coho_raid_2", "german_mortar", "mortar_81mm", "mortars", "mp_unit", "salvageable_object", "team_weapon"]),
    u("m15a1_aa_halftrack_squad_mp", "m15a1_aa_halftrack_mp", Faction::UsForces, UnitBody::Vehicle, false, None, &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("m10_tank_destroyer_squad_mp", "m10_tank_destroyer_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["aef_m10_tank_destroyer", "aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("m36_tank_destroyer_squad_mp", "m36_tank_destroyer_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "is-2", "vehicle"], &["aef_m36_tank_destroyer", "aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("t34_calliope_squad_mp", "t34_calliope_mp", Faction::UsForces, UnitBody::Vehicle, true, Some(2), &[], None, &["aef_unit", "heavy_vehicle", "m4a3_sherman", "medium_tank", "vehicle"], &["aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "sherman", "sherman_calliope", "tank_awareness", "vehicle"]),
    u("assault_pioneer_squad_mp", "assault_pioneer_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pioneer", "wg_unit"], &["builder", "infantry", "infantry_elite", "mp_unit", "pioneer", "west_german_infantry"]),
    u("volksgrenadier_squad_mp", "volksgrenadier_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers", "wg_unit"], &["german_infantry", "infantry", "mp_unit", "soldier", "tank_awareness", "volksgrenadiers"]),
    u("mg34_heavy_machine_gun_squad_mp", "mg34_hmg_mp", Faction::Okw, UnitBody::TeamWeapon, false, Some(1), &[], None, &["german_team_weapons", "hmg", "infantry", "mg42_hmg", "team_weapon"], &["coho_raid_2", "hmg_german", "hmgs", "mg42_hmg", "mp_unit", "salvageable_object", "team_weapon", "wg_mg34_hmg"]),
    u("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", "raketenwerfer43_88mm_puppchen_antitank_gun_mp", Faction::Okw, UnitBody::TeamWeapon, false, Some(1), &[], None, &["at_gun", "team_weapon", "wg_team_weapons", "wg_unit"], &["atgun", "mp_unit", "salvageable_object", "team_weapon", "wg_raketenwerfer"]),
    u("panzer_iv_ausf_j_battle_group_mp", "panzer_iv_sdkfz_ausf_j_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "panzeriv", "vehicle", "wg_unit"], &["apcr", "armour", "german_tanks", "heavy_vehicle", "medium_tank", "panzer", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle", "wg_panzeriv"]),
    u("king_tiger_squad_mp", "king_tiger_sdkfz_182_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "tiger", "vehicle", "wg_unit"], &["apcr", "armour", "heavy_tank", "salvageable_object", "tank_awareness_ally", "tiger", "vehicle", "west_german_vehicle"]),
    u("obersoldaten_squad_mp", "obersoldaten_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "wg_obersodaten", "wg_unit"], &["infantry", "infantry_elite", "infantry_rifle", "lmg_user_fires_on_the_move", "mp_unit", "soldier", "west_german_infantry", "wg_obersoldaten"]),
    u("jaeger_light_infantry_recon_squad_mp", "jaeger_light_infantry_recon", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["german_infantry", "infantry", "jaeger_light", "mp_unit", "panzer_grenadier"]),
    u("kubelwagen_squad_mp", "kubelwagen_type_82_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "light_vehicle", "vehicle", "wg_unit"], &["halftrack", "kubelwagen", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled", "west_german_vehicle"]),
    u("le_ig_18_inf_support_gun_squad_mp", "le_ig_18_inf_support_gun_mp", Faction::Okw, UnitBody::TeamWeapon, true, Some(1), &[2], Some("le_ig_18_barrage_wg_mp"), &["at_gun", "german_team_weapons", "pak40_at_gun", "team_weapon", "wg_unit"], &["atgun", "atgun_crew", "mp_unit", "pak40_atgun", "salvageable_object", "team_weapon", "wg_ig18_inf_support_gun"]),
    u("sdkfz_251_halftrack_squad_mp_2", "halftrack_sdkfz_251_mp_2", Faction::Okw, UnitBody::Vehicle, false, Some(2), &[], None, &["251_halftrack", "light_vehicle", "vehicle"], &["251_halftrack", "german_vehicles", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled"]),
    u("jagdpanzer_tank_destroyer_squad_mp", "jagdpanzer_iv_sdkfz_162_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "heavy_vehicle", "jagdpanzer_iv", "vehicle", "wg_unit"], &["apcr", "armour", "assualt_guns", "heavy_vehicle", "jagdpanzer", "medium_tank", "salvageable_object", "stug", "tank_awareness_ally", "vehicle", "west_german_vehicle"]),
    u("panther_ausf_g_squad_mp", "panther_sdkfz_171_ausf_g_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "panther", "vehicle", "wg_unit"], &["apcr", "armour", "german_tanks", "heavy_vehicle", "medium_tank", "panther", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle"]),
    u("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", "halftrack_sdkfz_251_wurfrahmen_40_mp", Faction::Okw, UnitBody::Vehicle, true, Some(3), &[], None, &["251_halftrack", "light_vehicle", "vehicle", "wg_unit"], &["251_halftrack", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled", "walking_stuka", "west_german_vehicle"]),
    u("sapper_squad_mp", "sapper_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["brit_sapper", "british_unit", "combat_engineer", "infantry"], &["brit_infantry", "builder", "engineer", "infantry", "mp_unit", "tank_awareness"]),
    u("tommy_squad_mp", "tommy_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["british_unit", "infantry", "rapid_conscription", "tank_detection"], &["brit_infantry", "brit_tommy", "brit_tommy_infantry_section_only", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("british_machine_gun_squad_mp", "british_machine_gun_mp", Faction::British, UnitBody::TeamWeapon, false, Some(1), &[], None, &["german_team_weapons", "hmg", "infantry", "mg42_hmg", "team_weapon"], &["coho_raid_2", "hmg_german", "hmgs", "mg42_hmg", "mp_unit", "salvageable_object", "team_weapon", "wg_mg34_hmg"]),
    u("brit_6_pounder_at_gun_squad_mp", "brit_6_pounder_at_gun_mp", Faction::British, UnitBody::TeamWeapon, false, Some(1), &[], None, &["at_gun", "german_team_weapons", "pak40_at_gun", "team_weapon"], &["atgun", "atgun_crew", "mp_unit", "pak40_atgun", "salvageable_object", "team_weapon"]),
    u("cromwell_mk4_75mm_squad_mp", "cromwell_mk4_75mm_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["brit_cromwell", "british_unit", "heavy_vehicle", "medium_tank", "vehicle"], &["armour", "brit_cromwell", "brit_vehicle", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("churchill_default_squad_mp", "churchill_default_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "vehicle"], &["armour", "brit_churchill", "brit_vehicle", "brits_churchill_default", "heavy_tank", "heavy_vehicle", "salvageable_object", "tank_awareness", "vehicle"]),
    u("commando_squad_mp", "commando_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["brits_commandos", "infantry"], &["brit_commando", "brit_infantry", "builder", "infantry", "infantry_elite", "lmg_user_fires_on_the_move", "mp_unit", "tank_awareness"]),
    u("sniper_british_squad_mp", "sniper_british_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["british_unit", "infantry"], &["attrition_sniper", "brit_infantry", "brit_sniper", "infantry", "mp_unit", "snipers"]),
    u("universal_carrier_squad_mp", "universal_carrier_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "light_vehicle", "vehicle"], &["brit_vehicle", "brits_universal_carrier", "light_vehicle", "salvageable_object", "tank_awareness", "vehicle"]),
    u("brit_3_inch_mortar_team_mp", "brit_3_inch_mortar_emplacement", Faction::British, UnitBody::TeamWeapon, true, Some(1), &[3, 4], Some("brit_3_inch_mortar_emplacement_barrage_mp"), &["british_unit", "mortar", "team_weapon"], &["brits_3inch_mortar", "building", "commonwealth_emplacements", "defence_building", "tactical_structure"]),
    u("m5_halftrack_squad_brits_mp", "m5_halftrack_british_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("aec_armoured_car_squad_mp", "aec_armoured_car_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "light_vehicle", "medium_tank", "vehicle"], &["armour", "brit_vehicle", "brits_aec", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness", "vehicle"]),
    u("sherman_firefly_squad_mp", "sherman_firefly_m4a2_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "medium_tank", "vehicle"], &["armour", "brit_sherman_firefly", "brit_vehicle", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("brit_land_mattress_launcher_squad_mp", "brit_land_mattress_launcher_mp", Faction::British, UnitBody::TeamWeapon, true, Some(2), &[], None, &["artillery", "infantry", "team_weapon"], &["artillery", "ml20_artillery", "mp_unit", "no_vehicle_button", "salvageable_object", "soviet_artillery", "team_weapon"]),
    // Commander call-in squads the doctrine engine fields (`doctrine::DoctrineEffect::CallIn`),
    // decoded with the stats test `print_doctrine_unit_identities`.
    u("assault_engineer_squad_mp", "assault_engineer_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_assault_engineers", "aef_unit", "combat_engineer", "infantry", "rapid_conscription"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "builder", "engineer", "infantry", "mp_unit", "tank_awareness"]),
    u("riflemen_cavalry_squad_mp", "rifleman_cavalry_soldier_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_unit", "infantry", "rapid_conscription", "tank_detection"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_riflemen", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("m8_greyhound_squad_mp", "m8_greyhound_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "aef_unit", "light_vehicle", "vehicle"], &["222_armored_car", "aef_vehicle", "greyhound", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("m21_mortar_halftrack_squad_mp", "m21_mortar_halftrack_mp", Faction::UsForces, UnitBody::Vehicle, true, Some(1), &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "mortar_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("m3_halftrack_assault_mp", "m3_halftrack_mechanized_assault_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("aef_halftrack_squad_mp", "m5_halftrack_usf_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("dodge_wc51_50cal_squad_mp", "dodge_wc51_50cal_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m3a1_scout_car", "vehicle"], &["aef_vehicle", "aef_wc51", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_garrison_type", "vehicle_self_propelled"]),
    u("dodge_wc51_squad_mp", "dodge_wc51_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m3a1_scout_car", "vehicle"], &["aef_vehicle", "light_vehicle", "m3a1", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_garrison_type", "vehicle_self_propelled"]),
    u("dodge_wc51_ambulance_squad_mp", "dodge_wc51_ambulance_mp", Faction::UsForces, UnitBody::Vehicle, false, None, &[], None, &["aef_unit", "light_vehicle", "m3a1_scout_car", "vehicle"], &["aef_vehicle", "light_vehicle", "m3a1", "salvageable_object", "tank_awareness_ally", "usf_ambulance", "vehicle", "vehicle_garrison_type", "vehicle_self_propelled"]),
    u("m3_halftrack_squad_assault_mp", "m3_halftrack_assault_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["aef_vehicle", "attrition_vehiclelight", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("mechanized_250_halftrack_mp", "mechanized_250_halftrack_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["250_mortar_halftrack", "light_vehicle", "vehicle"], &["german_vehicles", "halftrack", "light_vehicle", "mechanized_250", "mortar_halftrack", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("paratrooper_combat_group_squad_mp", "paratrooper_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_paratroopers_3_man", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_paratroopers", "infantry", "infantry_elite", "infantry_rifle", "lmg_user_fires_on_the_move", "mp_unit", "soldier"]),
    u("m7b1_priest_squad_mp", "m7b1_priest_mp", Faction::UsForces, UnitBody::Vehicle, true, Some(1), &[], None, &["aef_unit", "assault_gun", "light_vehicle", "su-76", "vehicle"], &["aef_vehicle", "armour", "artillery", "assualt_guns", "heavy_vehicle", "m7b1", "salvageable_object", "tank_awareness", "vehicle"]),
    u("ranger_squad_commander_mp", "ranger_commander_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_assault_engineers", "aef_unit", "combat_engineer", "infantry", "rapid_conscription"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_paratroopers", "infantry", "infantry_elite", "lmg_user_fires_on_the_move", "mp_unit", "tank_awareness"]),
    u("m4a3_76mm_sherman_bulldozer_squad_mp", "m4a3_sherman_bulldozer_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("m4a3e8_sherman_easy_8_squad_mp", "m4a3e8_sherman_easy_8_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["aef_sherman_easy8", "aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("m4a3_76mm_sherman_squad_commander_mp", "m4a3_76mm_commander_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["armour", "heavy_vehicle", "medium_tank", "soviet_vehicles", "tank_awareness", "vehicle"]),
    u("churchill_crocodile_mp", "churchill_crocodile_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "vehicle"], &["armour", "brit_churchill", "brit_churchill_croc", "brit_vehicle", "churchill_crocodile", "heavy_tank", "heavy_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("churchill_avre_squad_mp", "churchill_avre_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "vehicle"], &["armour", "brit_churchill", "brit_churchill_avre", "brit_vehicle", "heavy_tank", "heavy_vehicle", "salvageable_object", "tank_awareness", "vehicle"]),
    u("sapper_squad_recovery_mp", "sapper_recovery_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["brit_sapper", "british_unit", "combat_engineer", "infantry"], &["brit_infantry", "builder", "engineer", "infantry", "mp_unit", "tank_awareness"]),
    u("m3_halftrack_squad__resupply_mp", "m3_halftrack_resupply_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "m5_halftrack", "vehicle"], &["attrition_vehiclelight", "brit_m3_halftrack", "brit_vehicle", "light_vehicle", "m5_halftrack", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("glider_commandos_only_mp", "glider_commandos_only", Faction::British, UnitBody::Vehicle, false, None, &[], None, &[], &["glider", "vehicle"]),
    u("infiltration_commando_squad_mp", "commando_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["brits_commandos", "infantry"], &["brit_commando", "brit_infantry", "builder", "infantry", "infantry_elite", "lmg_user_fires_on_the_move", "mp_unit", "tank_awareness"]),
    u("m10_tank_destroyer_squad_british_mp", "m10_tank_destroyer_british_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "medium_tank", "t3476", "vehicle"], &["aef_m10_tank_destroyer", "aef_vehicle", "armour", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("m1_81mm_mortar_british_squad_mp", "m1_81mm_mortar_mp", Faction::British, UnitBody::TeamWeapon, true, Some(1), &[], None, &["aef_team_weapons", "aef_unit", "infantry", "mortar", "team_weapon"], &["coho_raid_2", "german_mortar", "mortar_81mm", "mortars", "mp_unit", "salvageable_object", "team_weapon"]),
    u("valentine_observation_mp", "valentine_observation_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "medium_tank", "vehicle"], &["armour", "brit_vehicle", "brits_valentine", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("tommy_squad_raid_mp", "tommy_raid_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["british_unit", "infantry", "rapid_conscription", "tank_detection"], &["brit_infantry", "brit_tommy", "brit_tommy_infantry_section_only", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("sexton_spg_squad_mp", "sexton_spg_mp", Faction::British, UnitBody::Vehicle, true, Some(1), &[], None, &["british_unit", "heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "vehicle"], &["armour", "assualt_guns", "brit_vehicle", "heavy_vehicle", "salvageable_object", "sexton", "tank_awareness", "vehicle"]),
    u("tommy_squad_tank_hunter_mp", "tommy_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["british_unit", "infantry", "rapid_conscription", "tank_detection"], &["brit_infantry", "brit_tommy", "brit_tommy_infantry_section_only", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("panzer_iv_command_squad_mp", "panzer_iv_commander_sdkfz_161_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "panzer_command_tank", "panzeriv", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_vehicle", "hull_down", "medium_tank", "panzer", "panzer_command_tank", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("assault_officer_squad_mp", "assault_officer_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["assault_officer", "attrition_sniper", "german_infantry", "infantry", "mp_unit", "snipers"]),
    u("jaeger_officer_squad_mp", "jaeger_officer_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["assault_officer", "attrition_sniper", "german_infantry", "infantry", "mp_unit", "snipers"]),
    u("assault_officer_squad_luftwaffe_variant_mp", "assault_officer_luftwaffe_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["assault_officer", "attrition_sniper", "german_infantry", "infantry", "mp_unit", "snipers"]),
    u("assault_grenadier_squad_mp", "assault_grenadiers_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["grenadiers", "infantry"], &["assault_grenadier", "german_infantry", "grenadiers", "infantry", "infantry_rifle", "mp_unit"]),
    u("elefant_tank_destroyer_squad_mp", "elefant_sdkfz_184_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["elefant", "heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "vehicle"], &["apcr", "armour", "assualt_guns", "elefant", "german_tanks", "german_vehicles", "heavy_tank", "hull_down", "salvageable_object", "stug", "tank_awareness_ally", "vehicle"]),
    u("howitzer_105mm_le_fh18_artillery_mp", "howitzer_105mm_le_fh18_mp", Faction::Wehrmacht, UnitBody::TeamWeapon, true, Some(1), &[], Some("howitzer_105mm_barrage_ability_mp"), &["artillery", "fh18_howitzer", "team_weapon"], &["artillery", "fh18_artillery", "mp_unit", "no_vehicle_button", "salvageable_object", "team_weapon"]),
    u("mortar_250_halftrack_squad_mp", "mortar_light_halftrack_250_7_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["250_mortar_halftrack", "light_vehicle", "vehicle"], &["german_vehicles", "halftrack", "light_vehicle", "mortar_halftrack", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("ostruppen_squad_mp", "ostruppen_soldier_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["conscripts", "german_infantry", "infantry", "mp_unit", "osttruppen", "soldier", "tank_awareness"]),
    u("pak43_88mm_at_gun_squad_mp", "pak43_88mm_at_gun_mp", Faction::Wehrmacht, UnitBody::TeamWeapon, false, Some(1), &[], None, &["at_gun", "german_team_weapons", "pak43_at_gun", "team_weapon"], &["atgun", "mp_unit", "pak43_atgun", "salvageable_object", "team_weapon"]),
    u("panzer_iv_ausf_j_ostheer_mp", "panzer_iv_sdkfz_ausf_j_ostheer_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "panzeriv", "vehicle", "wg_unit"], &["apcr", "armour", "german_tanks", "heavy_vehicle", "medium_tank", "panzer", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle", "wg_panzeriv"]),
    u("puma_east_german_mp", "puma_east_german", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "light_vehicle", "vehicle"], &["222_armored_car", "german_vehicles", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("stormtrooper_squad_mp", "stormtroopers_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers", "stormtrooper"], &["german_infantry", "infantry", "infantry_elite", "mp_unit", "panzer_grenadier", "stormtrooper"]),
    u("stug_iii_e_commander_squad_mp", "stug_iii_e_sdkfz_141_1_commander_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "heavy_vehicle", "stugIIIE", "stug_iii", "vehicle"], &["apcr", "armour", "assualt_guns", "german_tanks", "german_vehicles", "hull_down", "stug", "tank_awareness_ally", "vehicle"]),
    u("tiger_ace_squad_mp", "tiger_ace_sdkfz_181_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "tiger", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_tank", "heavy_vehicle", "hull_down", "tank_awareness_ally", "tiger", "tiger_ace", "vehicle"]),
    u("urban_assault_panzer_grenadier_squad_mp", "urban_assault_panzer_grenadiers_mp", Faction::Wehrmacht, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers"], &["german_infantry", "infantry", "infantry_elite", "mp_unit", "urban_assault_pg"]),
    u("soviet_76mm_sherman_mp", "sherman_soviet", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "vehicle"], &["armour", "heavy_vehicle", "medium_tank", "soviet_vehicles", "tank_awareness", "vehicle"]),
    u("guards_troops_assault_mp", "guard_troops_assault_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["guard_troops", "infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["aef_paratroopers", "guard_troops", "infantry", "infantry_rifle", "mp_unit", "soldier", "soviet_infantry", "tank_awareness"]),
    u("commissar_commander_squad_mp", "commissar_officer_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "sov_officer"], &["attrition_infantry", "guard_troops", "infantry", "mp_unit", "officer"]),
    u("commissar_squad_mp", "commissar_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &[], &["attrition_infantry", "conscripts", "infantry", "mp_unit", "officer"]),
    u("dshk_38_hmg_squad_mp", "dhsk_38_machine_gun_mp", Faction::Soviet, UnitBody::TeamWeapon, false, Some(1), &[], None, &["DSHK", "hmg", "infantry", "rapid_conscription", "soviet_team_weapons", "team_weapon"], &["hmg_soviet", "hmgs", "mp_unit", "salvageable_object", "team_weapon"]),
    u("guards_airbourne_mp", "guard_troops_airbourne_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["guard_troops", "infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["guard_troops", "infantry", "infantry_elite", "infantry_rifle", "lmg_user_fires_on_the_move", "mp_unit", "soldier", "soviet_infantry", "tank_awareness"]),
    u("m1931_203mm_b-4_howitzer_artillery_commander_mp", "m1931_203mm_b-4_howitzer_artillery_commander_mp", Faction::Soviet, UnitBody::TeamWeapon, true, Some(1), &[], None, &["b4_howtizer", "team_weapon"], &["artillery", "b4_howitzer", "ml20_artillery", "mp_unit", "no_vehicle_button", "soviet_artillery", "team_weapon"]),
    u("isu-152_mp", "isu_152_spg_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "heavy_vehicle", "heavy_vehicle_icon", "isu-152", "vehicle"], &["armour", "assualt_guns", "heavy_vehicle", "isu_152", "salvageable_object", "soviet_vehicles", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("kv-2_mp", "kv-2_mp", Faction::Soviet, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "kv-8", "vehicle"], &["Kv-2", "armour", "heavy_tank", "heavy_vehicle", "salvageable_object", "soviet_vehicles", "tank_awareness_ally", "vehicle"]),
    u("m1937_53-k_45mm_at_gun_squad_mp", "m1937_53-k_45mm_at_gun_mp", Faction::Soviet, UnitBody::TeamWeapon, false, Some(1), &[], None, &["53k_at_gun", "at_gun", "soviet_team_weapons", "team_weapon"], &["53k_45mm_atgun", "atgun", "mp_unit", "salvageable_object", "team_weapon"]),
    u("m1937_152mm_ml_20_artillery_mp", "m1937_152mm_ml_20_artillery_mp", Faction::Soviet, UnitBody::TeamWeapon, true, Some(1), &[2], Some("ml_20_152mm_barrage_ability_mp"), &["artillery", "ml_20_howitzer", "team_weapon"], &["artillery", "ml20_artillery", "mp_unit", "no_vehicle_button", "salvageable_object", "soviet_artillery", "team_weapon"]),
    u("partisans_lmg_mp", "partisan_troops_lmg", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["infantry", "partisan", "soldier", "tank_awareness"]),
    u("partisans_rifle_mp", "partisan_troops_rifle", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "rapid_conscription", "tank_detection"], &["infantry", "partisan", "soldier", "tank_awareness"]),
    u("partisans_smg_mp", "partisan_troops_smg", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "partisan_smg", "rapid_conscription", "tank_detection"], &["infantry", "partisan", "soldier", "tank_awareness"]),
    u("partisans_squad_mp", "partisan_troops_squad_mp", Faction::Soviet, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "mobile_infantry", "partisan_smg", "rapid_conscription", "tank_detection"], &["infantry", "partisan", "soldier", "tank_awareness"]),
    u("zis_6_supply_truck_mp", "zis_6_supply_truck_mp", Faction::Soviet, UnitBody::Vehicle, false, None, &[], None, &[], &["coho_raid_1", "german_vehicles", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("panther_commander_squad_mp", "panther_sdkfz_171_commander_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "panther", "vehicle"], &["apcr", "armour", "german_tanks", "heavy_vehicle", "medium_tank", "panther_command_tank", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle"]),
    u("fallschirmjager_squad_mp", "fallschirmjager_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["infantry", "pz_grenadiers", "wg_unit"], &["german_infantry", "infantry", "infantry_elite", "mp_unit", "panzer_grenadier"]),
    u("hetzer_squad_mp", "hetzer_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["hetzer", "medium_tank", "vehicle", "wg_unit"], &["apcr", "armour", "german_tanks", "hetzer", "medium_tank", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle"]),
    u("jagdtiger_td_squad_mp", "jagdtiger_sdkfz_186_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "vehicle", "wg_jagdtiger", "wg_unit"], &["apcr", "armour", "assualt_guns", "heavy_tank", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle", "wg_jagdtiger"]),
    u("opel_blitz_squad_mp", "opel_blitz_supply_truck_west_german_mp", Faction::Okw, UnitBody::Vehicle, false, None, &[], None, &["light_vehicle", "vehicle"], &["coho_raid_1", "german_vehicles", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("ostwind_squad_westgerman_mp", "ostwind_flak_panzer_west_german_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "ostwind", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_vehicle", "ostwind", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle"]),
    u("panzerfusilier_squad_mp", "panzerfusilier_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["grenadiers", "infantry", "wg_unit"], &["german_infantry", "grenadiers", "infantry", "infantry_rifle", "mp_unit", "panzerfusiliers"]),
    u("scout_car_sdkfz221_mp", "armored_car_sdkfz_221_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "light_vehicle", "vehicle"], &["222_armored_car", "coho_raid_1", "command", "german_vehicles", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled"]),
    u("sturmtiger_squad_mp", "sturmtiger_606_38cm_rw_61_mp", Faction::Okw, UnitBody::Vehicle, true, Some(1), &[], None, &["assault_gun", "brummbar", "heavy_vehicle", "heavy_vehicle_icon", "vehicle", "wg_unit"], &["apcr", "armour", "assualt_guns", "heavy_tank", "salvageable_object", "tank_awareness_ally", "vehicle", "west_german_vehicle", "wg_sturmtiger"]),
    u("terror_officer_squad_mp", "terror_officer_mp", Faction::Okw, UnitBody::Infantry, false, Some(1), &[], None, &["grenadiers", "infantry", "wg_unit"], &["attrition_sniper", "infantry", "mp_unit", "officer", "snipers", "sturmoffizier"]),
    u("goliath_mp", "goliath_mp", Faction::Okw, UnitBody::Vehicle, false, None, &[], None, &["222_armored_car", "light_vehicle", "vehicle"], &["german_goliath", "german_vehicles", "light_vehicle", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("okw_howitzer_105mm_le_fh18_artillery_mp", "okw_howitzer_105mm_le_fh18_mp", Faction::Okw, UnitBody::TeamWeapon, true, Some(1), &[], None, &["artillery", "fh18_howitzer", "team_weapon"], &["artillery", "fh18_artillery", "mp_unit", "no_vehicle_button", "salvageable_object", "team_weapon"]),
    u("west_german_tiger_squad_mp", "west_german_tiger_sdkfz_181_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_tank", "heavy_vehicle", "heavy_vehicle_icon", "tiger", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_tank", "heavy_vehicle", "hull_down", "salvageable_object", "tank_awareness_ally", "tiger", "vehicle"]),
    // Milestone 70 (BUG-290): squads fielded since Milestone 25 that never got a row.
    u("centaur_aa_mk2_squad_mp", "centaur_aa_mk2_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "ostwind", "vehicle"], &["armour", "brit_centaur", "brit_vehicle", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("air_support_officer_squad_mp", "air_support_officer_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["aef_captain", "aef_unit", "british_unit", "infantry"], &["brit_tommy", "brit_tommy_officer", "infantry", "infantry_vet", "mp_unit", "soldier", "tank_awareness"]),
    u("comet_tank_squad_mp", "comet_mp", Faction::British, UnitBody::Vehicle, false, Some(1), &[], None, &["british_unit", "heavy_vehicle", "heavy_vehicle_icon", "medium_tank", "vehicle"], &["armour", "brit_comet", "brit_vehicle", "heavy_vehicle", "medium_tank", "salvageable_object", "tank_awareness", "vehicle"]),
    u("armored_car_sdkfz_234_squad_mp", "puma_sdkfz_234_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["222_armored_car", "light_vehicle", "vehicle", "wg_unit"], &["halftrack", "light_vehicle", "puma", "salvageable_object", "tank_awareness_ally", "vehicle", "vehicle_self_propelled", "west_german_vehicle"]),
    u("brummbar_squad_mp", "brummbar_sturmpanzer_iv_sdkfz_166_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["assault_gun", "brummbar", "heavy_vehicle", "heavy_vehicle_icon", "vehicle"], &["apcr", "armour", "assualt_guns", "brummbar", "german_tanks", "german_vehicles", "hull_down", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("captain_squad_mp", "rifleman_soldier_captain_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_captain", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_riflemen", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("lieutenant_squad_mp", "rifleman_soldier_lieutenant_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_lieutenant", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_infantry_not_officer", "aef_riflemen", "infantry", "infantry_rifle", "mp_unit", "soldier", "tank_awareness"]),
    u("m1_75mm_pack_howitzer_squad_mp", "m1_75mm_pack_howitzer_mp", Faction::UsForces, UnitBody::TeamWeapon, true, Some(1), &[2], Some("pack_howitzer_75mm_barrage_ability_mp"), &["aef_team_weapons", "aef_unit", "artillery", "infantry", "team_weapon"], &["artillery", "ml20_artillery", "mp_unit", "no_vehicle_button", "salvageable_object", "soviet_artillery", "team_weapon"]),
    u("m5a1_stuart_squad_mp", "m5a1_stuart_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[], None, &["aef_unit", "light_vehicle", "t-70m", "vehicle"], &["aef_m5a1_stuart", "aef_vehicle", "armour", "light_vehicle", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("m8a1_hmc_squad_mp", "m8a1_hmc_mp", Faction::UsForces, UnitBody::Vehicle, false, Some(1), &[3], Some("m8a1_hmc_75mm_barrage_ability_mp"), &["aef_unit", "light_vehicle", "t-70m", "vehicle"], &["aef_m8a1_hmc", "aef_vehicle", "light_vehicle", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled"]),
    u("major_squad_mp", "major_mp", Faction::UsForces, UnitBody::Infantry, false, Some(1), &[], None, &["aef_major", "aef_unit", "infantry"], &["aef_infantry", "aef_infantry_not_captain", "aef_major", "infantry", "mp_unit", "soldier", "tank_awareness"]),
    u("ostwind_squad_mp", "ostwind_flak_panzer_mp", Faction::Wehrmacht, UnitBody::Vehicle, false, Some(1), &[], None, &["heavy_vehicle", "medium_tank", "ostwind", "vehicle"], &["apcr", "armour", "german_tanks", "german_vehicles", "heavy_vehicle", "hull_down", "ostwind", "salvageable_object", "tank_awareness_ally", "vehicle"]),
    u("panzer_ii_luchs_squad_mp", "panzer_ii_luchs_sdkfz_123_mp", Faction::Okw, UnitBody::Vehicle, false, Some(1), &[], None, &["light_vehicle", "vehicle", "wg_panzer_ii_luchs", "wg_unit"], &["light_vehicle", "panzer_ii_luchs", "salvageable_object", "tank_awareness", "vehicle", "vehicle_self_propelled", "west_german_vehicle"]),
    u("sdkfz_251_17_flak_halftrack_squad_mp", "halftrack_sdkfz_251_17_flak_mp", Faction::Okw, UnitBody::Vehicle, false, Some(2), &[], None, &["251_halftrack", "light_vehicle", "vehicle", "wg_unit"], &["251_halftrack", "halftrack", "light_vehicle", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled", "west_german_vehicle", "wg_flak_halftrack"]),
    u("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", "halftrack_sdkfz_251_20_ir_searchlight_mp", Faction::Okw, UnitBody::Vehicle, false, None, &[], None, &["251_halftrack", "infrared", "light_vehicle", "vehicle", "wg_unit"], &["251_halftrack", "halftrack", "infrared", "light_vehicle", "salvageable_object", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled", "west_german_vehicle"]),
    u("brit_medic_squad_mp", "brit_medic_with_pistol_mp", Faction::British, UnitBody::Infantry, false, Some(1), &[], None, &["aef_medics", "aef_unit", "combat_engineer", "infantry", "infantry_not_team_weapon"], &["brit_medic", "infantry", "medic", "mp_unit"]),
    u("sws_halftrack_squad_mp", "sws_halftrack_mp", Faction::Okw, UnitBody::Vehicle, false, None, &[], None, &["251_halftrack", "light_vehicle", "sws_truck", "vehicle", "wg_unit"], &["251_halftrack", "forward_base", "halftrack", "halftrack_builder", "light_vehicle", "resource_generator", "salvageable_object", "sws_truck", "tank_awareness_ally", "top_gunner", "vehicle", "vehicle_self_propelled", "west_german_vehicle"]),
];

/// What a squad is doing beyond a plain waypoint list.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum OrderKind {
    #[default]
    None,
    ConstructBuilding(u32),
    ConstructDefense(u32),
    AttackMove {
        x: f32,
        z: f32,
    },
    AttackGround {
        x: f32,
        z: f32,
    },
    ReverseMove {
        x: f32,
        z: f32,
    },
    /// Engineer squad repairing a damaged friendly vehicle.
    RepairVehicle(SquadId),
    /// Infantry squad walking over to recrew a dropped team weapon.
    RecrewWeapon(u32),
    /// Vehicle or AT gun targeting a dropped team weapon to destroy it.
    AttackDrop(u32),
    /// Explicit attack on one enemy squad (chase into range, then hold and fire).
    AttackSquad(SquadId),
    /// Explicit attack on one enemy base structure.
    AttackBuilding(u32),
    /// Conscript squad walking over to merge its soldiers into a friendly infantry squad.
    Merge(SquadId),
    /// Infantry squad walking over to board a friendly transport vehicle.
    BoardTransport(SquadId),
    /// Infantry squad walking over to pick up a dropped handheld weapon ([`SimCommand::PickupSlotItem`]).
    PickupSlotItem(u32),
    /// Dismounted US Forces crew walking back to an abandoned friendly vehicle
    /// ([`SimCommand::RecrewVehicle`]).
    RecrewVehicle(SquadId),
    /// Engineer squad repairing a US Forces / British base module ([`crate::BaseModule`]).
    RepairBaseModule(u32),
    /// Squad walking into weapon range of an abandoned team weapon to shoot it apart
    /// ([`SimCommand::AttackAbandonedWeapon`]).
    AttackAbandonedWeapon(u32),
    /// Squad walking into weapon range of an enemy demolition charge to shoot it and set it
    /// off ([`SimCommand::AttackDemoCharge`], Milestone 39).
    AttackDemoCharge(u32),
}

/// An owned base building that engineers have not finished.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedBuildSite {
    pub id: u32,
    pub kind: BuildingKind,
    pub x: f32,
    pub z: f32,
    pub progress: f32,
}

/// An owned field defense or resource cache that is not finished yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedDefenseSite {
    pub id: u32,
    pub kind: FieldDefenseKind,
    pub x: f32,
    pub z: f32,
    pub progress: f32,
}

/// Strictly fog-of-war filtered snapshot passed to any human, heuristic AI, or AI model controller.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerObservation {
    pub tick: u64,
    pub player_id: PlayerId,
    pub team: TeamId,
    pub hq: (f32, f32),
    pub resources: Resources,
    pub popcap_used: u32,
    pub popcap_max: u32,
    pub own_vp: i32,
    pub enemy_vp: i32,
    pub built_structures: Vec<BuildingKind>,
    /// Incomplete base buildings this player still has to finish.
    #[serde(default)]
    pub build_sites: Vec<ObservedBuildSite>,
    pub own_squads: Vec<ObservedSquad>,
    pub enemies: Vec<ObservedEnemy>,
    pub points: Vec<ObservedPoint>,
    /// The observing player's army (`None` on old observation files).
    #[serde(default)]
    pub faction: Option<Faction>,
    /// Everything a new base building must keep clear of: standing base buildings, build
    /// sites, HQ ruins and world buildings, with the minimum centre distance each needs.
    #[serde(default)]
    pub placement_obstacles: Vec<PlacementObstacle>,
    /// Candidate building sites the AI must skip: they lie outside the player's own base
    /// sector, where base buildings must stand (Milestone 69, BUG-275).
    #[serde(default)]
    pub sites_outside_base: Vec<(f32, f32)>,
    /// Half width and half height of the playable map (m). `(0, 0)` means unknown.
    #[serde(default)]
    pub map_half_extent: (f32, f32),
    /// The painted frame round the battlefield, on a map that has one
    /// ([`crate::SimWorld::playable_bounds`]). Units and buildings belong inside it.
    #[serde(default)]
    pub map_frame: Option<poz2_map::PlayableBounds>,
    /// Faction HQ techs this player has finished ([`FactionTech`]).
    #[serde(default)]
    pub faction_techs: Vec<FactionTech>,
    /// Faction HQ techs this player is researching right now.
    #[serde(default)]
    pub faction_techs_researching: Vec<FactionTech>,
    /// Weapon Racks finished (British research or US Forces `FactionTech::UsfWeaponRacks`).
    #[serde(default)]
    pub weapon_racks: bool,
    /// Base-building researches finished ([`BuildingTech`], whichever state holds them).
    #[serde(default)]
    pub building_techs: Vec<BuildingTech>,
    /// Base-building researches under way.
    #[serde(default)]
    pub building_techs_researching: Vec<BuildingTech>,
    /// Base-building researches this player could start right now (building up, prerequisite
    /// done, exclusive partner not taken, affordable).
    #[serde(default)]
    pub building_techs_available: Vec<BuildingTech>,
    /// Commander-granted squad upgrades on offer right now, by squad.
    #[serde(default)]
    pub commander_upgrades_available: Vec<(SquadId, CommanderSquadUpgrade)>,
    /// The HQ lies in ruins and no engineer is left or training, so
    /// [`SimCommand::CallInEmergencyEngineers`] would be accepted (Milestone 26).
    #[serde(default)]
    pub can_call_emergency_engineers: bool,
    /// Command points banked for commander abilities.
    #[serde(default)]
    pub command_points: u32,
    /// The retail commander locked in, by `server_id` (`None` until one is picked).
    #[serde(default)]
    pub active_retail_commander: Option<u32>,
    /// Milestone 53 (BUG-083): the commander pick is held back. An army the AI took over
    /// from a player picks no commander until the takeover has run longer than
    /// [`crate::match_play::ai_takeover::AI_TAKEOVER_COMMANDER_DELAY_TICKS`]; the sim refuses the pick until then.
    #[serde(default)]
    pub commander_pick_locked: bool,
    /// Friendly strategic points a resource cache may go on right now
    /// ([`crate::SimWorld::cache_site`]): `(point id, x, z)`.
    #[serde(default)]
    pub cache_spots: Vec<(PointId, f32, f32)>,
    /// This player's unfinished field defenses and caches.
    #[serde(default)]
    pub defense_sites: Vec<ObservedDefenseSite>,
    /// Standing resource caches this player owns.
    #[serde(default)]
    pub caches_owned: u32,
    /// Roles waiting or training in this player's production queues (Milestone 35: the AI
    /// counted only fielded squads and ordered a second AT gun while the first trained).
    #[serde(default)]
    pub queued_roles: Vec<SquadRole>,
    /// Enemy grenades, satchels and shells whose landing spot the team sees (Milestone 45).
    #[serde(default)]
    pub incoming_hazards: Vec<ObservedHazard>,
    /// Territory sector adjacency `(a, b)` with `a < b`: the public supply-line map.
    #[serde(default)]
    pub sector_links: Vec<(u8, u8)>,
    /// Each player's HQ sector by team (public start positions): `(team, sector)`.
    #[serde(default)]
    pub hq_sectors: Vec<(TeamId, u8)>,
    /// Intact garrisonable map buildings.
    #[serde(default)]
    pub garrison_spots: Vec<ObservedGarrisonSpot>,
    /// Tank wrecks in sight.
    #[serde(default)]
    pub wrecks: Vec<ObservedSalvage>,
    /// Abandoned team weapons in sight.
    #[serde(default)]
    pub abandoned_weapons: Vec<ObservedSalvage>,
    /// OKW sWS trucks driving out to unpack into a headquarters: the truck and the
    /// building it carries. They are already paid for and drive themselves.
    #[serde(default)]
    pub sws_in_transit: Vec<(SquadId, BuildingKind)>,
    /// The army's own build-menu prices `(role, manpower, munitions, fuel)` with its
    /// bulletins applied: what a player reads on the production buttons.
    #[serde(default)]
    pub role_costs: Vec<(SquadRole, f32, f32, f32)>,
    /// Milestone 60: remembered enemy mines, own sandbags and wire, and ready AT snares.
    #[serde(default)]
    pub m60: crate::ai_observed_field::M60Observation,
    /// Milestone 66: own squads that can hurt armour, and enemy artillery zones in sight.
    #[serde(default)]
    pub m66: crate::ai_observed_dangers::M66Observation,
    /// Milestone 68b: what the rank 16-20 micro reads off the screen (enemies in sight,
    /// known retreat points, enemy air, the AI's own kit and recon / strafe slots).
    #[serde(default)]
    pub m68b: crate::ai_observed_enemies::M68bObservation,
    /// Milestone 71: the team's start positions and squads, and what the mine rules read.
    #[serde(default)]
    pub m71: crate::ai_observed_team::M71Observation,
    /// Milestone 80: whose army the AI holds, and who is taking a point right now.
    #[serde(default)]
    pub m80: crate::ai_observed_captures::M80Observation,
    /// Milestone 85: how the player's own guns stand, and which enemies in sight run home.
    #[serde(default)]
    pub m85: crate::ai_observed_match::M85Observation,
    /// The teammates' calls to the AI, and how it is asked to carry itself (#151).
    #[serde(default)]
    pub team_orders: crate::match_play::team_calls::TeamOrders,
}

/// Minimum centre-to-centre distance between two base buildings (m).
pub const MIN_BUILDING_SPACING_M: f32 = 13.5;
/// A base building keeps this much more than a world building's radius from its centre (m).
pub const WORLD_BUILDING_PLACEMENT_PAD_M: f32 = 7.5;
/// Base buildings stay at least this far inside the playable edge, beyond their footprint (m).
pub const BUILDING_EDGE_MARGIN_M: f32 = 3.0;

/// Something a new base building may not be placed near.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlacementObstacle {
    pub x: f32,
    pub z: f32,
    /// A new building's centre must be at least this far from `(x, z)`.
    pub min_dist: f32,
}

impl PlayerObservation {
    /// The ground units and buildings belong on: the painted frame, or the whole map.
    pub fn battlefield(&self) -> poz2_map::PlayableBounds {
        self.map_frame.unwrap_or_else(|| self.map_half_extent.into())
    }

    /// `(x, z)` pulled `inset` metres inside the battlefield; as it is while the size of the
    /// map is not known.
    pub(crate) fn kept_on_map(&self, (x, z): (f32, f32), inset: f32) -> (f32, f32) {
        let (hw, hh) = self.map_half_extent;
        if hw <= inset * 1.5 || hh <= inset * 1.5 {
            return (x, z);
        }
        self.battlefield().inset(inset).clamp(x, z)
    }
}

/// Placement rule shared by the sim ([`crate::SimWorld::can_place_building`]) and the AI:
/// inside the map (with a margin for the footprint) and clear of every obstacle.
pub fn placement_is_clear(
    x: f32,
    z: f32,
    footprint_radius: f32,
    map_bounds: impl Into<poz2_map::PlayableBounds>,
    obstacles: &[PlacementObstacle],
) -> bool {
    if !x.is_finite() || !z.is_finite() {
        return false;
    }
    let b: poz2_map::PlayableBounds = map_bounds.into();
    let margin = footprint_radius + BUILDING_EDGE_MARGIN_M;
    let known = b.max_x > b.min_x && b.max_z > b.min_z;
    if known && b.edges_from(x, z).iter().any(|(gap, _)| *gap < margin) {
        return false;
    }
    obstacles.iter().all(|o| {
        let dx = o.x - x;
        let dz = o.z - z;
        dx * dx + dz * dz >= o.min_dist * o.min_dist
    })
}

/// Every player (human, heuristic AI, or LLM/RL commander) interacts with the sim exclusively via these commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SimCommand {
    Move {
        squad_id: SquadId,
        x: f32,
        z: f32,
        facing: Option<f32>,
    },
    Capture {
        squad_id: SquadId,
        point_id: PointId,
    },
    Retreat {
        squad_id: SquadId,
    },
    Stop {
        squad_id: SquadId,
    },
    Produce {
        role: SquadRole,
    },
    BuildStructure {
        kind: BuildingKind,
        x: f32,
        z: f32,
    },
    /// Manually assign an engineer to finish or assist a base building.
    ConstructBuilding {
        squad_id: SquadId,
        building_id: u32,
    },
    /// Engineer or rifle squad plants a field defense and walks over to build it.
    BuildFieldDefense {
        squad_id: SquadId,
        kind: FieldDefenseKind,
        x: f32,
        z: f32,
        yaw: f32,
    },
    /// Engineer squad places a retail construction from its menu (`ebp`: the entity blueprint
    /// stem, as `SimWorld::squad_retail_constructions` lists it) and walks over to build it.
    BuildRetailConstruction {
        squad_id: SquadId,
        ebp: String,
        x: f32,
        z: f32,
        yaw: f32,
    },
    /// Move, halt to shoot anything in weapon range, then resume.
    AttackMove {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Attack one enemy squad: chase it into weapon range, hold there, and shoot only it.
    AttackSquad {
        squad_id: SquadId,
        target_id: SquadId,
    },
    /// Attack one enemy base structure (HQ, tier building, base bunker) until it falls.
    AttackBuilding {
        squad_id: SquadId,
        building_id: u32,
    },
    /// Hold and bombard a ground point.
    AttackGround {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Vehicle reverses toward the point, front armor kept toward the enemy.
    ReverseMove {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Newly produced squads from this building walk to the rally point.
    SetRallyPoint {
        building_id: u32,
        x: f32,
        z: f32,
    },
    /// Engineer squad walks over and repairs a damaged friendly vehicle/tank.
    RepairVehicle {
        squad_id: SquadId,
        target_squad_id: SquadId,
    },
    /// Upgrade a completed field bunker with MG42/Maxim or Medical Station (60 Munitions).
    UpgradeBunker {
        defense_id: u32,
        upgrade: BunkerUpgrade,
    },
    Reinforce {
        squad_id: SquadId,
    },
    ThrowSmoke {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    ThrowGrenade {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Conscript `Oorah!`: munitions sprint that breaks soft suppression.
    /// Cost and cooldown come from `ArmyStatsDb::soviet_oorah`.
    ActivateOorah {
        squad_id: SquadId,
    },
    /// Conscript RPG-43 anti-tank grenade. Cost and cooldown come from
    /// `ArmyStatsDb::soviet_at_grenade`.
    ThrowAtGrenade {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    SelectCommander {
        commander: CommanderId,
    },
    UseCommanderAbility {
        ability: CommanderAbilityKind,
        x: f32,
        z: f32,
    },
    /// Lock in one of the player's three retail commanders ([`RetailCommander`]) by
    /// `server_id`, once per match.
    SelectRetailCommander {
        server_id: u32,
    },
    /// Cast slot `slot` (0..5) of the locked-in retail commander at `(x, z)`, or buy it when
    /// it is a doctrine upgrade. Untargeted abilities ignore the point.
    UseRetailCommanderAbility {
        slot: u8,
        x: f32,
        z: f32,
    },
    /// Move into a standing world building and garrison it for heavy cover.
    Garrison {
        squad_id: SquadId,
        building_id: u32,
    },
    /// Leave a world building immediately and halt.
    Ungarrison {
        squad_id: SquadId,
    },
    /// Cancel a queued unit at `queue_index` in `building_id` for a 100% resource refund.
    CancelProduction {
        building_id: u32,
        queue_index: usize,
    },
    /// Research a base HQ upgrade (e.g., Soviet Molotov Cocktails or AT Grenades).
    ResearchUpgrade {
        upgrade: TechUpgrade,
    },
    /// Purchase a per-squad upgrade (e.g., Conscript 7-man Mobilize Reserves, T4-locked).
    UpgradeSquad {
        squad_id: SquadId,
        upgrade: SquadUpgrade,
    },
    /// Order an infantry squad to walk over and recrew an abandoned team weapon.
    RecrewWeapon {
        squad_id: SquadId,
        drop_id: u32,
    },
    /// Order a tank, AT gun, or squad to attack and destroy an abandoned team weapon.
    AttackDrop {
        squad_id: SquadId,
        drop_id: u32,
    },
    /// Toggle Hold Fire (snipers, AT guns, 120mm mortar).
    ToggleHoldFire {
        squad_id: SquadId,
    },
    /// Queue a production variant that shares a role with the default unit (Soviet T-70).
    ProduceVariant {
        variant: UnitVariant,
    },
    /// Cancel an unfinished owned field defense (mine, wire, sandbags, ...) for a full refund.
    /// Finished defenses are not refunded and are ignored.
    CancelFieldDefense {
        defense_id: u32,
    },
    /// Squad barrage on a ground point: 82mm / 120mm mortar "Mortar Barrage", ZiS-3
    /// "Light Artillery Barrage" (HE) and BM-13 Katyusha "132mm Rocket Barrage". The squad
    /// walks into range first (retail `pending_ability_out_of_range_behaviour: chase`).
    Barrage {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Conscript "Merge": walk to a friendly infantry squad and move soldiers into it until it
    /// is full. The conscript squad disappears when its last soldier has merged.
    Merge {
        squad_id: SquadId,
        target_squad_id: SquadId,
    },
    /// Milestone 47: direct-face a garrisoned HMG or AT gun. It carries the gun to the
    /// windows of its house that look along `yaw` (world radians, `atan2(dx, dz)`) and holds
    /// that facing until given another order. Ignored for squads not garrisoned.
    FaceGarrison {
        squad_id: SquadId,
        yaw: f32,
    },
    /// Order an infantry squad to board a friendly open-topped transport (M3A1, M5, SdKfz 251, UC).
    BoardTransport {
        squad_id: SquadId,
        transport_id: SquadId,
    },
    /// Eject the infantry squad currently riding inside a friendly transport.
    UnloadTransport {
        transport_id: SquadId,
    },
    /// Rocket artillery (Katyusha, Panzerwerfer, Stuka zu Fuss, Calliope, Land Mattress) walks
    /// its staggered salvo along the line from `start` toward `end` (about 28 m), sharing the
    /// barrage cooldown.
    CreepingBarrage {
        squad_id: SquadId,
        start_x: f32,
        start_z: f32,
        end_x: f32,
        end_z: f32,
    },
    /// Infantry squad with a free weapon slot walks over and picks up a dropped handheld
    /// weapon (Bren, PIAT, LMG 42, Panzerschreck, ...) lying on the battlefield.
    PickupSlotItem {
        squad_id: SquadId,
        item_id: u32,
    },
    /// Shift+click: run `inner` after the squad's current order instead of replacing it.
    /// An idle squad runs it at once. Plain (unqueued) orders clear the squad's queue.
    Queued(Box<SimCommand>),
    /// Research a faction HQ tech ([`FactionTech`]): Wehrmacht Battle Phases, US Forces
    /// Weapon Racks and Grenade Package.
    ResearchFactionTech {
        tech: FactionTech,
    },
    /// Queue a unit of the player's retail roster ([`RetailRosterUnit`]) by its `sbps` stem
    /// (`ostwind_squad_mp`) at the building that trains it ([`building_roster`]).
    ProduceRetail {
        sbps: String,
    },
    /// Research a base-building upgrade ([`BuildingTech`]) at the building that offers it.
    /// Researches that are also a [`FactionTech`] or [`TechUpgrade`] run through those.
    ResearchBuildingTech {
        tech: BuildingTech,
    },
    /// Buy a commander-unlocked (or Anvil) squad upgrade ([`CommanderSquadUpgrade`]).
    UpgradeSquadCommander {
        squad_id: SquadId,
        upgrade: CommanderSquadUpgrade,
    },
    /// British "Improved Fortification" (`improved_fortifcation_squad`, 100 MP / 10 F):
    /// a finished Bofors, 17-pounder or mortar emplacement gains 20% maximum health.
    FortifyEmplacement {
        defense_id: u32,
    },
    /// Wehrmacht "Panzer Tactician": an armored vehicle fires its smoke dischargers on itself.
    PopVehicleSmoke {
        squad_id: SquadId,
    },
    /// US Forces WC54 ambulance: switch its area heal on or off
    /// (`aef_timed_ability_ambulance_heal_area`, 20 m; on at spawn). Switching it on stops the
    /// ambulance; it heals only while standing still (retail `move_enable_modifier` -1).
    ToggleAmbulanceHeal {
        squad_id: SquadId,
    },
    /// US Forces vehicle: the crew bails out as its retail `recrewable_ext`
    /// `driver_squad_blueprint` (WC54 ambulance: `usf_medic_squad_mp`; armour, half-tracks and
    /// cars: `vehicle_crew_squad_mp`). The vehicle is left abandoned until re-crewed.
    DismountVehicleCrew {
        squad_id: SquadId,
    },
    /// Walk a dismounted crew (`squad_id`) back into an abandoned friendly vehicle.
    RecrewVehicle {
        squad_id: SquadId,
        vehicle_id: SquadId,
    },
    /// Cancel a base research under way (any [`BuildingTech`], including the ones kept as a
    /// [`FactionTech`] or [`TechUpgrade`]): the timer clears and its full price comes back.
    /// The HUD sends it on a right click of the researching card.
    CancelBuildingTech {
        tech: BuildingTech,
    },
    /// Cancel an HQ research given as a [`TechUpgrade`] (full refund).
    CancelTechUpgrade {
        upgrade: TechUpgrade,
    },
    /// Cancel the squad upgrade being fitted to `squad_id` ([`SquadUpgrade`] or
    /// [`CommanderSquadUpgrade`]): the fitting stops and its full price comes back.
    CancelSquadUpgrade {
        squad_id: SquadId,
    },
    /// AT guns and tanks: switch "Prioritize Vehicles" (automatic targeting picks vehicles
    /// only; an explicit attack order still overrides).
    TogglePrioritizeVehicles {
        squad_id: SquadId,
    },
    /// US Forces Pathfinders plant a camouflaged radio beacon (`airborne_beacon_mp`) at
    /// `(x, z)` ([`crate::RadioBeacon`]).
    PlaceRadioBeacon {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Milestone 68 (BUG-259 / BUG-264): start scuttling one of the player's own Pathfinder
    /// beacons. It is destroyed after [`crate::abilities::radio_beacons::BEACON_SCUTTLE_SECS`] unless cancelled
    /// ([`SimCommand::CancelScuttleBeacon`]); its slot under the three-beacon cap frees then.
    ScuttleBeacon {
        beacon_id: u32,
    },
    /// Milestone 68: stop a beacon scuttle before it completes.
    CancelScuttleBeacon {
        beacon_id: u32,
    },
    /// OKW vehicle camouflage. Luchs from Vet 1 (`tiger_prowl_mp`: camouflaged when
    /// stopped and 5.5 s out of combat, speed x0.5 while on). Kubelwagen: its always-on
    /// `kubelwagen_in_cover_auto_camouflage_mp` (camouflaged when stopped in light or heavy
    /// cover), which this switches off and on again.
    ToggleVehicleCamo {
        squad_id: SquadId,
    },
    /// Kubelwagen "Detection Mode" (`kubelwagen_detection_mp`): +20 m camouflage detection,
    /// speed x0.5 while on.
    ToggleVehicleDetection {
        squad_id: SquadId,
    },
    /// An sWS Supply Half-Track sets up where it stands as the Battlegroup
    /// ([`BuildingKind::Barracks`]), Mechanized ([`BuildingKind::SupportDepot`]) or Schwerer
    /// Panzer ([`BuildingKind::MotorPool`]) Headquarters, at that building's price.
    DeploySwsTruck {
        squad_id: SquadId,
        kind: BuildingKind,
    },
    /// An sWS Supply Half-Track drives to `(x, z)`, turns to `yaw` and sets up there as `kind`.
    /// The headquarters' price is paid at the order and given back when the truck is ordered
    /// away. The sim sees the whole way through: one order is enough.
    SendSwsTruck {
        squad_id: SquadId,
        kind: BuildingKind,
        x: f32,
        z: f32,
        yaw: f32,
    },
    /// Same as [`SimCommand::SetRallyPoint`]: newly produced squads from this building walk
    /// to `(x, z)`.
    SetBuildingRally {
        building_id: u32,
        x: f32,
        z: f32,
    },
    /// Cancel the last queued reinforce model on `squad_id` and refund 100% of its manpower.
    CancelReinforce {
        squad_id: SquadId,
    },
    /// Explicit player-ordered vault over a low sandbag wall or fence toward `(x, z)`.
    VaultCover {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Vet 1 Conscript Tripwire Flare (retail `fieldcraft_trip_flare_mp`: 15 Mun, 30 s, 4 m):
    /// plants a tripwire that pops a bright illumination flare revealing FOW when an enemy
    /// squad trips it.
    PlantTripwireFlare {
        squad_id: SquadId,
        x: f32,
        z: f32,
    },
    /// Vet 1 PaK 40 Target Weak Point (retail `pak40_target_weak_point_mp`: 30 Mun, 45 m,
    /// 30 s): fires a high-penetration shell at `target_id` (an enemy vehicle) that stuns its
    /// crew for 5 s.
    TargetWeakPoint {
        squad_id: SquadId,
        target_id: SquadId,
    },
    /// A directional commander ability (smoke bombing runs: `stuka_smoke_bomb`,
    /// `stuka_smoke_bomb_okw`) aimed along the line `start -> end`. The aircraft flies that
    /// line and drops its smoke along it ([`crate::ActiveAircraft`]). An air strike or a
    /// recon sweep flies over `start` toward `end`.
    UseDirectionalCommanderAbility {
        slot: u8,
        start_x: f32,
        start_z: f32,
        end_x: f32,
        end_z: f32,
    },
    /// Engineers repair a damaged or wrecked US Forces / British base module
    /// ([`crate::BaseModule`]) back to full health.
    RepairBaseModule {
        squad_id: SquadId,
        module_id: u32,
    },
    /// British base artillery (the 25-pounders of a built Platoon Command Post) fires a
    /// `mode` mission at `(x, z)`.
    FireBaseArtillery {
        mode: crate::BaseArtilleryMode,
        x: f32,
        z: f32,
    },
    /// Fire one ability of the squad's retail command card ([`crate::RetailSquadKit`]) by
    /// its `attrib/abilities` stem. Ground-aimed abilities use `(target_x, target_z)`;
    /// unit-aimed ones `target_squad`; line-aimed ones (creeping barrages) run from the
    /// target point to `(end_x, end_z)`. Instant and toggle abilities ignore the aim. The
    /// sim refuses a stem the squad's kit does not list.
    ActivateSquadAbility {
        squad_id: SquadId,
        ability_stem: String,
        target_x: f32,
        target_z: f32,
        target_squad: Option<SquadId>,
        end_x: Option<f32>,
        end_z: Option<f32>,
    },
    /// Buy one squad upgrade of the squad's retail command card by its `attrib/upgrade`
    /// stem. The sim refuses a stem the squad's kit does not list.
    PurchaseSquadKitUpgrade {
        squad_id: SquadId,
        upgrade_stem: String,
    },
    /// Fire a planted, player-triggered demolition charge ([`crate::DemoCharge`]) by its id.
    /// Retail demolition charges (`demo_charge_mp` and the other `demolition_charge_ext`
    /// entities: `engineer_demo_mp`, `combat_engineer_timed_demo_mp` "Player triggered.",
    /// `commando_demo_mp`, rangers, AVRE crews) wait, armed, until their owner sets them
    /// off. The sim refuses another player's charge and one still being planted.
    DetonateDemoCharge {
        charge_id: u32,
    },
    /// Cancel an owned base building that is still under construction
    /// ([`crate::SimWorld::cancel_building`]): its full price (manpower, munitions, fuel)
    /// comes back, the footprint frees up and the engineers on it stop.
    CancelBuilding {
        building_id: u32,
    },
    /// Send a squad to build (or help build) an unfinished field defense, or to repair a
    /// damaged one ([`crate::SimWorld::order_construct_defense`]). Several squads can work
    /// one site together (up to [`crate::MAX_BUILDERS_PER_SITE`]).
    ConstructDefense {
        squad_id: SquadId,
        defense_id: u32,
    },
    /// Shoot an abandoned team weapon ([`crate::DroppedWeapon`], by id) until it breaks, so
    /// the enemy cannot recrew it. Tanks, AT guns, hand-held AT, mortars and plain
    /// infantry all take the order; the squad walks into weapon range first.
    AttackAbandonedWeapon {
        squad_id: SquadId,
        weapon_id: u32,
    },
    /// Call in one replacement engineer squad when the player's HQ is a ruin and no
    /// engineer squad of theirs is alive ([`crate::SimWorld::can_call_emergency_engineers`]).
    /// It walks on from the player's map edge at the squad's normal manpower price.
    CallInEmergencyEngineers,
    /// Set a production structure's rally point (Milestone 35; same effect as
    /// [`SimCommand::SetRallyPoint`] / [`SimCommand::SetBuildingRally`]): every squad the
    /// building trains from then on walks to `(x, z)`. The building must be the player's
    /// own production structure (HQ, barracks, depots, OKW trucks, British posts; not a
    /// base bunker); the point is clamped inside the playable map.
    SetBuildingRallyPoint {
        building_id: u32,
        x: f32,
        z: f32,
    },
    /// Shoot an enemy demolition charge ([`crate::DemoCharge`], by id) the squad's team can
    /// see (Milestone 39): the squad walks into weapon range, fires, and the first
    /// penetrating hit sets the charge off (retail `detonate_demolition_charge` critical),
    /// as does running its 40 HP down ([`crate::SimWorld::order_attack_demo_charge`]).
    /// Ranger charges (`no_targeting`) and charges under fog of war are refused.
    AttackDemoCharge {
        squad_id: SquadId,
        charge_id: u32,
    },
    /// Hand the sending player's army to the AI (or take it back): the hotkey toggle and
    /// the AFK auto-takeover (Milestone 39, [`crate::SimWorld::set_ai_takeover`]). The
    /// renderer sends `enabled: false` when the player gives a manual order
    /// ([`SimCommand::is_manual_gameplay`]); the AI controller's own commands for that
    /// army go through `apply_commands` as usual.
    SetAiTakeover {
        enabled: bool,
    },
    /// "Allied Logistics" (Milestone 40, [`crate::MatchRules::allow_resource_transfer`]):
    /// send resources to a teammate, who receives them less the match's transfer tax
    /// ([`crate::SimWorld::transfer_resources`]).
    TransferResources {
        to_player: PlayerId,
        mp: f32,
        mun: f32,
        fuel: f32,
    },
    /// "Allied Logistics" ([`crate::MatchRules::allow_unit_transfer`]): offer one of the
    /// sender's squads to a teammate, who answers with [`SimCommand::RespondUnitTransfer`]
    /// within 30 s ([`crate::SimWorld::offer_unit_transfer`]).
    OfferUnitTransfer {
        squad_id: SquadId,
        to_player: PlayerId,
    },
    /// Accept or decline a unit-transfer offer made to the sender
    /// ([`crate::SimWorld::respond_unit_transfer`]).
    RespondUnitTransfer {
        offer_id: u32,
        accept: bool,
    },
    /// Ping `(x, z)` for the sender's team: the classic ping or a typed tactical call
    /// (Milestone 40, [`crate::SimWorld::place_tactical_ping`]).
    TacticalPing {
        kind: crate::match_play::tactical_pings::TacticalPingKind,
        x: f32,
        z: f32,
    },
    /// Team surrender vote (Milestone 41b, [`crate::SimWorld::vote_surrender`]): `agree`
    /// calls a vote (or votes yes on the open one), `!agree` votes no. Alone on a team the
    /// call surrenders at once; otherwise a strict majority of the active human teammates
    /// must agree within 20 s ([`crate::surrender_votes_needed`]).
    VoteSurrender {
        agree: bool,
    },
    /// British emplacement (Bofors, 17-pounder, mortar pit): Brace
    /// (`brit_emplacement_braced_mp`, Milestone 42). For 20 s the emplacement holds its fire
    /// and takes a quarter of every hit; 75 s recharge afterwards.
    BraceEmplacement {
        defense_id: u32,
    },
    /// British Forward Assembly: research its retreat point (`fwd_hq_retreat_mp`, 200 MP,
    /// 30 s) or medical station (`advanced_assembly_research_medics_mp`, 60 MU, 25 s);
    /// the two are exclusive (BUG-228, Milestone 66).
    UpgradeForwardAssembly {
        defense_id: u32,
        upgrade: crate::base::forward_assembly::ForwardAssemblyUpgrade,
    },
    /// British emplacement ability (mortar pit barrages, Bofors suppression barrage,
    /// 17-pounder piercing shot) at a ground point (BUG-239/248, Milestone 66).
    EmplacementAbility {
        defense_id: u32,
        ability: crate::construction::emplacement_abilities::EmplacementAbility,
        x: f32,
        z: f32,
    },
    /// British Bofors, 17-pounder or mortar pit: toggle hold fire (`usf_hold_fire_mp`).
    ToggleEmplacementHoldFire {
        defense_id: u32,
    },
    /// Infantry squad walks into a complete US Forces fighting position (one squad;
    /// Heavy cover inside, Milestone 42).
    GarrisonFightingPosition {
        squad_id: SquadId,
        defense_id: u32,
    },
    /// Switch a built howitzer's counter-battery fire off or on (Milestone 42; on when it
    /// is fielded).
    ToggleEmplacementCounterBattery {
        squad_id: SquadId,
    },
    /// Shift+click a typed order (Milestone 44): runs after the squad's current order, like
    /// [`SimCommand::Queued`], with the target given as a [`QueuedOrder`]. A plain order
    /// clears the queue; [`crate::SimWorld::queued_order_waypoints`] lists what is queued.
    QueueOrder {
        squad_id: SquadId,
        order: QueuedOrder,
    },
    /// Walk to a destroyed vehicle hull and salvage it (Milestone 44): OKW Sturmpioneers,
    /// Volksgrenadiers and Jaegers (`pioneer_volks_salvage`, 10 s, +5 fuel), and engineers,
    /// Sappers, Pioneers and Rear Echelon (`salvage_from_wreck_action`: the hull's
    /// `cost_ext` fuel and munitions over its `time_seconds / salvage_rate`).
    SalvageWreck {
        squad_id: SquadId,
        wreck_id: u32,
    },
    /// Engineers walk to the nearer bank of a damaged or collapsed bridge and repair it
    /// (Milestone 44); a collapsed span becomes passable again at full health.
    RepairBridge {
        squad_id: SquadId,
        bridge_id: u32,
    },
    /// M4A3 Sherman: switch the main gun between AP (`sherman_m3_75mm_mp`) and HE
    /// (`sherman_m3_75mm_he_shell_mp`); the gun is down for the retail 6 s switch and the
    /// next switch waits out the 10 s recharge (Milestone 44).
    ToggleShermanAmmo {
        squad_id: SquadId,
    },
    /// Hold Position (Milestone 44): the squad stops and stays where it stands; it still
    /// fires at what comes into range but no longer chases a target out of range. Move
    /// orders still move it. Toggles.
    ToggleHoldPosition {
        squad_id: SquadId,
    },
    /// Milestone 55 (BUG-096): cast commander slot `slot` as a directional air strike or
    /// recon sweep ([`crate::SimWorld::ability_is_directional_recon`]) on `(x, z)`, the
    /// aircraft flying along `heading_rad` (`atan2(dx, dz)`, the squad facing convention;
    /// [`crate::commanders::recon_flights::bearing`] of two clicks). Any other ability of the
    /// slot casts as a plain click on `(x, z)`.
    CallOffMapDirectional {
        slot: u8,
        x: f32,
        z: f32,
        heading_rad: f32,
    },
    /// Milestone 55 (BUG-105): let this player's infantry vault sandbag walls on their own
    /// (off by default: they walk round).
    SetAutoVault {
        enabled: bool,
    },
    /// Milestone 55 (BUG-105): walk up to the sandbag wall nearest `(x, z)` and vault it.
    VaultBarrier {
        squad_ids: Vec<SquadId>,
        x: f32,
        z: f32,
    },
    /// Milestone 55 (BUG-106): shoot field defense `defense_id` (a neutral sandbag wall,
    /// wire or tank trap, or an enemy defense) until it breaks.
    AttackFieldDefense {
        squad_ids: Vec<SquadId>,
        defense_id: u32,
    },
    /// Milestone 70 (BUG-287): engineers with wire cutters
    /// ([`crate::SimWorld::squad_can_cut_wire`]) walk to the map-placed barbed wire `prop_id`
    /// (`PlacedEntity::id`, [`crate::SimWorld::map_wire_at`]) and cut it.
    CutMapWire {
        squad_id: SquadId,
        prop_id: u32,
    },
    /// Milestone 70 (BUG-290): this player's lobby loadout, by retail `server_id`. Accepted
    /// once, in the first three seconds ([`crate::abilities::bulletin_effects::LOADOUT_WINDOW_TICKS`]); this is how a
    /// session's seats equip the same commanders and bulletins on every peer.
    SetRetailLoadout {
        commanders: [Option<u32>; 3],
        bulletins: [Option<u32>; 3],
    },
    /// Milestone 74 (BUG-396): buy the second mortar of British mortar pit `defense_id`
    /// (`mortar_pit_second_mortar`: 100 manpower, 20 s).
    UpgradeMortarPit {
        defense_id: u32,
    },
    /// Milestone 75 (BUG-414): set one squad's attack stance; `None` makes it follow its
    /// player's ([`SimCommand::SetAttackStance`]).
    SetSquadAttackStance {
        squad_id: SquadId,
        stance: Option<crate::combat::attack_stance::AttackStance>,
    },
    /// Milestone 75 (BUG-414): set the attack stance this player's squads follow unless a
    /// squad has its own.
    SetAttackStance {
        stance: crate::combat::attack_stance::AttackStance,
    },
    /// Turn Auto-Reinforce on or off for one squad, whatever its player's default
    /// ([`crate::qol`]). Refused when the host forbids the helpers.
    SetAutoReinforce {
        squad_id: SquadId,
        enabled: bool,
    },
    /// Whether this player's squads reinforce by themselves unless one is set otherwise.
    SetAutoReinforceDefault {
        enabled: bool,
    },
    /// Turn Auto-Repair on or off for one squad that can repair vehicles.
    SetAutoRepair {
        squad_id: SquadId,
        enabled: bool,
    },
    /// Whether this player's idle engineers repair nearby vehicles by themselves unless a
    /// squad is set otherwise.
    SetAutoRepairDefault {
        enabled: bool,
    },
    /// Set the attack stance this player's units of one class follow unless a squad has its
    /// own; `None` makes the class follow [`SimCommand::SetAttackStance`].
    SetClassAttackStance {
        class: crate::combat::attack_stance::StanceUnitClass,
        stance: Option<crate::combat::attack_stance::AttackStance>,
    },
    /// Turn this player's researched forward retreat point (the OKW Battlegroup HQ's Retreat
    /// Point, a British Forward Assembly's) on or off. It is on once researched; while it is
    /// off squads retreat to the headquarters. Reinforcing there does not depend on it.
    SetForwardRetreat {
        enabled: bool,
    },
    /// Cancel one entry of a squad's upgrade queue ([`crate::SimWorld::squad_upgrade_queue`],
    /// 0 being the upgrade it is fitting) and take back its price.
    /// [`SimCommand::CancelSquadUpgrade`] cancels the one being fitted.
    CancelQueuedSquadUpgrade {
        squad_id: SquadId,
        index: u8,
    },
    /// Ask the army of `player`, a teammate of the sender, to carry itself so while the AI
    /// plays it ([`crate::SimWorld::set_ai_stance`], #151).
    SetAiStance {
        player: PlayerId,
        stance: crate::AiStance,
    },
}

/// One shift-queued order of [`SimCommand::QueueOrder`] (Milestone 44).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum QueuedOrder {
    Move {
        x: f32,
        z: f32,
        facing: Option<f32>,
    },
    AttackMove {
        x: f32,
        z: f32,
    },
    ReverseMove {
        x: f32,
        z: f32,
    },
    Capture {
        point_id: PointId,
    },
    Garrison {
        building_id: u32,
    },
    BuildFieldDefense {
        kind: FieldDefenseKind,
        x: f32,
        z: f32,
    },
    SalvageWreck {
        wreck_id: u32,
    },
    RepairBridge {
        bridge_id: u32,
    },
}

impl SimCommand {
    /// The order as a session server of another build may be sent it. One of before v0.99.2 hangs
    /// up on a player whose order it cannot read, so what is new since goes as what it knew, or
    /// not at all: close-quarters infantry then follows the stance of the other infantry.
    pub fn for_older_server(self) -> Option<Self> {
        match self {
            Self::SetClassAttackStance { class: crate::StanceUnitClass::CloseInfantry, .. } => None,
            Self::SetAiStance { .. } => None,
            Self::TacticalPing { kind: crate::TacticalPingKind::Capture, x, z } => {
                Some(Self::TacticalPing { kind: crate::TacticalPingKind::Default, x, z })
            }
            known => Some(known),
        }
    }

    /// Whether this is a gameplay order a player gives by hand (everything but the AI
    /// takeover switch itself and map pings). The renderer hands the army back from the AI when the
    /// player gives one while [`crate::PlayerState::ai_takeover`] is on.
    pub fn is_manual_gameplay(&self) -> bool {
        !matches!(
            self,
            Self::SetAiTakeover { .. }
                | Self::TacticalPing { .. }
                | Self::SetAiStance { .. }
                | Self::VoteSurrender { .. }
        )
    }

    /// The squad this command orders, when it orders exactly one squad.
    pub fn squad_id(&self) -> Option<SquadId> {
        match self {
            Self::Move { squad_id, .. }
            | Self::Capture { squad_id, .. }
            | Self::Retreat { squad_id }
            | Self::Stop { squad_id }
            | Self::ConstructBuilding { squad_id, .. }
            | Self::BuildFieldDefense { squad_id, .. }
            | Self::BuildRetailConstruction { squad_id, .. }
            | Self::AttackMove { squad_id, .. }
            | Self::AttackSquad { squad_id, .. }
            | Self::AttackBuilding { squad_id, .. }
            | Self::AttackGround { squad_id, .. }
            | Self::ReverseMove { squad_id, .. }
            | Self::RepairVehicle { squad_id, .. }
            | Self::Reinforce { squad_id }
            | Self::ThrowSmoke { squad_id, .. }
            | Self::ThrowGrenade { squad_id, .. }
            | Self::ActivateOorah { squad_id }
            | Self::ThrowAtGrenade { squad_id, .. }
            | Self::Garrison { squad_id, .. }
            | Self::Ungarrison { squad_id }
            | Self::UpgradeSquad { squad_id, .. }
            | Self::RecrewWeapon { squad_id, .. }
            | Self::AttackDrop { squad_id, .. }
            | Self::ToggleHoldFire { squad_id }
            | Self::Barrage { squad_id, .. }
            | Self::Merge { squad_id, .. }
            | Self::FaceGarrison { squad_id, .. }
            | Self::BoardTransport { squad_id, .. }
            | Self::PickupSlotItem { squad_id, .. }
            | Self::UpgradeSquadCommander { squad_id, .. }
            | Self::PopVehicleSmoke { squad_id }
            | Self::ToggleAmbulanceHeal { squad_id }
            | Self::DismountVehicleCrew { squad_id }
            | Self::RecrewVehicle { squad_id, .. }
            | Self::CancelSquadUpgrade { squad_id }
            | Self::CancelQueuedSquadUpgrade { squad_id, .. }
            | Self::TogglePrioritizeVehicles { squad_id }
            | Self::PlaceRadioBeacon { squad_id, .. }
            | Self::ToggleVehicleCamo { squad_id }
            | Self::ToggleVehicleDetection { squad_id }
            | Self::DeploySwsTruck { squad_id, .. }
            | Self::SendSwsTruck { squad_id, .. }
            | Self::CancelReinforce { squad_id }
            | Self::VaultCover { squad_id, .. }
            | Self::PlantTripwireFlare { squad_id, .. }
            | Self::TargetWeakPoint { squad_id, .. }
            | Self::RepairBaseModule { squad_id, .. }
            | Self::CreepingBarrage { squad_id, .. }
            | Self::ActivateSquadAbility { squad_id, .. }
            | Self::ConstructDefense { squad_id, .. }
            | Self::AttackAbandonedWeapon { squad_id, .. }
            | Self::AttackDemoCharge { squad_id, .. }
            | Self::PurchaseSquadKitUpgrade { squad_id, .. }
            | Self::GarrisonFightingPosition { squad_id, .. }
            | Self::ToggleEmplacementCounterBattery { squad_id }
            | Self::QueueOrder { squad_id, .. }
            | Self::SalvageWreck { squad_id, .. }
            | Self::RepairBridge { squad_id, .. }
            | Self::ToggleShermanAmmo { squad_id }
            | Self::ToggleHoldPosition { squad_id }
            | Self::CutMapWire { squad_id, .. }
            | Self::SetSquadAttackStance { squad_id, .. }
            | Self::SetAutoReinforce { squad_id, .. }
            | Self::SetAutoRepair { squad_id, .. } => Some(*squad_id),
            Self::UnloadTransport { transport_id } => Some(*transport_id),
            Self::Queued(inner) => inner.squad_id(),
            Self::Produce { .. }
            | Self::BuildStructure { .. }
            | Self::SetRallyPoint { .. }
            | Self::SetBuildingRally { .. }
            | Self::SetBuildingRallyPoint { .. }
            | Self::UpgradeBunker { .. }
            | Self::BraceEmplacement { .. }
            | Self::UpgradeForwardAssembly { .. }
            | Self::EmplacementAbility { .. }
            | Self::ToggleEmplacementHoldFire { .. }
            | Self::SelectCommander { .. }
            | Self::UseCommanderAbility { .. }
            | Self::SelectRetailCommander { .. }
            | Self::UseRetailCommanderAbility { .. }
            | Self::CancelProduction { .. }
            | Self::ResearchUpgrade { .. }
            | Self::ProduceVariant { .. }
            | Self::ResearchFactionTech { .. }
            | Self::ProduceRetail { .. }
            | Self::ResearchBuildingTech { .. }
            | Self::FortifyEmplacement { .. }
            | Self::CancelBuildingTech { .. }
            | Self::CancelTechUpgrade { .. }
            | Self::UseDirectionalCommanderAbility { .. }
            | Self::FireBaseArtillery { .. }
            | Self::DetonateDemoCharge { .. }
            | Self::CancelBuilding { .. }
            | Self::CallInEmergencyEngineers
            | Self::SetForwardRetreat { .. }
            | Self::SetAiTakeover { .. }
            | Self::TransferResources { .. }
            | Self::OfferUnitTransfer { .. }
            | Self::RespondUnitTransfer { .. }
            | Self::TacticalPing { .. }
            | Self::SetAiStance { .. }
            | Self::VoteSurrender { .. }
            | Self::CancelFieldDefense { .. }
            | Self::ScuttleBeacon { .. }
            | Self::CancelScuttleBeacon { .. }
            | Self::CallOffMapDirectional { .. }
            | Self::SetAutoVault { .. }
            | Self::VaultBarrier { .. }
            | Self::AttackFieldDefense { .. }
            | Self::SetRetailLoadout { .. }
            | Self::UpgradeMortarPit { .. }
            | Self::SetAttackStance { .. }
            | Self::SetClassAttackStance { .. }
            | Self::SetAutoReinforceDefault { .. }
            | Self::SetAutoRepairDefault { .. } => None,
        }
    }

    /// Orders that replace what the squad is doing (movement and targeted actions). Instant
    /// actions (smoke, grenades, Oorah, upgrades, hold fire, reinforce) leave the queue alone.
    pub fn replaces_squad_order(&self) -> bool {
        if let Self::ActivateSquadAbility {
            ability_stem,
            target_squad,
            end_x,
            ..
        } = self
        {
            // Targeted and barrage abilities replace the order; instant and toggle ones
            // (smoke dischargers, sprints, hold fire) leave it running.
            return crate::squad_kits::ability_stem_replaces_order(
                ability_stem,
                target_squad.is_some(),
                end_x.is_some(),
            );
        }
        matches!(
            self,
            Self::Move { .. }
                | Self::Capture { .. }
                | Self::Retreat { .. }
                | Self::Stop { .. }
                | Self::ConstructBuilding { .. }
                | Self::BuildFieldDefense { .. }
                | Self::BuildRetailConstruction { .. }
                | Self::AttackMove { .. }
                | Self::AttackSquad { .. }
                | Self::AttackBuilding { .. }
                | Self::AttackGround { .. }
                | Self::ReverseMove { .. }
                | Self::RepairVehicle { .. }
                | Self::Garrison { .. }
                | Self::Ungarrison { .. }
                | Self::RecrewWeapon { .. }
                | Self::AttackDrop { .. }
                | Self::Barrage { .. }
                | Self::Merge { .. }
                | Self::BoardTransport { .. }
                | Self::PickupSlotItem { .. }
                | Self::CreepingBarrage { .. }
                | Self::VaultCover { .. }
                | Self::PlantTripwireFlare { .. }
                | Self::TargetWeakPoint { .. }
                | Self::RecrewVehicle { .. }
                | Self::RepairBaseModule { .. }
                | Self::ConstructDefense { .. }
                | Self::AttackAbandonedWeapon { .. }
                | Self::AttackDemoCharge { .. }
                | Self::SalvageWreck { .. }
                | Self::RepairBridge { .. }
                | Self::CutMapWire { .. }
        )
    }
}

/// Katyusha-style rocket scatter radius at `dist_m` from the launcher: a tight 7.5 m at
/// 35 m or closer, widening smoothly to 20 m at `max_range_m`. The renderer draws this exact
/// radius for the barrage reticle.
pub fn rocket_barrage_aoe_radius(dist_m: f32, max_range_m: f32) -> f32 {
    const CLOSE_M: f32 = 35.0;
    const CLOSE_RADIUS: f32 = 7.5;
    const FAR_RADIUS: f32 = 20.0;
    let far = max_range_m.max(CLOSE_M + 1.0);
    let t = ((dist_m - CLOSE_M) / (far - CLOSE_M)).clamp(0.0, 1.0);
    // Smoothstep keeps the growth gentle at both ends.
    let t = t * t * (3.0 - 2.0 * t);
    CLOSE_RADIUS + (FAR_RADIUS - CLOSE_RADIUS) * t
}

/// Unified controller trait so deterministic tactical AI, local LLMs, and RL policies are first-class drop-ins.
pub trait PlayerController {
    fn name(&self) -> &str;
    fn decide(&mut self, obs: &PlayerObservation) -> Vec<SimCommand>;
}

/// Per-unit-type end-of-match statistics (backs the `Personal` and `Units` Match Stats tabs).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitTypeMatchStats {
    pub unit_name: String,
    pub role: SquadRole,
    pub is_mortar: bool,
    pub is_vehicle: bool,
    pub produced: u32,
    pub lost: u32,
    pub kills: u32,
    pub vehicle_kills: u32,
    pub infantry_damage: f32,
    pub vehicle_damage: f32,
    pub damage_taken: f32,
    pub damage_from: std::collections::BTreeMap<String, f32>,
    /// Milestone 77 (BUG-434): veterancy stars this unit type earned over the match.
    #[serde(default)]
    pub vet_stars: u32,
    /// Milestone 77 (BUG-434): enemy squads and vehicles this unit type finished off.
    #[serde(default)]
    pub wipes: u32,
}

impl UnitTypeMatchStats {
    /// Milestone 77 (BUG-434): a fresh, empty row for `name`.
    pub fn new(name: &str, role: SquadRole, is_mortar: bool) -> Self {
        Self {
            unit_name: name.to_string(),
            role,
            is_mortar,
            is_vehicle: role.is_vehicle(),
            produced: 0,
            lost: 0,
            kills: 0,
            vehicle_kills: 0,
            infantry_damage: 0.0,
            vehicle_damage: 0.0,
            damage_taken: 0.0,
            damage_from: std::collections::BTreeMap::new(),
            vet_stars: 0,
            wipes: 0,
        }
    }

    /// Milestone 77 (BUG-434): the MVP score: damage dealt, plus 60 per kill, 200 per wipe
    /// and 150 per veterancy star.
    pub fn mvp_score(&self) -> f32 {
        self.total_damage()
            + 60.0 * self.kills as f32
            + 200.0 * self.wipes as f32
            + 150.0 * self.vet_stars as f32
    }
    pub fn total_damage(&self) -> f32 {
        self.infantry_damage + self.vehicle_damage
    }

    pub fn efficiency_pct(&self) -> u32 {
        let denom = self.damage_taken.max(100.0);
        ((self.total_damage() / denom) * 100.0).round() as u32
    }

    pub fn most_damage_from(&self) -> &str {
        self.damage_from
            .iter()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(k, _)| k.as_str())
            .unwrap_or("None")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimelineEventKind {
    UnitProduced,
    BuildingBuilt,
    PointCaptured,
    VictoryPointCaptured,
    FuelPointCaptured,
    MunitionPointCaptured,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEvent {
    pub tick: u64,
    pub player_id: PlayerId,
    pub kind: TimelineEventKind,
    pub label: String,
    pub role: Option<SquadRole>,
    pub is_mortar: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphSample {
    pub tick: u64,
    pub army_value: Vec<f32>,
    pub resource_float: Vec<f32>,
    pub points_held: Vec<u32>,
    /// Milestone 77 (BUG-436): each player's running Float Score (`0..=100`) at this tick.
    #[serde(default)]
    pub float_score: Vec<f32>,
    /// Milestone 77 (BUG-437): each team's victory points at this tick, for the biggest swing.
    #[serde(default)]
    pub team_vp: Vec<i32>,
}

/// Milestone 77 (BUG-434): the weight class a vehicle is counted under on the scorecard.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum VehicleClass {
    /// Scout cars, half-tracks, light tanks and light assault guns.
    #[default]
    Light,
    /// Mainline medium tanks, assault guns and tank destroyers.
    Medium,
    /// Heavy tanks and special super-heavies.
    Heavy,
    /// Rocket and gun artillery, trucks and ambulances.
    Support,
}

impl VehicleClass {
    pub const ALL: [VehicleClass; 4] = [
        VehicleClass::Light,
        VehicleClass::Medium,
        VehicleClass::Heavy,
        VehicleClass::Support,
    ];

    pub fn label(self) -> &'static str {
        match self {
            VehicleClass::Light => "Light",
            VehicleClass::Medium => "Medium",
            VehicleClass::Heavy => "Heavy",
            VehicleClass::Support => "Support",
        }
    }

    /// The class of the vehicle shown as `name` fighting as `role`; `None` for infantry and
    /// team weapons. Names are matched first (a Tiger is heavy whatever role the sim gave
    /// it), the role decides the rest.
    pub fn classify(name: &str, role: SquadRole) -> Option<VehicleClass> {
        if !role.is_vehicle() {
            return None;
        }
        let n = name.to_ascii_lowercase();
        let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
        if has(&[
            "katyusha",
            "bm-13",
            "panzerwerfer",
            "walking stuka",
            "stuka zu fuss",
            "calliope",
            "priest",
            "sexton",
            "land mattress",
            "truck",
            "ambulance",
            "howitzer",
            "b-4",
            "ml-20",
            "lefh",
            "wurfrahmen",
            "pak 43",
            "pak43",
        ]) {
            return Some(VehicleClass::Support);
        }
        if has(&[
            "tiger",
            "panther",
            "is-2",
            "is2",
            "kv-1",
            "kv-2",
            "kv-8",
            "kv-85",
            "isu-152",
            "pershing",
            "churchill",
            "comet",
            "elefant",
            "ferdinand",
            "jagdtiger",
            "sturmtiger",
            "crocodile",
            "avre",
            "jagdpanther",
            "brummbär",
            "brummbar",
            "tortoise",
        ]) {
            return Some(VehicleClass::Heavy);
        }
        if has(&[
            "scout car",
            "kübelwagen",
            "kubelwagen",
            "half-track",
            "halftrack",
            "m3a1",
            "222",
            "221",
            "m20",
            "m8 greyhound",
            "greyhound",
            "puma",
            "t-70",
            "t70",
            "luchs",
            "universal carrier",
            "bren carrier",
            "stuart",
            "m5 ",
            "m15",
            "aec",
            "251",
            "250",
            "m3 ",
            "ba-64",
            "flak",
            "ostwind",
            "m16",
            "su-76",
        ]) {
            return Some(VehicleClass::Light);
        }
        if has(&[
            "t-34",
            "t34",
            "panzer iv",
            "sherman",
            "cromwell",
            "centaur",
            "stug",
            "su-85",
            "su-76",
            "jackson",
            "m36",
            "m10",
            "wolverine",
            "firefly",
            "jagdpanzer",
            "hetzer",
            "achilles",
            "valentine",
            "easy eight",
            "76mm",
            "dozer",
            "scott",
            "nashorn",
            "hellcat",
            "marder",
            "sturmpanzer",
        ]) {
            return Some(VehicleClass::Medium);
        }
        Some(match role {
            SquadRole::ScoutVehicle | SquadRole::Halftrack => VehicleClass::Light,
            SquadRole::RocketArtillery => VehicleClass::Support,
            _ => VehicleClass::Medium,
        })
    }
}

/// Milestone 77 (BUG-434): vehicles counted by [`VehicleClass`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VehicleClassCounts {
    #[serde(default)]
    pub light: u32,
    #[serde(default)]
    pub medium: u32,
    #[serde(default)]
    pub heavy: u32,
    #[serde(default)]
    pub support: u32,
}

impl VehicleClassCounts {
    pub fn add(&mut self, class: VehicleClass) {
        let slot = match class {
            VehicleClass::Light => &mut self.light,
            VehicleClass::Medium => &mut self.medium,
            VehicleClass::Heavy => &mut self.heavy,
            VehicleClass::Support => &mut self.support,
        };
        *slot = slot.saturating_add(1);
    }

    pub fn get(&self, class: VehicleClass) -> u32 {
        match class {
            VehicleClass::Light => self.light,
            VehicleClass::Medium => self.medium,
            VehicleClass::Heavy => self.heavy,
            VehicleClass::Support => self.support,
        }
    }

    pub fn total(&self) -> u32 {
        self.light + self.medium + self.heavy + self.support
    }
}

/// Milestone 77 (BUG-434): what a build-order entry bought.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BuildEntryKind {
    /// A base building, headquarters truck or engineer construction.
    Building,
    /// A unit trained at a building.
    #[default]
    Unit,
    /// A commander ability or off-map call-in.
    CallIn,
    /// A global, faction or building tech.
    Research,
    /// A squad, weapon or emplacement upgrade.
    Upgrade,
}

impl BuildEntryKind {
    pub fn label(self) -> &'static str {
        match self {
            BuildEntryKind::Building => "Building",
            BuildEntryKind::Unit => "Unit",
            BuildEntryKind::CallIn => "Call-in",
            BuildEntryKind::Research => "Research",
            BuildEntryKind::Upgrade => "Upgrade",
        }
    }
}

/// Milestone 77 (BUG-434, BUG-438): one purchase in a player's build order, with what it
/// cost and what was left in the bank right after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BuildOrderEntry {
    pub tick: u64,
    pub kind: BuildEntryKind,
    pub name: String,
    /// The best icon key the sim knows: a retail `sbps` stem for a unit, a ui symbol
    /// (`Icons_...`) for a construction, else empty (the client picks by kind and name).
    #[serde(default)]
    pub icon_key: String,
    /// The unit's role, for a unit or call-in that fields a squad.
    #[serde(default)]
    pub role: Option<SquadRole>,
    #[serde(default)]
    pub is_mortar: bool,
    /// For a base building: which one, so the client can draw its icon.
    #[serde(default)]
    pub building: Option<BuildingKind>,
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    /// Manpower / munitions / fuel left right after the purchase.
    pub float_mp: f32,
    pub float_mun: f32,
    pub float_fuel: f32,
}

/// Milestone 77 (BUG-434): the longest-lived squad that earned veterancy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct VeteranSquadRecord {
    #[serde(default)]
    pub squad_id: u32,
    pub name: String,
    pub role: Option<SquadRole>,
    #[serde(default)]
    pub is_mortar: bool,
    pub vet_level: u8,
    /// Ticks from the squad's arrival to its death or the last sample.
    pub lifetime_ticks: u64,
    /// Whether it was still alive when last seen.
    #[serde(default)]
    pub alive: bool,
}

/// Milestone 77 (BUG-434): Float Score thresholds: an average bank this large (or larger)
/// scores 0 on that resource. Manpower weighs half, munitions and fuel a quarter each.
pub const FLOAT_SCORE_LIMITS: [f32; 3] = [800.0, 300.0, 200.0];
pub const FLOAT_SCORE_WEIGHTS: [f32; 3] = [0.5, 0.25, 0.25];

/// Milestone 77 (BUG-434): the `0..=100` Float Score of an average bank (lower float is
/// a higher score).
pub fn float_score(avg_mp: f32, avg_mun: f32, avg_fuel: f32) -> f32 {
    let avg = [avg_mp, avg_mun, avg_fuel];
    let mut score = 0.0;
    for i in 0..3 {
        let v = if avg[i].is_finite() { avg[i].max(0.0) } else { 0.0 };
        let part = 1.0 - (v / FLOAT_SCORE_LIMITS[i]).min(1.0);
        score += FLOAT_SCORE_WEIGHTS[i] * part;
    }
    (score * 100.0).clamp(0.0, 100.0)
}

/// Milestone 77 (BUG-437): the letter grade of a `0..=100` score.
pub fn score_grade(score: f32) -> &'static str {
    match score {
        s if s >= 95.0 => "A+",
        s if s >= 88.0 => "A",
        s if s >= 80.0 => "B+",
        s if s >= 72.0 => "B",
        s if s >= 62.0 => "C",
        s if s >= 50.0 => "D",
        _ => "F",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerMatchStats {
    pub damage_dealt: f32,
    pub units_killed: u32,
    pub units_lost: u32,
    pub captures: u32,
    pub points_lost: u32,
    pub unit_stats: std::collections::BTreeMap<String, UnitTypeMatchStats>,
    /// Enemy squads and vehicles this player finished off (Milestone 74, BUG-399). A squad
    /// that dies of nobody's doing, or of its own side's fire, is nobody's wipe.
    #[serde(default)]
    pub squads_wiped: u32,
    /// Resources earned over the match: income, caches, supply crates, salvage and
    /// commander cards. The starting bank, refunds and a teammate's gifts are not earned.
    #[serde(default)]
    pub manpower_gathered: f32,
    #[serde(default)]
    pub munitions_gathered: f32,
    #[serde(default)]
    pub fuel_gathered: f32,
    /// Milestone 77 (BUG-434): damage this player's squads and vehicles took from the enemy.
    #[serde(default)]
    pub damage_taken: f32,
    /// Milestone 77 (BUG-434): damage dealt to enemy infantry and team weapons.
    #[serde(default)]
    pub infantry_damage_dealt: f32,
    /// Milestone 77 (BUG-434): damage dealt to enemy vehicles.
    #[serde(default)]
    pub vehicle_damage_dealt: f32,
    /// Milestone 77 (BUG-434): resources paid out by the player's own orders (purchases,
    /// reinforcements, abilities), less refunds. Gifts to a teammate are not spending.
    #[serde(default)]
    pub manpower_spent: f32,
    #[serde(default)]
    pub munitions_spent: f32,
    #[serde(default)]
    pub fuel_spent: f32,
    /// Milestone 77 (BUG-434): the bank at the first tick sampled, so efficiency counts it.
    #[serde(default)]
    pub start_bank: [f32; 3],
    /// Milestone 77 (BUG-434): bank summed every tick (time-weighted float) and the ticks
    /// summed. Average float is `float_sum / float_ticks`.
    #[serde(default)]
    pub float_sum: [f64; 3],
    #[serde(default)]
    pub float_ticks: u64,
    /// Milestone 77 (BUG-434): the team's share of the map's points, summed per tick.
    #[serde(default)]
    pub territory_share_sum: f64,
    /// Milestone 77 (BUG-434): seconds the team held at least one enemy point cut off from
    /// its owner's supply.
    #[serde(default)]
    pub cutoff_secs: u32,
    /// Milestone 77 (BUG-434): enemy vehicles destroyed and own vehicles lost, by class.
    #[serde(default)]
    pub vehicles_destroyed: VehicleClassCounts,
    #[serde(default)]
    pub vehicles_lost: VehicleClassCounts,
    /// Milestone 77 (BUG-434): veterancy stars the player's squads earned.
    #[serde(default)]
    pub vet_stars_earned: u32,
    /// Milestone 77 (BUG-434): the tick the first vehicle arrived and the first enemy squad
    /// was wiped.
    #[serde(default)]
    pub first_vehicle_tick: Option<u64>,
    #[serde(default)]
    pub first_vehicle_name: String,
    #[serde(default)]
    pub first_wipe_tick: Option<u64>,
    /// Milestone 77 (BUG-434): the longest-lived veteran squad.
    #[serde(default)]
    pub longest_veteran: Option<VeteranSquadRecord>,
    /// Milestone 77 (BUG-434): orders issued (APM is this per minute of match time).
    #[serde(default)]
    pub commands_issued: u32,
    /// Milestone 77 (BUG-434, BUG-438): every purchase from `00:00`.
    #[serde(default)]
    pub build_order: Vec<BuildOrderEntry>,
}

impl PlayerMatchStats {
    /// Milestone 77: time-weighted average bank `[mp, mun, fuel]`.
    pub fn average_float(&self) -> [f32; 3] {
        if self.float_ticks == 0 {
            return [0.0; 3];
        }
        let n = self.float_ticks as f64;
        self.float_sum.map(|s| (s / n) as f32)
    }

    /// Milestone 77: the `0..=100` Float Score (lower unspent float is higher).
    pub fn float_score(&self) -> f32 {
        if self.float_ticks == 0 {
            return 100.0;
        }
        let [mp, mun, fuel] = self.average_float();
        float_score(mp, mun, fuel)
    }

    pub fn total_gathered(&self) -> f32 {
        self.manpower_gathered + self.munitions_gathered + self.fuel_gathered
    }

    pub fn total_spent(&self) -> f32 {
        self.manpower_spent + self.munitions_spent + self.fuel_spent
    }

    /// Milestone 77: spent as a share of what the player had to spend (starting bank plus
    /// gathered), `0..=100`.
    pub fn spending_efficiency_pct(&self) -> f32 {
        let available = self.total_gathered() + self.start_bank.iter().sum::<f32>();
        if available <= 1.0 {
            return 0.0;
        }
        (self.total_spent() / available * 100.0).clamp(0.0, 100.0)
    }

    /// Milestone 77: the team's average share of the map's points, `0..=100`.
    pub fn territory_pct(&self) -> f32 {
        if self.float_ticks == 0 {
            return 0.0;
        }
        ((self.territory_share_sum / self.float_ticks as f64) * 100.0) as f32
    }

    /// Milestone 77: orders per minute over `ticks` of match time.
    pub fn apm(&self, ticks: u64) -> f32 {
        let minutes = ticks as f32 / (crate::SIM_TICK_HZ as f32 * 60.0);
        if minutes <= 0.0 {
            0.0
        } else {
            self.commands_issued as f32 / minutes
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MatchStats {
    pub players: Vec<PlayerMatchStats>,
    pub timeline: Vec<TimelineEvent>,
    pub graph_samples: Vec<GraphSample>,
    /// Milestone 77 (BUG-434): the tick each squad took the field, for veteran lifetimes.
    #[serde(default)]
    pub squad_born: std::collections::BTreeMap<u32, u64>,
    /// Milestone 77: nesting depth of the command being applied (never saved), so a command
    /// that issues another is booked once.
    #[serde(skip)]
    #[doc(hidden)]
    pub command_depth: u8,
}

impl MatchStats {
    /// Count resources `player` earned (Milestone 74, BUG-399). The caller pays them out.
    pub(crate) fn note_gathered(&mut self, player: PlayerId, mp: f32, mun: f32, fuel: f32) {
        if let Some(p) = self.players.get_mut(player as usize) {
            p.manpower_gathered += mp.max(0.0);
            p.munitions_gathered += mun.max(0.0);
            p.fuel_gathered += fuel.max(0.0);
        }
    }
}

#[cfg(test)]
mod roster_tests {
    use super::*;
    use std::collections::HashSet;

    /// Retail multiplayer commanders per army, from the 2026-11-30 decode.
    const COMMANDERS_PER_ARMY: [(Faction, usize); 5] = [
        (Faction::Soviet, 21),
        (Faction::Wehrmacht, 20),
        (Faction::UsForces, 9),
        (Faction::Okw, 9),
        (Faction::British, 9),
    ];

    /// Retail multiplayer bulletins each army can slot; 48 rows serve two armies.
    const BULLETINS_PER_ARMY: [(Faction, usize); 5] = [
        (Faction::Soviet, 108),
        (Faction::Wehrmacht, 103),
        (Faction::UsForces, 71),
        (Faction::Okw, 58),
        (Faction::British, 40),
    ];

    /// Doctrine slots per army that this build has behavior for (of 5 per commander):
    /// every slot, through the doctrine engine.
    const AVAILABLE_SLOTS_PER_ARMY: [(Faction, usize); 5] = [
        (Faction::Soviet, 105),
        (Faction::Wehrmacht, 100),
        (Faction::UsForces, 45),
        (Faction::Okw, 45),
        (Faction::British, 45),
    ];

    #[test]
    fn commander_roster_is_filtered_by_army_with_stable_counts() {
        let mut seen = HashSet::new();
        for (faction, expected) in COMMANDERS_PER_ARMY {
            let roster = faction.commander_roster();
            assert_eq!(roster.len(), expected, "{faction:?}");
            for commander in &roster {
                assert_eq!(commander.faction, faction, "{}", commander.name);
                assert!(
                    commander
                        .rgd_path
                        .starts_with(&format!("attrib/commander/{}/", faction.code())),
                    "{}",
                    commander.rgd_path
                );
                assert!(seen.insert(commander.server_id), "{}", commander.name);
                assert!(!commander.name.is_empty() && !commander.portrait_icon.is_empty());
            }
        }
        assert_eq!(seen.len(), RETAIL_COMMANDERS.len());
        assert_eq!(RETAIL_COMMANDERS.len(), 68);
    }

    #[test]
    fn playable_commanders_lead_each_roster_and_round_trip() {
        for faction in Faction::all() {
            let defaults = faction.default_commanders();
            assert_eq!(faction.playable_commanders(), defaults.to_vec());
            let roster = faction.commander_roster();
            for (row, id) in roster.iter().zip(defaults) {
                assert_eq!(row.playable, Some(id));
                assert!(row.has_legacy_binding());
                assert_eq!(id.retail().rgd_path, row.rgd_path);
                assert_eq!(id.retail().faction, id.faction());
                assert_eq!(id.retail().portrait_icon, id.portrait_icon());
            }
            // The rest have no legacy binding but play through the doctrine engine.
            assert!(
                roster[defaults.len()..]
                    .iter()
                    .all(|row| !row.has_legacy_binding() && row.is_playable())
            );
            let names: Vec<_> = roster[defaults.len()..].iter().map(|r| r.name).collect();
            assert!(
                names.windows(2).all(|w| w[0] <= w[1]),
                "{faction:?} not by name"
            );
        }
        assert_eq!(
            RETAIL_COMMANDERS
                .iter()
                .filter(|c| c.has_legacy_binding())
                .count(),
            15
        );
        assert_eq!(
            RETAIL_COMMANDERS.iter().filter(|c| c.is_playable()).count(),
            68
        );
    }

    #[test]
    fn unsupported_slots_stay_explicitly_unavailable() {
        let mut total = 0;
        for (faction, expected) in AVAILABLE_SLOTS_PER_ARMY {
            let available: usize = faction
                .commander_roster()
                .iter()
                .map(|commander| commander.available_slots())
                .sum();
            assert_eq!(available, expected, "{faction:?}");
            total += available;
        }
        assert_eq!(total, 340);
        for commander in RETAIL_COMMANDERS {
            for slot in &commander.abilities {
                assert!(!slot.name.is_empty(), "{}", slot.rgd_path);
                assert!(slot.rgd_path.starts_with("attrib/commander_ability/"));
            }
            // A playable commander only shows a slot as working when its sim loadout has it.
            if let Some(id) = commander.playable {
                for kind in commander.abilities.iter().filter_map(|slot| slot.sim_kind) {
                    assert!(id.abilities().contains(&kind), "{id:?} {kind:?}");
                }
            }
        }
        // The two base commanders whose legacy loadout differs from retail still offer
        // all five retail slots through the doctrine engine.
        assert_eq!(CommanderId::CombinedArms.retail().available_slots(), 5);
        assert_eq!(CommanderId::ArmorCompany.retail().available_slots(), 5);
    }

    #[test]
    fn bulletin_roster_is_filtered_by_army_with_stable_counts() {
        let mut served = HashSet::new();
        for (faction, expected) in BULLETINS_PER_ARMY {
            let roster = faction.bulletin_roster();
            assert_eq!(roster.len(), expected, "{faction:?}");
            for bulletin in &roster {
                assert!(bulletin.serves(faction), "{}", bulletin.name);
                assert!(!bulletin.effect.is_empty(), "{}", bulletin.rgd_path);
                served.insert(bulletin.rgd_path);
            }
            let keys: Vec<_> = roster
                .iter()
                .map(|b| (b.category, b.name, b.server_id))
                .collect();
            assert!(
                keys.windows(2).all(|w| w[0] <= w[1]),
                "{faction:?} not sorted"
            );
        }
        assert_eq!(RETAIL_BULLETINS.len(), 332);
        assert_eq!(served.len(), RETAIL_BULLETINS.len());
        let ids: HashSet<_> = RETAIL_BULLETINS.iter().map(|b| b.server_id).collect();
        assert_eq!(ids.len(), RETAIL_BULLETINS.len());
        assert_eq!(
            RETAIL_BULLETINS
                .iter()
                .filter(|b| b.factions.len() == 2)
                .count(),
            48
        );
        // No retail bulletin has a sim effect yet.
        assert!(RETAIL_BULLETINS.iter().all(|b| !b.is_available()));
    }
}
