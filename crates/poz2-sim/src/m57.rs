//! Milestone 57 (BUG-121 .. BUG-133, BUG-140), simulation and map side.
//!
//! Every number here was read from the live retail archive (`AttribArchive.sga`, patch
//! 4.0.24336.0); the doc comment of each constant names its blueprint.
//!
//! - BUG-121: kit upgrades honour their retail `usage_and_display` gates
//!   ([`crate::SimWorld::upgrade_displayed`]); stock Riflemen lose the M1 carbine button and
//!   build retail sandbags, mines and fighting positions only with Riflemen Field Defenses.
//! - BUG-122: USF tank traps are Czech hedgehogs ([`HEDGEHOG_TANK_TRAP_RGM`]).
//! - BUG-123: map vehicle wrecks are listed for the renderer
//!   ([`crate::SimWorld::map_vehicle_props`]) and give retail-sized heavy cover.
//! - BUG-124 / BUG-131: the USF base posts stand from the start, inactive until their officer
//!   is dispatched ([`crate::SimWorld::usf_base_structures`]); the weapon rack stands at its
//!   pad once Weapon Racks is researched ([`crate::SimWorld::usf_weapon_rack`]).
//! - BUG-125 / BUG-130: the ambulance's heal area turns off when it is ordered to move, and it
//!   sends out no jogging medics; dismounted crews report what they are
//!   ([`crate::SimWorld::dismounted_crew_kind`]).
//! - BUG-126: the Major needs one post plus its mechanized unlock, or both posts
//!   ([`usf_major_requirement_met`]).
//! - BUG-127: paratroopers fall from the sky ([`crate::SimWorld::parachute_altitude_m`],
//!   [`crate::SimWorld::active_paratrooper_drops`]), land tighter beside a Pathfinder beacon
//!   and die landing on houses, rocks or trees.
//! - BUG-128: AT guns lay their barrel at the retail traverse and pivot before they move;
//!   tanks steer at their retail `rotation_rate`.
//! - BUG-129: the M8A1 HMC lobs HE shells on its retail arc at its retail cycle.
//! - BUG-132: the Sherman bulldozer barrier abilities need the dozer blade.
//! - BUG-140: the P-47 Rocket Strike loiters over a 50 m circle hunting vehicles
//!   ([`crate::SimWorld::active_loiter_strikes`]).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::m55::AircraftKind;
use crate::{
    ActiveGrenade, BuildingId, BuildingKind, BuildingTech, Faction, FieldDefenseKind,
    GrenadePayload, PlayerId, SIM_DT, SimWorld, Squad, SquadId, SquadRole, TeamId, TickerKind,
    WeaponStats, dist_sq, wrap_angle,
};

// ---------------------------------------------------------------------------------------
// BUG-122: Czech hedgehogs
// ---------------------------------------------------------------------------------------

/// `aef_tank_trap_mp` / `aef_tank_trap__construction__mp` animator
/// `environment\objects\defenses\metal\hedgehog_03\hedgehog_03` (500 HP, 30 s).
pub const HEDGEHOG_TANK_TRAP_RGM: &str =
    "data/art/environment/objects/defenses/metal/hedgehog_03/hedgehog_03.rgm";
/// `aef_tank_trap__construction__mp` `health_ext/hitpoints`.
pub const HEDGEHOG_TANK_TRAP_HP: f32 = 500.0;
/// `wg_sandbag_fence__construction__mp` animator `armies\west_german\structures\sandbag_fence`
/// (the Riflemen's sandbags, 240 HP, 90 s).
pub const RIFLEMEN_SANDBAG_RGM: &str =
    "data/art/armies/west_german/structures/sandbag_fence/sandbag_fence.rgm";

/// Retail model of a field defense `faction` builds, where it differs from the generic one
/// the renderer draws for its kind. US Forces tank traps are Czech hedgehogs, not the Soviet
/// concrete teeth.
pub fn field_defense_art_rgm(faction: Faction, kind: FieldDefenseKind) -> Option<&'static str> {
    match (faction, kind) {
        (Faction::UsForces, FieldDefenseKind::TankTrap) => Some(HEDGEHOG_TANK_TRAP_RGM),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// BUG-126: the Battalion Command Post
// ---------------------------------------------------------------------------------------

/// Retail `major_dispatched_upgrade_mp` requirement (190 MP / 120 F, 60 s): any of
/// Lieutenant and Captain; Lieutenant and Mechanized Platoon (`platoon_command_unlock_mp`);
/// Captain and Mechanized Company (`company_command_unlock_mp`).
pub fn usf_major_requirement_met(has: impl Fn(BuildingTech) -> bool) -> bool {
    use BuildingTech as T;
    let lt = has(T::UsfActivatePlatoon);
    let cpt = has(T::UsfActivateCompany);
    (lt && cpt) || (lt && has(T::UsfMechanizedPlatoon)) || (cpt && has(T::UsfMechanizedCompany))
}

// ---------------------------------------------------------------------------------------
// BUG-132: spawn markers
// ---------------------------------------------------------------------------------------

/// Squad marker the Sherman barrier abilities need (`sherman_bulldozer_construct_barrier_mp`,
/// `sherman_bulldozer_destroy_barrier_mp`). Granted by `m4a3_sherman_bulldozer_mp`'s spawn
/// actions or the `sherman_dozer_blade_mp` entity upgrade (50 MP / 20 F, needs
/// `sherman_assault_kit`); a stock M4A3 carries neither.
pub const DOZER_MARKER: &str = "dozer_upgrade_item_mp";
/// The entity upgrade that fits a dozer blade on a stock Sherman.
pub const DOZER_BLADE_UPGRADE: &str = "sherman_dozer_blade_mp";

/// Whether a `squad:` marker the kit does not list is met by `sq`: `Some` for markers only
/// some blueprints carry, `None` for the rest (they count as met).
pub fn spawn_marker_met(sq: &Squad, marker: &str, fitted: bool) -> Option<bool> {
    // Milestone 72 (BUG-361): the Sturmtiger's Reload button is for an empty tube.
    if marker == crate::m72_orders::STURMTIGER_EMPTY {
        return Some(fitted);
    }
    (marker == DOZER_MARKER).then(|| {
        fitted
            || sq.retail_squad.contains("bulldozer")
            || sq
                .installed_upgrades
                .iter()
                .any(|u| u == DOZER_BLADE_UPGRADE)
    })
}

// ---------------------------------------------------------------------------------------
// BUG-128: AT guns
// ---------------------------------------------------------------------------------------

/// A towed gun pointing more than this far off its path pivots in place before it moves.
pub const AT_GUN_PIVOT_BEFORE_MOVE_RAD: f32 = 30.0 * std::f32::consts::PI / 180.0;
/// `75mm_pak_40_mp` `weapon_bag/fire/fire_cone_angle` (deg): the barrel must point within
/// this of the target to fire.
pub const AT_GUN_FIRE_CONE_DEG: f32 = 5.0;
/// `75mm_pak_40_mp` `tracking/speed_horizontal` (deg/s), for guns the archive gave none.
pub const AT_GUN_DEFAULT_TRAVERSE_DEG: f32 = 14.0;

/// Whether a moving towed gun this far (`yaw_delta`, rad) off its path must pivot first.
pub fn at_gun_must_pivot(yaw_delta: f32) -> bool {
    yaw_delta.abs() > AT_GUN_PIVOT_BEFORE_MOVE_RAD
}

/// Lay an AT gun's barrel toward `to_target_yaw` across its arc at the retail traverse.
/// Returns whether it points within [`AT_GUN_FIRE_CONE_DEG`] of the target.
pub fn traverse_at_gun(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        AT_GUN_DEFAULT_TRAVERSE_DEG
    };
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= AT_GUN_FIRE_CONE_DEG.to_radians()
}

// ---------------------------------------------------------------------------------------
// BUG-129: M8A1 HMC
// ---------------------------------------------------------------------------------------

/// `m8a1_hmc_m3_75mm_direct_mp`: the M8A1's auto-fire howitzer (reload 3.5-3.65 s, wind-up
/// 0.6, wind-down 1.0, damage 100, AoE 3 m, range 10-50 m).
pub const M8_HOWITZER_WEAPON_STEM: &str = "m8a1_hmc_m3_75mm_direct_mp";
/// `m8a1_hmc_he_75mm_shell_mp`: speed 29 m/s, fall 40 m/s², +0.2 m/s per metre of range.
pub const M8_SHELL_PROJECTILE: &str = "m8a1_hmc_he_75mm_shell_mp";

/// Whether `w` is the M8A1's auto-fire howitzer.
pub fn is_m8_howitzer_weapon(w: &WeaponStats) -> bool {
    w.weapon_stem == M8_HOWITZER_WEAPON_STEM
        || w.projectile_stem.eq_ignore_ascii_case(M8_SHELL_PROJECTILE)
        || w.name
            .to_ascii_lowercase()
            .contains("howitzer auto-fire (hmc)")
}

/// The M8A1 shell's arc when the archive is not at hand (the projectile's retail values).
const M8_ARC_OFFLINE: crate::m49::ArtilleryArc = crate::m49::ArtilleryArc {
    speed: 29.0,
    gravity: 40.0,
    speed_per_m: 0.2,
    speed_increment: 1.0,
    high_angle: true,
};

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

// ---------------------------------------------------------------------------------------
// BUG-124 / BUG-131: the USF base
// ---------------------------------------------------------------------------------------

/// The USF base's retail structures: `(building kind, ebps stem, model, hit points)`.
/// The HQ is `rifle_command_mp`; the three posts stand inactive (`physical_state`
/// `inactive`) until `lieutenant/captain/major_dispatched_upgrade_mp` turns them `active`.
pub const USF_BASE_STRUCTURES: [(BuildingKind, &str, &str, f32); 4] = [
    (
        BuildingKind::Hq,
        "rifle_command_mp",
        "data/art/armies/aef/structures/aef_base_building_1/aef_base_building_1.rgm",
        1500.0,
    ),
    (
        BuildingKind::Barracks,
        "armored_rifle_command_mp",
        "data/art/armies/aef/structures/aef_base_building_3/aef_base_building_3.rgm",
        2000.0,
    ),
    (
        BuildingKind::SupportDepot,
        "company_weapons_pool_mp",
        "data/art/armies/aef/structures/aef_base_building_2/aef_base_building_2.rgm",
        1500.0,
    ),
    (
        BuildingKind::MotorPool,
        "armor_command_mp",
        "data/art/armies/aef/structures/aef_base_building_4/aef_base_building_4.rgm",
        2000.0,
    ),
];
/// `aef_weapon_rack_bazooka_mp` / `aef_weapon_rack_browning_automatic_rifle_mp` model.
pub const USF_WEAPON_RACK_RGM: &str =
    "data/art/armies/aef/structures/aef_weapon_rack/aef_weapon_rack.rgm";
/// Slot items the USF rack hands out (`m1918_browning_automatic_rifle`, `m9_bazooka`).
pub const USF_WEAPON_RACK_ITEMS: [&str; 2] = ["bar_rack_pickup", "bazooka_rack_pickup"];

/// One USF base structure as the renderer draws it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsfBaseStructure {
    pub owner: PlayerId,
    pub kind: BuildingKind,
    pub ebp: &'static str,
    pub rgm: &'static str,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Retail `physical_state`: `false` until its officer is dispatched (the HQ is always
    /// active).
    pub active: bool,
    pub hp: f32,
    pub max_hp: f32,
    /// The sim building behind it once active (always for the HQ).
    pub building_id: Option<BuildingId>,
}

/// The USF weapon rack at the base.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsfWeaponRackView {
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Standing (Weapon Racks researched): squads within [`crate::WEAPON_RACK_RADIUS_M`] pick up.
    pub built: bool,
    /// 0 .. 1 while the research runs.
    pub progress: f32,
    pub rgm: &'static str,
}

// ---------------------------------------------------------------------------------------
// BUG-127: paratroopers
// ---------------------------------------------------------------------------------------

/// `paratroopers_paradrop_mp` `paradrop_action/drop_height` (m).
pub const PARADROP_DROP_HEIGHT_M: f32 = 40.0;
/// `paradrop_action/entity_height_scatter` (20 m): soldiers leave the plane up to a quarter of
/// it above or below the drop height (35-45 m).
pub const PARADROP_HEIGHT_SCATTER_M: f32 = 20.0;
/// `paratrooper_mp` `paradrop_ext/drop_speed` (m/s).
pub const PARADROP_DROP_SPEED_MPS: f32 = 6.0;
/// `paradrop_action/group_landing_scatter_radius` (m).
pub const PARADROP_GROUP_SCATTER_M: f32 = 12.0;
/// `group_landing_scatter_addition/additional_scatter_near_entity` near an `airborne_beacon_mp`.
pub const PARADROP_BEACON_SCATTER_ADD_M: f32 = -11.9;
/// `scatter_type_line/length` (m): soldiers come down along the plane's line.
pub const PARADROP_LINE_LENGTH_M: f32 = 25.0;
/// Spacing (m) along the line beside a beacon: the stick lands as a squad.
pub const PARADROP_BEACON_SPACING_M: f32 = 2.0;
/// A soldier landing this close to a tree trunk is killed.
pub const PARADROP_TREE_HAZARD_M: f32 = 1.2;

/// One soldier under his parachute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParachuteModel {
    /// Index into the squad's soldiers when the drop began.
    pub model_index: usize,
    pub start_altitude_m: f32,
    /// Landing spot (world).
    pub land_x: f32,
    pub land_z: f32,
    /// Seconds from release to touchdown.
    pub fall_secs: f32,
    /// He lands on a house, rock or tree and dies.
    pub doomed: bool,
}

/// A squad of paratroopers coming down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParatrooperDrop {
    pub squad_id: SquadId,
    pub team: TeamId,
    /// Where the stick was aimed and the group's landing centre.
    pub target_x: f32,
    pub target_z: f32,
    pub centre_x: f32,
    pub centre_z: f32,
    /// The plane's heading along which the stick is spread (`atan2(dx, dz)`).
    pub heading: f32,
    pub near_beacon: bool,
    pub elapsed_secs: f32,
    pub models: Vec<ParachuteModel>,
}

impl ParatrooperDrop {
    /// Altitude (m) of soldier `i` now; `None` once he is down.
    pub fn altitude_of(&self, i: usize) -> Option<f32> {
        let m = self.models.iter().find(|m| m.model_index == i)?;
        (self.elapsed_secs < m.fall_secs)
            .then(|| m.start_altitude_m * (1.0 - self.elapsed_secs / m.fall_secs.max(0.01)))
    }

    fn done(&self) -> bool {
        self.models.iter().all(|m| self.elapsed_secs >= m.fall_secs)
    }
}

// ---------------------------------------------------------------------------------------
// BUG-140: loiter strikes
// ---------------------------------------------------------------------------------------

/// One retail loitering air strike (`air_strike_action` with `loiter_info`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoiterStrikeSpec {
    /// `attrib/abilities/**` stem.
    pub ability: &'static str,
    pub aircraft: AircraftKind,
    /// `loiter_info/loiter_area_radius` (m), also `ui_reticule_radius`.
    pub radius_m: f32,
    /// Per plane: `(delay before it arrives, loiter_time_sec)`.
    pub planes: [(f32, f32); 2],
    /// `attack_info/attacks_per_aircraft`.
    pub attacks_per_plane: u8,
    /// `attack_info/delay_between_attack` (s).
    pub attack_gap_secs: f32,
    /// Rockets per pass: 2 hardpoints x `burst/duration` 3 s x `rate_of_fire` 1.
    pub rockets_per_pass: u8,
    /// Seconds between two rockets of one pass.
    pub rocket_gap_secs: f32,
    /// `p47_rockets` `damage` and `area_effect/area_info/radius`.
    pub rocket_damage: f32,
    pub rocket_radius_m: f32,
    /// Flight of a rocket from release to impact (`p47_rocket` speed 30+, about 2 s).
    pub rocket_flight_secs: f32,
    /// Orbit speed (m/s) of the loitering plane.
    pub orbit_speed_mps: f32,
}

/// `p47_rocket_attack`: two P-47s (6.0 s and 9.5 s after the click) loiter 25 / 23 s over a
/// 50 m circle and make up to three rocket passes each, 8 s apart, on enemy vehicles.
pub const P47_ROCKET_LOITER: LoiterStrikeSpec = LoiterStrikeSpec {
    ability: "p47_rocket_attack",
    aircraft: AircraftKind::P47,
    radius_m: 50.0,
    planes: [(6.0, 25.0), (9.5, 23.0)],
    attacks_per_plane: 3,
    attack_gap_secs: 8.0,
    rockets_per_pass: 6,
    rocket_gap_secs: 0.5,
    rocket_damage: 65.0,
    rocket_radius_m: 6.0,
    rocket_flight_secs: 1.6,
    orbit_speed_mps: 45.0,
};

/// Retail P-47 rocket model (`p47_rocket` animator).
pub const P47_ROCKET_RGM: &str =
    "data/art/armies/aef/projectiles/aef_p47_rocket/aef_p47_rocket.rgm";
/// Retail P-47 Thunderbolt model (`p47_rockets` animator).
pub const P47_THUNDERBOLT_RGM: &str =
    "data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt.rgm";

pub const LOITER_STRIKES: &[LoiterStrikeSpec] = &[P47_ROCKET_LOITER];

/// The loiter strike an ability stem or `.rgd` path casts.
pub fn loiter_strike(ability: &str) -> Option<&'static LoiterStrikeSpec> {
    let stem = ability
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(ability)
        .trim_end_matches(".rgd");
    LOITER_STRIKES.iter().find(|s| s.ability == stem)
}

/// Circle radius (m), aircraft and orbit speed (m/s) of a loitering strike.
fn circle_of(ability: &str) -> Option<(f32, AircraftKind, f32)> {
    if let Some(s) = loiter_strike(ability) {
        return Some((s.radius_m, s.aircraft, s.orbit_speed_mps));
    }
    let plan = crate::m72_commander::air_plan(ability)?;
    Some((
        plan.radius,
        plan.sorties.first()?.aircraft,
        P47_ROCKET_LOITER.orbit_speed_mps,
    ))
}

/// Radius (m) of the circle a loitering strike patrols, for the targeting reticule.
///
/// The strikes of [`crate::m72_commander::AIR_PLANS`] included.
pub fn ability_loiter_radius(ability: &str) -> Option<f32> {
    loiter_strike(ability)
        .map(|s| s.radius_m)
        .or_else(|| crate::m72_commander::air_plan(ability).map(|p| p.radius))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterPlane {
    pub arrive_secs: f32,
    pub leave_secs: f32,
    pub attacks_left: u8,
    pub next_attack_secs: f32,
    /// Orbit angle (rad) around the centre.
    pub orbit: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterStrike {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub ability: String,
    pub name: String,
    pub x: f32,
    pub z: f32,
    pub elapsed_secs: f32,
    pub planes: Vec<LoiterPlane>,
}

/// A loiter strike for the client: its circle, time left and planes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterStrikeView {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub ability: String,
    pub aircraft_kind: AircraftKind,
    pub center_x: f32,
    pub center_z: f32,
    pub radius: f32,
    /// Seconds until the last plane leaves.
    pub remaining_secs: f32,
    /// `(x, z, heading)` of each plane over the circle now.
    pub planes: Vec<(f32, f32, f32)>,
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M57State {
    pub drops: Vec<ParatrooperDrop>,
    pub loiters: Vec<LoiterStrike>,
    /// Grenade ids that are P-47 rockets (for their look).
    pub loiter_rockets: BTreeSet<u32>,
    /// Ambulances whose heal area was on last tick.
    pub healing_ambulances: BTreeSet<SquadId>,
    pub next_loiter_id: u32,
    /// Milestone 85 (BUG-617): where the men under parachutes are sent, put aside while the
    /// others move; empty between two ticks.
    #[serde(skip)]
    held: Vec<HeldRoute>,
}

/// A squad, its `target_pos` and its `waypoints`.
type HeldRoute = (SquadId, Option<(f32, f32)>, Vec<(f32, f32)>);

fn is_tree_stem(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let stem = n.rsplit(['/', '\\']).next().unwrap_or(&n);
    if [
        "stump",
        "log",
        "bush",
        "hedge",
        "branch",
        "leaves",
        "fallen",
        "trunk_pile",
    ]
    .iter()
    .any(|k| stem.contains(k))
    {
        return false;
    }
    [
        "tree", "oak", "pine", "birch", "spruce", "fir_", "poplar", "willow", "elm_", "beech",
        "linden", "maple", "chestnut", "larch", "aspen",
    ]
    .iter()
    .any(|k| stem.contains(k))
}

impl SimWorld {
    // ---- BUG-123 -----------------------------------------------------------------------

    /// Every vehicle wreck and parked vehicle the map places that still stands
    /// (General Mud: seven Panzer IV and two Sherman wrecks, seven Soviet trucks), with its
    /// retail model, footprint and hit points.
    pub fn map_vehicle_props(&self) -> Vec<poz2_map::MapVehicleProp> {
        self.map
            .map_vehicle_props()
            .into_iter()
            .filter(|p| !self.destroyed_props.contains(&p.entity_id))
            .collect()
    }

    // ---- BUG-124 / BUG-131 -------------------------------------------------------------

    /// The USF base of `player_id`: the HQ and the three command posts, which stand from the
    /// start and turn active when their officer is dispatched. Empty for other armies.
    pub fn usf_base_structures(&self, player_id: PlayerId) -> Vec<UsfBaseStructure> {
        let Some(p) = self
            .players
            .get(player_id as usize)
            .filter(|p| p.faction == Faction::UsForces)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (kind, ebp, rgm, retail_hp) in USF_BASE_STRUCTURES {
            let building = self
                .buildings
                .iter()
                .find(|b| b.owner == player_id && b.kind == kind);
            if kind == BuildingKind::Hq {
                let (x, z, yaw, hp, max_hp, id) = building
                    .map(|b| (b.x, b.z, b.yaw, b.hp, b.max_hp, Some(b.id)))
                    .unwrap_or((p.hq_x, p.hq_z, 0.0, 0.0, retail_hp, None));
                out.push(UsfBaseStructure {
                    owner: player_id,
                    kind,
                    ebp,
                    rgm,
                    x,
                    z,
                    yaw,
                    active: id.is_some() && hp > 0.0,
                    hp,
                    max_hp,
                    building_id: id,
                });
                continue;
            }
            let module = self.base_modules.iter().find(|m| {
                m.owner == player_id
                    && m.kind.building() == Some(kind)
                    && m.kind.faction() == Faction::UsForces
            });
            let Some(m) = module else { continue };
            let (x, z, yaw) = building
                .map(|b| (b.x, b.z, b.yaw))
                .unwrap_or((m.x, m.z, m.yaw));
            let active = building.is_some_and(|b| b.is_complete() && b.hp > 0.0);
            out.push(UsfBaseStructure {
                owner: player_id,
                kind,
                ebp,
                rgm,
                x,
                z,
                yaw,
                active,
                hp: building.map_or(retail_hp, |b| b.hp),
                max_hp: building.map_or(retail_hp, |b| b.max_hp),
                building_id: building.map(|b| b.id),
            });
        }
        out
    }

    /// The USF weapon rack of `player_id` (its pad beside the HQ), standing once Weapon
    /// Racks is researched.
    pub fn usf_weapon_rack(&self, player_id: PlayerId) -> Option<UsfWeaponRackView> {
        let m = self.base_modules.iter().find(|m| {
            m.owner == player_id && m.kind == crate::m22::BaseModuleKind::UsfWeaponRack
        })?;
        Some(UsfWeaponRackView {
            owner: player_id,
            x: m.x,
            z: m.z,
            yaw: m.yaw,
            built: m.is_functional(),
            progress: m.progress,
            rgm: USF_WEAPON_RACK_RGM,
        })
    }

    /// Whether `(x, z)` is within pickup reach of `player_id`'s standing weapon rack.
    pub(crate) fn near_usf_weapon_rack(&self, player_id: PlayerId, x: f32, z: f32) -> bool {
        let r2 = crate::WEAPON_RACK_RADIUS_M * crate::WEAPON_RACK_RADIUS_M;
        self.base_modules.iter().any(|m| {
            m.owner == player_id
                && matches!(
                    m.kind,
                    crate::m22::BaseModuleKind::UsfWeaponRack
                        | crate::m22::BaseModuleKind::BritishWeaponRack
                )
                && m.is_functional()
                && dist_sq(m.x, m.z, x, z) <= r2
        })
    }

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

    // ---- BUG-127 -----------------------------------------------------------------------

    /// Altitude (m) of soldier `model_idx` of `squad_id` under his parachute; `None` once
    /// he is on the ground (or the squad is not dropping).
    pub fn parachute_altitude_m(&self, squad_id: SquadId, model_idx: usize) -> Option<f32> {
        self.m57
            .drops
            .iter()
            .find(|d| d.squad_id == squad_id)?
            .altitude_of(model_idx)
    }

    /// Paratrooper squads still coming down.
    pub fn active_paratrooper_drops(&self) -> &[ParatrooperDrop] {
        &self.m57.drops
    }

    /// Whether `squad_id` is still under its parachutes (it cannot move or fire).
    pub fn is_paradropping(&self, squad_id: SquadId) -> bool {
        self.m57.drops.iter().any(|d| d.squad_id == squad_id)
    }

    /// The soldiers of a freshly spawned airborne squad `sid` leave the plane over
    /// `(x, z)`: each gets a height, a fall time at the retail drop speed and a landing spot
    /// along the plane's line, tight beside a Pathfinder beacon.
    pub(crate) fn m57_begin_paradrop(&mut self, sid: SquadId, x: f32, z: f32) {
        let Some((owner, team, models, hx, hz)) = self.squads.get(&sid).map(|s| {
            let hq = self
                .players
                .get(s.owner as usize)
                .map(|p| (p.hq_x, p.hq_z))
                .unwrap_or((0.0, 0.0));
            (s.owner, s.team, s.models as usize, hq.0, hq.1)
        }) else {
            return;
        };
        if models == 0 {
            return;
        }
        let near_beacon = self.radio_beacons.iter().any(|b| {
            b.owner == owner
                && b.is_built()
                && dist_sq(b.x, b.z, x, z) <= PARADROP_GROUP_SCATTER_M * PARADROP_GROUP_SCATTER_M
        });
        let group_r = if near_beacon {
            (PARADROP_GROUP_SCATTER_M + PARADROP_BEACON_SCATTER_ADD_M).max(0.0)
        } else {
            PARADROP_GROUP_SCATTER_M
        };
        let (ur, ua) = (self.next_rand_f32(), self.next_rand_f32());
        let r = group_r * ur.sqrt();
        let a = ua * std::f32::consts::TAU;
        let (cx, cz) = (x + r * a.sin(), z + r * a.cos());
        // The plane flies in from the owner's base side.
        let heading = (x - hx).atan2(z - hz);
        let (fx, fz) = (heading.sin(), heading.cos());
        let line = if near_beacon {
            PARADROP_BEACON_SPACING_M * (models.saturating_sub(1)) as f32
        } else {
            PARADROP_LINE_LENGTH_M
        };
        let trees: Vec<(f32, f32)> = self
            .map
            .placed_entities
            .iter()
            .filter(|e| {
                dist_sq(e.pos[0], e.pos[2], cx, cz) <= (line + 6.0).powi(2)
                    && is_tree_stem(&e.ebp_name)
            })
            .map(|e| (e.pos[0], e.pos[2]))
            .collect();
        let mut drop_models = Vec::with_capacity(models);
        for i in 0..models {
            let t = if models > 1 {
                i as f32 / (models - 1) as f32 - 0.5
            } else {
                0.0
            };
            let side = (self.next_rand_f32() - 0.5) * if near_beacon { 1.0 } else { 3.0 };
            let land_x = cx + fx * t * line + fz * side;
            let land_z = cz + fz * t * line - fx * side;
            let alt = PARADROP_DROP_HEIGHT_M
                + (self.next_rand_f32() - 0.5) * PARADROP_HEIGHT_SCATTER_M * 0.5;
            let blocked = self.nav.is_blocked_world(land_x, land_z)
                || self.nav.is_house_world(land_x, land_z);
            let on_tree = trees.iter().any(|&(tx, tz)| {
                dist_sq(tx, tz, land_x, land_z) <= PARADROP_TREE_HAZARD_M * PARADROP_TREE_HAZARD_M
            });
            drop_models.push(ParachuteModel {
                model_index: i,
                start_altitude_m: alt,
                land_x,
                land_z,
                fall_secs: alt / PARADROP_DROP_SPEED_MPS,
                doomed: blocked || on_tree,
            });
        }
        if let Some(sq) = self.squads.get_mut(&sid) {
            sq.x = cx;
            sq.z = cz;
            sq.facing_yaw = heading;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.cur_speed = 0.0;
            for m in &drop_models {
                if let Some(slot) = sq.slot_offsets.get_mut(m.model_index) {
                    *slot = (m.land_x - cx, m.land_z - cz);
                }
                if let Some(slot) = sq.slot_goal_offsets.get_mut(m.model_index) {
                    *slot = (m.land_x - cx, m.land_z - cz);
                }
            }
        }
        self.m57.drops.push(ParatrooperDrop {
            squad_id: sid,
            team,
            target_x: x,
            target_z: z,
            centre_x: cx,
            centre_z: cz,
            heading,
            near_beacon,
            elapsed_secs: 0.0,
            models: drop_models,
        });
    }

    fn step_m57_paradrops(&mut self) {
        let mut landed_deaths: Vec<(SquadId, Vec<usize>, f32, f32)> = Vec::new();
        for d in &mut self.m57.drops {
            let before = d.elapsed_secs;
            d.elapsed_secs += SIM_DT;
            let mut dead: Vec<usize> = d
                .models
                .iter()
                .filter(|m| m.doomed && before < m.fall_secs && d.elapsed_secs >= m.fall_secs)
                .map(|m| m.model_index)
                .collect();
            if !dead.is_empty() {
                dead.sort_unstable();
                landed_deaths.push((d.squad_id, dead, d.centre_x, d.centre_z));
            }
        }
        for (sid, dead, x, z) in landed_deaths {
            if let Some(sq) = self.squads.get_mut(&sid) {
                // Remove from the back so the earlier indices stay valid.
                for &i in dead.iter().rev() {
                    crate::kill_model_at(sq, i);
                }
            }
            self.push_ticker(x, z, "PARATROOPER LOST ON LANDING", TickerKind::Critical);
            // The survivors' indices shift down past each death.
            if let Some(d) = self.m57.drops.iter_mut().find(|d| d.squad_id == sid) {
                for m in &mut d.models {
                    let shift = dead.iter().filter(|&&k| k < m.model_index).count();
                    if dead.contains(&m.model_index) {
                        m.model_index = usize::MAX;
                    } else {
                        m.model_index -= shift;
                    }
                }
                d.models.retain(|m| m.model_index != usize::MAX);
            }
        }
        let squads = &self.squads;
        self.m57
            .drops
            .retain(|d| !d.done() && squads.get(&d.squad_id).is_some_and(|s| s.models > 0));
    }

    // ---- BUG-129 -----------------------------------------------------------------------

    /// The M8A1 lobs one HE shell at `(tx, tz)`: retail scatter, retail arc, burst on landing.
    pub(crate) fn m57_fire_howitzer_shell(
        &mut self,
        attacker: &Squad,
        attacker_id: SquadId,
        tx: f32,
        tz: f32,
    ) {
        let (u_lat, u_depth) = (self.next_rand_f32(), self.next_rand_f32());
        let (land_x, land_z) = attacker
            .weapon
            .scatter_point(attacker.x, attacker.z, tx, tz, u_lat, u_depth)
            .map(|(px, pz)| {
                (
                    tx + (px - tx) * attacker.bulletin_mods.scatter,
                    tz + (pz - tz) * attacker.bulletin_mods.scatter,
                )
            })
            .unwrap_or((tx + (u_lat - 0.5) * 3.0, tz + (u_depth - 0.5) * 3.0));
        let dist = dist_sq(attacker.x, attacker.z, land_x, land_z).sqrt();
        let mut arc = self
            .retail_projectile_arc(M8_SHELL_PROJECTILE)
            .unwrap_or(M8_ARC_OFFLINE);
        // Retail `firing_angle_type` 2 lobs the shell over cover: the high solution.
        arc.high_angle = true;
        let flight = arc.flight_secs(dist).clamp(0.4, 4.0);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let damage = attacker.weapon.damage.max(1.0);
        let radius = attacker.weapon.aoe_radius.max(1.0);
        self.grenades.push(ActiveGrenade {
            id,
            owner_team: attacker.team,
            start_x: attacker.x,
            start_z: attacker.z,
            target_x: land_x,
            target_z: land_z,
            fuse_total: flight,
            fuse_remaining: flight,
            payload: GrenadePayload::Shell {
                radius_dm: (radius * 10.0).round() as u16,
                damage: damage.round().min(f32::from(u16::MAX)) as u16,
            },
            source_player: attacker.owner,
            source_name: attacker.display_name.clone(),
            source_role: attacker.role,
            source_mortar: true,
            source_squad: Some(attacker_id),
        });
        self.m53.shell_arcs.insert(
            id,
            crate::m53::ShellArc {
                grenade_id: id,
                projectile_stem: M8_SHELL_PROJECTILE.to_string(),
                from: (attacker.x, attacker.z),
                to: (land_x, land_z),
                flight_secs: flight,
                apex_m: crate::m53::arc_apex_m(&arc, dist),
                low_angle: false,
            },
        );
        if let Some(a) = self.squads.get_mut(&attacker_id) {
            a.last_combat_tick = Some(self.tick);
        }
    }

    // ---- BUG-140 -----------------------------------------------------------------------

    /// Start a loiter strike when `row` casts one. Returns whether it did.
    pub(crate) fn m57_try_loiter_strike(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        row: &crate::doctrine::DoctrineAbility,
        name: &str,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(spec) = row
            .abilities
            .iter()
            .find_map(|a| loiter_strike(a))
            .or_else(|| loiter_strike(row.rgd_path))
        else {
            return false;
        };
        self.m57_start_loiter(player_id, team, spec, name, x, z);
        true
    }

    pub(crate) fn m57_start_loiter(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        spec: &LoiterStrikeSpec,
        name: &str,
        x: f32,
        z: f32,
    ) {
        let id = self.m57.next_loiter_id;
        self.m57.next_loiter_id += 1;
        let planes = spec
            .planes
            .iter()
            .enumerate()
            .map(|(i, &(arrive, loiter))| LoiterPlane {
                arrive_secs: arrive,
                leave_secs: arrive + loiter,
                attacks_left: spec.attacks_per_plane,
                next_attack_secs: arrive,
                orbit: i as f32 * std::f32::consts::PI,
            })
            .collect();
        self.m57.loiters.push(LoiterStrike {
            id,
            owner: player_id,
            team,
            ability: spec.ability.to_string(),
            name: name.to_string(),
            x,
            z,
            elapsed_secs: 0.0,
            planes,
        });
        self.push_ticker(x, z, name.to_uppercase(), TickerKind::Critical);
    }

    /// Loitering air strikes over the battlefield now.
    pub fn active_loiter_strikes(&self) -> Vec<LoiterStrikeView> {
        self.m57
            .loiters
            .iter()
            .filter_map(|l| {
                let (radius, aircraft, _) = circle_of(&l.ability)?;
                let leave = l.planes.iter().map(|p| p.leave_secs).fold(0.0, f32::max);
                let planes = l
                    .planes
                    .iter()
                    .filter(|p| l.elapsed_secs >= p.arrive_secs && l.elapsed_secs < p.leave_secs)
                    .map(|p| {
                        let r = radius * 0.8;
                        let (px, pz) = (l.x + r * p.orbit.sin(), l.z + r * p.orbit.cos());
                        // Flying counter-clockwise: the heading is the orbit tangent.
                        (px, pz, wrap_angle(p.orbit + std::f32::consts::FRAC_PI_2))
                    })
                    .collect();
                Some(LoiterStrikeView {
                    id: l.id,
                    owner: l.owner,
                    team: l.team,
                    ability: l.ability.clone(),
                    aircraft_kind: aircraft,
                    center_x: l.x,
                    center_z: l.z,
                    radius,
                    remaining_secs: (leave - l.elapsed_secs).max(0.0),
                    planes,
                })
            })
            .collect()
    }

    /// Whether grenade `grenade_id` is a loitering plane's rocket.
    pub fn is_loiter_rocket(&self, grenade_id: u32) -> bool {
        self.m57.loiter_rockets.contains(&grenade_id)
    }

    fn step_m57_loiters(&mut self) {
        let mut passes: Vec<(usize, usize, f32, f32)> = Vec::new();
        for (li, l) in self.m57.loiters.iter_mut().enumerate() {
            l.elapsed_secs += SIM_DT;
            let Some((radius, _, speed)) = circle_of(&l.ability) else {
                continue;
            };
            let r = radius * 0.8;
            for (pi, p) in l.planes.iter_mut().enumerate() {
                if l.elapsed_secs < p.arrive_secs || l.elapsed_secs >= p.leave_secs {
                    continue;
                }
                p.orbit = wrap_angle(p.orbit + speed / r.max(1.0) * SIM_DT);
                if p.attacks_left > 0 && l.elapsed_secs >= p.next_attack_secs {
                    passes.push((li, pi, l.x, l.z));
                }
            }
        }
        for (li, pi, cx, cz) in passes {
            if let Some(plan) = crate::m72_commander::air_plan(&self.m57.loiters[li].ability) {
                self.m72_air_pass(li, pi, plan);
                continue;
            }
            let (team, owner, name, spec) = {
                let l = &self.m57.loiters[li];
                let Some(spec) = loiter_strike(&l.ability) else {
                    continue;
                };
                (l.team, l.owner, l.name.clone(), *spec)
            };
            // `search_attack_target`: the nearest enemy vehicle inside the circle.
            let target = self
                .squads
                .values()
                .filter(|s| {
                    s.team != team
                        && s.models > 0
                        && s.role.is_vehicle()
                        && s.boarded_in.is_none()
                        && dist_sq(s.x, s.z, cx, cz) <= spec.radius_m * spec.radius_m
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, cx, cz)
                        .total_cmp(&dist_sq(b.x, b.z, cx, cz))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| {
                    (
                        s.x,
                        s.z,
                        s.facing_yaw.sin() * s.cur_speed,
                        s.facing_yaw.cos() * s.cur_speed,
                    )
                });
            let Some((tx, tz, vx, vz)) = target else {
                // Nothing to hunt: look again in a second.
                self.m57.loiters[li].planes[pi].next_attack_secs += 1.0;
                continue;
            };
            {
                let p = &mut self.m57.loiters[li].planes[pi];
                p.attacks_left -= 1;
                p.next_attack_secs += spec.attack_gap_secs;
            }
            let (px, pz) = {
                let p = &self.m57.loiters[li].planes[pi];
                let r = spec.radius_m * 0.8;
                (cx + r * p.orbit.sin(), cz + r * p.orbit.cos())
            };
            for k in 0..spec.rockets_per_pass {
                let lead = spec.rocket_flight_secs + k as f32 * spec.rocket_gap_secs;
                let (sx, sz) = (
                    (self.next_rand_f32() - 0.5) * 3.0,
                    (self.next_rand_f32() - 0.5) * 3.0,
                );
                let id = self.next_fx_id;
                self.next_fx_id += 1;
                self.grenades.push(ActiveGrenade {
                    id,
                    owner_team: team,
                    start_x: px,
                    start_z: pz,
                    target_x: tx + vx * lead + sx,
                    target_z: tz + vz * lead + sz,
                    fuse_total: lead,
                    fuse_remaining: lead,
                    payload: GrenadePayload::Shell {
                        radius_dm: (spec.rocket_radius_m * 10.0).round() as u16,
                        damage: spec.rocket_damage.round() as u16,
                    },
                    source_player: owner,
                    source_name: name.clone(),
                    source_role: SquadRole::LineInfantry,
                    source_mortar: false,
                    source_squad: None,
                });
                self.m57.loiter_rockets.insert(id);
            }
        }
        self.m57
            .loiters
            .retain(|l| l.planes.iter().any(|p| l.elapsed_secs < p.leave_secs));
        let grenades = &self.grenades;
        self.m57
            .loiter_rockets
            .retain(|id| grenades.iter().any(|g| g.id == *id));
    }

    // ---- per tick ----------------------------------------------------------------------

    /// Before movement: an ambulance ordered to move switches its heal area off, and
    /// paratroopers under their parachutes hold.
    pub(crate) fn m57_step_before_movement(&mut self) {
        let mut switched_off = Vec::new();
        for sq in self.squads.values_mut() {
            if !crate::is_ambulance(sq) || sq.models == 0 {
                continue;
            }
            let moving = sq.target_pos.is_some() || !sq.waypoints.is_empty();
            if sq.ambulance_heal_active && moving && self.m57.healing_ambulances.contains(&sq.id) {
                sq.ambulance_heal_active = false;
                switched_off.push((sq.x, sq.z));
            }
        }
        // BUG-538 (M85): one that has yet to stand still has not healed yet. A new ambulance
        // drives in from the edge of the map, which is no order to move: it arrived with its
        // heal area switched off and healed nobody until its owner noticed.
        self.m57.healing_ambulances = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.ambulance_heal_active && crate::is_ambulance(s))
            .filter(|s| s.target_pos.is_none() && s.waypoints.is_empty())
            .map(|s| s.id)
            .collect();
        for (x, z) in switched_off {
            self.push_ticker(x, z, "HEALING AREA OFF", TickerKind::Xp);
        }
        let dropping: Vec<(SquadId, f32)> = self
            .m57
            .drops
            .iter()
            .map(|d| {
                (
                    d.squad_id,
                    d.models
                        .iter()
                        .map(|m| m.fall_secs - d.elapsed_secs)
                        .fold(0.0, f32::max),
                )
            })
            .collect();
        for (sid, left) in dropping {
            if let Some(sq) = self.squads.get_mut(&sid) {
                let way = (sq.target_pos.take(), std::mem::take(&mut sq.waypoints));
                self.m57.held.push((sid, way.0, way.1));
                sq.cur_speed = 0.0;
                // Milestone 85 (BUG-617): they stand still because they hang in the air, not
                // because there is no getting nearer to where they are sent.
                sq.gait.set_out = (0, 0);
                sq.shot_cooldown = sq.shot_cooldown.max(left);
            }
        }
    }

    /// Milestone 85 (BUG-617): men under parachutes keep the way they are sent; they set out
    /// on it when they are down. An order given in the air was forgotten, and a squad called
    /// home there stood where it landed, "retreating", for half a minute.
    pub(crate) fn m57_step_after_movement(&mut self) {
        for (sid, target, way) in std::mem::take(&mut self.m57.held) {
            if let Some(sq) = self.squads.get_mut(&sid) {
                (sq.target_pos, sq.waypoints) = (target, way);
            }
        }
    }

    /// After combat: parachutes come down and loitering planes hunt.
    pub(crate) fn step_m57(&mut self) {
        self.step_m57_paradrops();
        self.step_m57_loiters();
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn major_rule_is_the_retail_any_of_three() {
        use BuildingTech as T;
        let with = |set: &[T]| usf_major_requirement_met(|t| set.contains(&t));
        assert!(!with(&[]));
        assert!(!with(&[T::UsfActivatePlatoon]));
        assert!(!with(&[T::UsfActivateCompany]));
        assert!(with(&[T::UsfActivatePlatoon, T::UsfActivateCompany]));
        assert!(with(&[T::UsfActivatePlatoon, T::UsfMechanizedPlatoon]));
        assert!(with(&[T::UsfActivateCompany, T::UsfMechanizedCompany]));
        assert!(!with(&[T::UsfActivatePlatoon, T::UsfMechanizedCompany]));
    }

    #[test]
    fn tree_names() {
        assert!(is_tree_stem("tree_oak_summer_01"));
        assert!(is_tree_stem("pine_tall_02"));
        assert!(!is_tree_stem("tree_stump_01"));
        assert!(!is_tree_stem("hedge_row_01"));
    }

    #[test]
    fn loiter_lookup_takes_stems_and_paths() {
        assert_eq!(ability_loiter_radius("p47_rocket_attack"), Some(50.0));
        assert_eq!(
            ability_loiter_radius(
                "attrib/abilities/aef/modal_ability/commander_ability/p47_rocket_attack.rgd"
            ),
            Some(50.0)
        );
        assert_eq!(ability_loiter_radius("usf_strafing_run"), None);
    }
}
