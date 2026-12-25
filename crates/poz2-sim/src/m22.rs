//! Milestone 22 wave 1 lane A, read from the installed game's `AttribArchive.sga`
//! (patch 4.0.24336.0):
//!
//! - Fuel and munitions caches on friendly strategic points ([`FieldDefenseKind::FuelCache`],
//!   [`FieldDefenseKind::MunitionsCache`]): income for the team, and the point cannot be
//!   captured while a hostile cache stands on it.
//! - Teller mines (vehicles only) and S-mine fields (infantry only, four squares laid one
//!   after another, unbuilt squares refunded).
//! - Wehrmacht Ambush camouflage ([`SquadUpgrade::AmbushCamo`]).
//! - Directional smoke bombing runs flown by an [`ActiveAircraft`] that sees as it flies.
//! - US Forces and British base modules ([`BaseModule`]): pads that build themselves once
//!   bought, wreck at zero health and work again once repaired to full health.
//! - The British base 25-pounders ([`BaseArtilleryMode`]), carried by the command posts.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::PointKind;
use crate::protocol::{
    BuildingKind, BuildingTech, Faction, FieldDefenseKind, SquadRole, SquadUpgrade,
};
use crate::*;

// ---------------------------------------------------------------------------------------
// Retail values
// ---------------------------------------------------------------------------------------

/// Cache price: every cache `ebps` (`observation_post_fuel_mp`, `fuel_post_german_mp`,
/// `observation_post_*_aef_mp`, `observation_post_*_british_mp`, ...)
/// `cost_ext/time_cost/cost/manpower` 250.
pub const RESOURCE_CACHE_COST_MP: f32 = 250.0;
/// Cache build time: `cost_ext/time_cost/time_seconds` 80.
pub const RESOURCE_CACHE_BUILD_SECS: f32 = 80.0;
/// Cache hit points: `health_ext/hitpoints` 500.
pub const RESOURCE_CACHE_HP: f32 = 500.0;
/// A cache under construction takes double damage (`action_apply_ext` x2); finishing it halves
/// that again (`received_damage_modifier` x0.5), back to normal (BUG-288: it was read as half).
pub const RESOURCE_CACHE_BUILT_DAMAGE_MULT: f32 = 1.0;
pub const RESOURCE_CACHE_UNBUILT_DAMAGE_MULT: f32 = 2.0;
/// Fuel cache income: `fuel_resource_per_tick_modifier` +0.00625 per 8 Hz tick = 3 / min
/// (UCS: "Generates an additional 3 Fuel per minute"). Paid to the owning player.
pub const FUEL_CACHE_FUEL_PER_MIN: f32 = 3.0;
/// Munitions cache income: `munition_resource_per_tick_modifier` +0.010416 per tick = 5 / min.
pub const MUNITIONS_CACHE_MUN_PER_MIN: f32 = 5.0;
/// A cache order snaps to a capture point within this distance of the click (m): retail
/// `construction_ext/must_be_on` snaps the cache onto the territory flag.
pub const RESOURCE_CACHE_SNAP_M: f32 = 12.0;

/// Teller mine (`ebps/races/german/buildings/defensive_structure/teller_mine_mp`): 50 MU.
pub const TELLER_MINE_COST_MUN: f32 = 50.0;
/// `cost_ext/time_cost/time_seconds` 30.
pub const TELLER_MINE_BUILD_SECS: f32 = 30.0;
/// `health_ext/hitpoints` 20.
pub const TELLER_MINE_HP: f32 = 20.0;
/// `weapon/axis/explosive_weapons/mines/teller_mine_mp` damage 400 (penetration 1000).
pub const TELLER_MINE_DAMAGE: f32 = 400.0;
/// A vehicle hull within this distance of the mine sets it off (m); retail
/// `mine_ext/trigger_type vehicle`, `detonate_radius` 0.01 against the vehicle's footprint.
pub const TELLER_MINE_TRIGGER_M: f32 = 2.5;
/// `on_penetrated_actions` vs vehicle: 100% `vehicle_damage_engine` (lasts until repaired;
/// the sim's engine-damage timer is set this long).
pub const TELLER_MINE_ENGINE_SNARE_SECS: f32 = 600.0;
/// Every mine: `mine_ext/initial_delay_seconds` 2.5 before it is armed.
pub const MINE_ARM_SECS: f32 = 2.5;

/// Segments ("squares") one S-mine field order lays.
pub const SMINE_FIELD_SQUARES: u8 = 4;
/// `mine_field_mp` price per segment placed: 15 MU (a four-segment field is 60 MU up front).
pub const SMINE_SQUARE_COST_MUN: f32 = 15.0;
/// `mine_field_mp` `cost_ext/time_cost/time_seconds` 10 per segment.
pub const SMINE_SQUARE_BUILD_SECS: f32 = 10.0;
/// `field_placement_info/replace_count` 4 `mine_field_mine_mp` per segment.
pub const SMINE_MINES_PER_SQUARE: u8 = 4;
/// `construction_ext/spacing_distance` 7 between segments along the field (m).
pub const SMINE_SQUARE_SPACING_M: f32 = 7.0;
/// Infantry within half a segment of its centre walks onto one of its four mines (m).
pub const SMINE_TRIGGER_M: f32 = 3.5;
/// One S-mine (`weapon/axis/explosive_weapons/mines/axis_mine_anti_personnel_mp`): damage 40,
/// `area_effect` radius 5 with distance 1.25 / 2.5 / 3.75 and damage x1 / 1 / 1,
/// `suppression/amount` 0.2 (penetration 5: infantry only in practice).
pub const SMINE_BLAST_RADIUS_M: f32 = 5.0;
pub const SMINE_DAMAGE: f32 = 40.0;
pub const SMINE_SUPPRESSION: f32 = 0.2;
/// `mine_field_mp` / `mine_field_mine_mp` `health_ext/hitpoints` 20.
pub const SMINE_FIELD_HP: f32 = 20.0;
/// One mine of a segment goes off per tick: each is its own entity.
pub const SMINE_REARM_SECS: f32 = SIM_DT;

/// `upgrade/german/commander/ability/ambush_camou_package`: 20 MU...
pub const AMBUSH_CAMO_COST_MUN: f32 = 20.0;
/// ...`time_seconds` 30.
pub const AMBUSH_CAMO_INSTALL_SECS: f32 = 30.0;
/// `camouflage_ext/first_strike_actions`: `accuracy_weapon_modifier` x1.25 (modifier id
/// `first_strike_ambush`); no damage or suppression modifier.
pub const AMBUSH_ACCURACY_MULT: f32 = 1.25;
pub const AMBUSH_DAMAGE_MULT: f32 = 1.0;
/// ...for `duration` 5 s.
pub const AMBUSH_BONUS_SECS: f32 = 5.0;
/// `camouflage_ext/revert_time` 1.5 s before a squad that fired can hide again.
pub const AMBUSH_REVEAL_SECS: f32 = 1.5;
/// `ambush_camouflage_upgrade`: camouflage needs `required_in_state/in_combat_since` 5 s.
pub const AMBUSH_OUT_OF_COMBAT_SECS: f32 = 5.0;

/// Stuka smoke run (`abilities/german/modal_ability/commander_ability/stuka_smoke_bomb`,
/// `air_strike_action`): `target_attack_distance` 150 m flown in `target_attack_time_sec` 3 s.
pub const SMOKE_PLANE_SPEED_MPS: f32 = 50.0;
/// Aircraft `stuka_smoke_bomb` sight: a 90 deg cone of radius 100 m, modelled as the circle
/// inscribed in that cone (centre 58.6 m ahead of the plane, radius 41.4 m).
pub const SMOKE_PLANE_SIGHT_M: f32 = 41.4;
pub const SMOKE_PLANE_SIGHT_AHEAD_M: f32 = 58.6;
/// `target_lead_in_distance` 15 m before the first bomb.
pub const SMOKE_PLANE_LEAD_IN_M: f32 = 15.0;
/// `stuka_nc_50kg_smoke_bomb` `burst/rate_of_fire` 1.5-3 /s over the 3 s attack: at least
/// 4.5 bombs, rounded to five smoke zones along the line.
pub const SMOKE_RUN_DROPS: u8 = 5;
/// Each `smoke_50kg_bomb` spawns `smoke_cloud_mortar` (LOS block box 6.5 m) for 20 s.
pub const SMOKE_RUN_RADIUS_M: f32 = 6.5;
pub const SMOKE_RUN_SMOKE_SECS: f32 = 20.0;
/// Longest line a smoke run may be aimed along (m): the ability reticule's 14 m radius
/// either side of the aim point.
pub const SMOKE_RUN_MAX_LENGTH_M: f32 = 28.0;
/// Ability range (`ability_bag/range` 85 m) from the player's own territory edge is not
/// modelled; the base-sector rule still applies.
pub const SMOKE_RUN_ABILITY_RANGE_M: f32 = 85.0;

// ---------------------------------------------------------------------------------------
// Private per-match state
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct M22State {
    /// Tick until which a squad that just broke its ambush camouflage keeps its first-strike
    /// bonus.
    pub(crate) ambush_until: BTreeMap<SquadId, u64>,
    /// Seconds before each S-mine square can go off again, by `(defense id, square)`.
    smine_rearm: BTreeMap<(u32, u8), f32>,
    /// Tick from which each laid mine (Teller: square 0; S-mine field: each square) is armed.
    mine_armed_at: BTreeMap<(u32, u8), u64>,
    next_module_id: u32,
    /// Base artillery recharge by `(player, mode)` (s).
    pub(crate) artillery_cd: BTreeMap<(PlayerId, BaseArtilleryMode), f32>,
    /// Smoke shells of base artillery smoke missions still in the air.
    pending_smoke: Vec<PendingSmokeShell>,
    /// Buildings standing as wrecked husks: their rebuild takes [`SimWorld::husk_rebuild_secs`]
    /// and ends at full health, unlike a first construction.
    pub(crate) wrecked: BTreeSet<BuildingId>,
    /// BUG-238 (M66): base 25-pounder rounds in the air, by grenade id.
    #[serde(default)]
    pub(crate) base_shells: BTreeMap<u32, BaseShellKind>,
    /// The base round now bursting, while its blast is applied.
    #[serde(default)]
    pub(crate) blast_base_shell: Option<BaseShellKind>,
}

/// A British base artillery round (BUG-238, M66): what its blast leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BaseShellKind {
    /// A 25-pounder shell from a command post gun: a Light (yellow) crater at most.
    Gun,
    /// An Anvil off-map airburst (`qf_25lb_howitzer_coordinated_airburst_shell_mp`): bursts
    /// in the air, no crater.
    Airburst,
}

/// One indestructible 25-pounder fixed to a standing British command post (BUG-238, M66).
///
/// Live `AttribArchive.sga`: `british_building_1_mp` (Platoon Command Post) and
/// `british_building_2_mp` (Company Command Post) each mount one 25-pounder on every
/// `combat_ext` hardpoint (`qf_25lb_howitzer_he_shell_base_mp`, coordinated fire, smoke,
/// overwatch, direct barrage), at `origin` x -1.5 / z 6.0 on the Platoon Post and x -7.5 /
/// z 6.0 on the Company Post. The gun has no `health_ext` of its own: it stands and fires
/// while its post is whole, and falls silent when the post is wrecked. The Field HQ truck
/// carries none. So a base answers with one gun per standing post.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BritishBaseGun {
    /// The command post building the gun is fixed to.
    pub building_id: BuildingId,
    /// Which post.
    pub post: BaseModuleKind,
    /// World position of the gun.
    pub x: f32,
    pub z: f32,
    /// The post's yaw; the gun points the same way at rest.
    pub yaw: f32,
    /// High-explosive salvos this gun adds to a coordinated-fire call.
    pub salvos: u32,
}

/// Gun position (`x` right, `z` forward) in the frame of the Platoon Command Post
/// (`british_building_1_mp`): the sandbagged pit that is part of the post's own model, in its
/// front half, at the model's marker `bone_25_pounder` (`base_01.rgm`, turned half round like
/// the post). BUG-523 (M85): the guns stood in the open 9.5 m before the posts (BUG-470) and
/// the pits were empty.
pub const BRITISH_PLATOON_POST_GUN_ORIGIN: (f32, f32) = (0.35, 3.18);
/// The same marker of the Company Command Post (`british_building_2_mp`, `base_02.rgm`).
pub const BRITISH_COMPANY_POST_GUN_ORIGIN: (f32, f32) = (0.80, 6.81);

// ---------------------------------------------------------------------------------------
// Aircraft
// ---------------------------------------------------------------------------------------

/// What an [`ActiveAircraft`] is flying for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AircraftMission {
    /// Smoke bombing run: drops smoke along its line.
    SmokeRun,
}

/// A plane flying a commander run along a line. It enters [`SMOKE_PLANE_LEAD_IN_M`] before
/// `start`, flies through `end` and leaves the same distance past it. While over the map it
/// lifts the fog in [`SMOKE_PLANE_SIGHT_M`] around itself for its team.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveAircraft {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub mission: AircraftMission,
    pub start_x: f32,
    pub start_z: f32,
    pub end_x: f32,
    pub end_z: f32,
    /// Current position and heading (`atan2(dx, dz)`, the squad facing convention).
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Metres flown since entry.
    pub flown_m: f32,
    pub speed_mps: f32,
    pub sight_radius_m: f32,
    /// Drops already made and the number it makes.
    pub drops_done: u8,
    pub drops_total: u8,
    /// Display name of the run (UCS name of the commander ability).
    pub name: String,
}

impl ActiveAircraft {
    fn line(&self) -> ((f32, f32), f32) {
        let (dx, dz) = (self.end_x - self.start_x, self.end_z - self.start_z);
        let len = (dx * dx + dz * dz).sqrt().max(0.01);
        ((dx / len, dz / len), len)
    }

    /// Total path length: lead-in, the aimed line, and the same distance out.
    pub fn path_len(&self) -> f32 {
        self.line().1 + 2.0 * SMOKE_PLANE_LEAD_IN_M
    }

    /// Distance along the path of drop `i` (evenly spread over the aimed line).
    fn drop_at(&self, i: u8) -> f32 {
        let (_, len) = self.line();
        let n = self.drops_total.max(1) as f32;
        let t = if n <= 1.0 { 0.5 } else { i as f32 / (n - 1.0) };
        SMOKE_PLANE_LEAD_IN_M + t * len
    }

    fn pos_at(&self, flown: f32) -> (f32, f32) {
        let ((ux, uz), _) = self.line();
        let along = flown - SMOKE_PLANE_LEAD_IN_M;
        (self.start_x + ux * along, self.start_z + uz * along)
    }
}

// ---------------------------------------------------------------------------------------
// Base modules
// ---------------------------------------------------------------------------------------

/// One extension of a US Forces or British base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BaseModuleKind {
    /// US Forces Platoon Command Post (Lieutenant), the sim's [`BuildingKind::Barracks`].
    UsfPlatoonPost,
    /// US Forces Company Command Post (Captain), [`BuildingKind::SupportDepot`].
    UsfCompanyPost,
    /// US Forces Battalion Command Post (Major), [`BuildingKind::MotorPool`].
    UsfBattalionPost,
    /// US Forces weapon racks (BAR, Bazooka).
    UsfWeaponRack,
    /// British Platoon Command Post, [`BuildingKind::Barracks`].
    BritishPlatoonPost,
    /// British Company Command Post, [`BuildingKind::MotorPool`].
    BritishCompanyPost,
    /// British Bren LMG rack (`brit_weapon_rack_bren_lmg_mp`). BUG-463 (M82): the British
    /// base stands two separate racks, this one and [`Self::BritishPiatRack`]; a squad
    /// walks to the rack of the weapon it takes.
    BritishWeaponRack,
    /// British PIAT rack (`brit_weapon_rack_piat_launcher_mp`), BUG-463 (M82).
    BritishPiatRack,
}

impl BaseModuleKind {
    pub const USF: [Self; 4] = [
        Self::UsfPlatoonPost,
        Self::UsfCompanyPost,
        Self::UsfBattalionPost,
        Self::UsfWeaponRack,
    ];
    pub const BRITISH: [Self; 4] = [
        Self::BritishPlatoonPost,
        Self::BritishCompanyPost,
        Self::BritishWeaponRack,
        Self::BritishPiatRack,
    ];

    /// The modules `faction`'s base carries.
    pub fn for_faction(faction: Faction) -> &'static [Self] {
        match faction {
            Faction::UsForces => &Self::USF,
            Faction::British => &Self::BRITISH,
            _ => &[],
        }
    }

    pub fn faction(self) -> Faction {
        match self {
            Self::UsfPlatoonPost
            | Self::UsfCompanyPost
            | Self::UsfBattalionPost
            | Self::UsfWeaponRack => Faction::UsForces,
            _ => Faction::British,
        }
    }

    /// The base research that builds the module.
    pub fn tech(self) -> BuildingTech {
        match self {
            Self::UsfPlatoonPost => BuildingTech::UsfActivatePlatoon,
            Self::UsfCompanyPost => BuildingTech::UsfActivateCompany,
            Self::UsfBattalionPost => BuildingTech::UsfActivateBattalion,
            Self::UsfWeaponRack => BuildingTech::UsfWeaponRacks,
            Self::BritishPlatoonPost => BuildingTech::BritishPlatoonPost,
            Self::BritishCompanyPost => BuildingTech::BritishCompanyPost,
            Self::BritishWeaponRack | Self::BritishPiatRack => BuildingTech::BritishWeaponRacks,
        }
    }

    /// The production building the module stands for, when it is one.
    pub fn building(self) -> Option<BuildingKind> {
        match self {
            Self::UsfPlatoonPost | Self::BritishPlatoonPost => Some(BuildingKind::Barracks),
            Self::UsfCompanyPost => Some(BuildingKind::SupportDepot),
            Self::UsfBattalionPost | Self::BritishCompanyPost => Some(BuildingKind::MotorPool),
            _ => None,
        }
    }

    /// Full health of a module that is not a production building (those use the building's).
    pub fn max_hp(self) -> f32 {
        match self {
            // `aef_weapon_rack_*` entities carry no `health_ext`: they cannot be destroyed.
            Self::UsfWeaponRack => 0.0,
            // `brit_weapon_rack_bren_lmg_mp` and `brit_weapon_rack_piat_launcher_mp`
            // `health_ext/hitpoints` 600, `delete_when_dead` false.
            Self::BritishWeaponRack | Self::BritishPiatRack => 600.0,
            k => k.building().map_or(600.0, building_max_hp),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::UsfPlatoonPost | Self::BritishPlatoonPost => "Platoon Command Post",
            Self::UsfCompanyPost | Self::BritishCompanyPost => "Company Command Post",
            Self::UsfBattalionPost => "Battalion Command Post",
            Self::UsfWeaponRack => "Weapon Racks",
            Self::BritishWeaponRack => "Bren Weapon Rack",
            Self::BritishPiatRack => "PIAT Weapon Rack",
        }
    }

    /// Pad offset `(side, forward)` from the HQ, in the HQ's frame (forward looks out of the
    /// base), as the retail base stamps have it (BUG-522, BUG-523, M85). BUG-462 (M82): the
    /// British command posts are the HQ's two wings ([`crate::m82::british_post_pad`]);
    /// BUG-470 (M83): the Bren and PIAT racks side by side in its front yard.
    pub(crate) fn pad_offset(self) -> (f32, f32) {
        match self {
            // BUG-251 (M68): the US Forces posts stand tight round the HQ, inside the
            // base's sandbag ring ([`crate::m68::USF_BASE_RING_RADIUS_M`]).
            Self::UsfPlatoonPost => crate::m68::USF_PLATOON_PAD,
            Self::UsfCompanyPost => crate::m68::USF_COMPANY_PAD,
            Self::UsfBattalionPost => crate::m68::USF_BATTALION_PAD,
            Self::UsfWeaponRack => crate::m68::USF_WEAPON_RACK_PAD,
            Self::BritishPlatoonPost | Self::BritishCompanyPost => {
                crate::m82::british_post_pad(self)
            }
            Self::BritishWeaponRack => crate::m82::BRITISH_BREN_RACK_PAD,
            Self::BritishPiatRack => crate::m82::BRITISH_PIAT_RACK_PAD,
        }
    }

    /// How far it is turned from the front of its base (radians), as in the retail base stamps.
    pub fn pad_turn(self) -> f32 {
        match self.faction() {
            Faction::British => crate::m82::british_pad_turn(self),
            _ => crate::m68::usf_pad_turn(self),
        }
    }
}

/// Where a base module stands in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BaseModuleState {
    /// A deconstructed pad: nothing bought yet.
    Pad,
    /// Bought: building itself, `progress` 0 to 1, no engineer needed.
    Constructing,
    /// Standing and working.
    Built,
    /// Destroyed to a husk (`hp` 0): it does nothing until repaired to full health.
    Wrecked,
}

/// A US Forces or British base extension on its pad beside the HQ.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaseModule {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub kind: BaseModuleKind,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub state: BaseModuleState,
    /// Self-construction progress, 0 to 1.
    pub progress: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// The production building raised on the pad (posts only).
    pub building_id: Option<BuildingId>,
}

impl BaseModule {
    /// Built and not wrecked: the module does its job. An indestructible module (no hit
    /// points, the US Forces racks) works once built.
    pub fn is_functional(&self) -> bool {
        self.state == BaseModuleState::Built && (self.hp > 0.0 || self.max_hp <= 0.0)
    }
}

/// A British base 25-pounder fire mission. Retail the 25-pounders are hidden weapons of the
/// command posts themselves (`british_building_1_mp` hardpoints `qf_25lb_*_base_mp`), fired
/// through the posts' base abilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BaseArtilleryMode {
    /// High-explosive barrage on the target.
    HighExplosive,
    /// Smoke screen over the target.
    Smoke,
    /// Counter-battery: shells on the nearest enemy artillery piece seen near the target.
    CounterBattery,
}

/// Retail numbers of one base artillery mission:
/// `(munitions, recharge s, salvos, spread m (twice the scatter), blast radius m, damage)`.
///
/// - High explosive: a spotter's coordinated-fire marker (45 MU, `recharge_time` 80; a
///   commander 25-pounder with fire support 150). The tuple's salvos are the Platoon
///   Command Post's hidden `qf_25lb_coordinated_fire_base_mp` (`num_salvo` 4); the Company
///   Post adds 5, each commander 25-pounder 6 and Anvil 4 airbursts
///   ([`crate::m56::british_he_mission`]). Shell
///   `qf_25lb_howitzer_coordinated_fire_he_shell_base_accurate_mp` 160 damage, radius 6,
///   `distance_scatter_max` 5; the Company Post's gun scatters 12. BUG-481 (M84b): both
///   guns now use the 12 m circle, the 5 m one dropped every shell on the flare.
/// - Smoke: `qf_25lb_smoke_screen_base_mp` (0 MU, `recharge_time` 90, 4 salvos).
/// - Counter-battery: `howitzer_counter_barrage_commander_mp` ("Counter Battery", 30 MU,
///   `recharge_time` 90, radius 250); shell `qf_25lb_howitzer_counter_battery_he_shell_base_mp`
///   160 damage, radius 6, `distance_scatter_max` 9.25.
pub fn base_artillery_mission(mode: BaseArtilleryMode) -> (f32, f32, u32, f32, f32, f32) {
    match mode {
        BaseArtilleryMode::HighExplosive => (45.0, 80.0, 4, 24.0, 6.0, 160.0),
        BaseArtilleryMode::Smoke => (0.0, 90.0, 4, 10.0, SMOKE_RUN_RADIUS_M, 0.0),
        BaseArtilleryMode::CounterBattery => (30.0, 90.0, 4, 18.5, 6.0, 160.0),
    }
}

/// Counter-battery reach around the clicked point (`howitzer_counter_barrage_commander_mp`
/// radius 250 m).
pub const BASE_COUNTER_BATTERY_RADIUS_M: f32 = 250.0;
/// Seconds between a smoke-screen order and its first shell landing (high explosive:
/// [`crate::m84b`]).
pub const BASE_ARTILLERY_DELAY_SECS: f32 = 3.0;
/// Seconds between smoke salvos: the shell weapon's `fire/wind_up` 0.7 + `wind_down` 1.4.
pub const BASE_ARTILLERY_INTERVAL_SECS: f32 = 2.1;
/// Hit points engineers restore per second on a base module (per full squad).
pub const BASE_MODULE_REPAIR_HP_PER_SEC: f32 = 22.0;

/// Whether `kind` is one of the two cache kinds.
pub fn is_resource_cache(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache
    )
}

/// Centre of S-mine square `i` of a field anchored at `(x, z)` with heading `yaw`:
/// the squares run along [`defense_axis`] from the anchor.
pub fn smine_square_center(x: f32, z: f32, yaw: f32, i: u8) -> (f32, f32) {
    let (ax, az) = defense_axis(yaw);
    let along = i as f32 * SMINE_SQUARE_SPACING_M;
    (x + ax * along, z + az * along)
}

/// Why a cache cannot go where it was ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheSiteBlock {
    /// No capture point near the click.
    NoPoint,
    /// The point is a victory point.
    VictoryPoint,
    /// The point is a fuel or munitions resource point: caches go on standard strategic
    /// points only (Milestone 26 playtest rule).
    ResourcePoint,
    /// The team does not own the point.
    NotOwned,
    /// The point's sector is cut off from supply (`must_be_in_supply_territory`).
    NotSupplied,
    /// A cache already stands on the point.
    Occupied,
}

impl CacheSiteBlock {
    /// Ticker text at the refused click.
    pub fn ticker_text(self) -> &'static str {
        match self {
            Self::NoPoint => "BUILD ON A CAPTURED POINT!",
            Self::VictoryPoint => "NOT ON A VICTORY POINT!",
            Self::ResourcePoint => "ONLY ON A STRATEGIC POINT!",
            Self::NotOwned => "POINT MUST BE YOURS!",
            Self::NotSupplied => "POINT MUST BE IN SUPPLY!",
            Self::Occupied => "POINT ALREADY HAS A CACHE!",
        }
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // 1. Resource caches
    // -----------------------------------------------------------------------------------

    /// The capture point (index into [`SimWorld::points`]) a cache ordered at `(x, z)` by
    /// `team` snaps to: the nearest point within [`RESOURCE_CACHE_SNAP_M`] that is a
    /// standard strategic point the team owns in supplied territory, with no cache on it
    /// yet (`must_be_on`, `must_be_in_territory`, `must_be_in_supply_territory`). Victory
    /// points, fuel points and munitions points are all refused (Milestone 26 playtest
    /// rule): a cache only ever stands on a [`PointKind::Strategic`] point.
    pub fn cache_site(&self, team: TeamId, x: f32, z: f32) -> Result<usize, CacheSiteBlock> {
        let (idx, pt) = self
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                dist_sq(p.x, p.z, x, z) <= RESOURCE_CACHE_SNAP_M * RESOURCE_CACHE_SNAP_M
            })
            .min_by(|a, b| dist_sq(a.1.x, a.1.z, x, z).total_cmp(&dist_sq(b.1.x, b.1.z, x, z)))
            .ok_or(CacheSiteBlock::NoPoint)?;
        match pt.kind {
            PointKind::Strategic => {}
            PointKind::Victory => return Err(CacheSiteBlock::VictoryPoint),
            PointKind::Fuel | PointKind::Munition => return Err(CacheSiteBlock::ResourcePoint),
        }
        if pt.owner_team != Some(team) {
            return Err(CacheSiteBlock::NotOwned);
        }
        if !self.is_sector_supplied(team, pt.sector_id) {
            return Err(CacheSiteBlock::NotSupplied);
        }
        let occupied = self
            .field_defenses
            .iter()
            .any(|d| !d.destroyed && is_resource_cache(d.kind) && d.point_index == Some(idx));
        if occupied {
            return Err(CacheSiteBlock::Occupied);
        }
        Ok(idx)
    }

    /// Finished, standing caches of `player_id` whose point its team holds in supplied
    /// territory: `(fuel, munitions)` per minute they add to that player's income (retail
    /// applies the income modifier to the cache entity, paid to its owner).
    pub fn cache_income_per_min(&self, player_id: PlayerId) -> (f32, f32) {
        let mut out = (0.0f32, 0.0f32);
        for d in &self.field_defenses {
            if d.destroyed
                || d.owner != player_id
                || d.build_progress < 0.999
                || !is_resource_cache(d.kind)
            {
                continue;
            }
            let Some(pt) = d.point_index.and_then(|i| self.points.get(i)) else {
                continue;
            };
            let team = d.team;
            if pt.owner_team != Some(team) || !self.is_sector_supplied(team, pt.sector_id) {
                continue;
            }
            match d.kind {
                FieldDefenseKind::FuelCache => out.0 += FUEL_CACHE_FUEL_PER_MIN,
                FieldDefenseKind::MunitionsCache => out.1 += MUNITIONS_CACHE_MUN_PER_MIN,
                _ => {}
            }
        }
        out
    }

    /// For every capture point, the team whose finished, standing cache guards it: the other
    /// team cannot capture or decap that point until the cache is destroyed.
    pub fn cache_guards(&self) -> Vec<Option<TeamId>> {
        let mut guards = vec![None; self.points.len()];
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 || !is_resource_cache(d.kind) {
                continue;
            }
            if let Some(g) = d.point_index.and_then(|i| guards.get_mut(i)) {
                *g = Some(d.team);
            }
        }
        guards
    }

    // -----------------------------------------------------------------------------------
    // 2. Teller mines and S-mine fields
    // -----------------------------------------------------------------------------------

    /// Per tick: Teller mines under enemy vehicles go off; S-mine fields count their laid
    /// squares, settle a field its engineers walked away from, and fire at infantry.
    pub(crate) fn step_m22_mines(&mut self) {
        self.settle_smine_fields();
        self.arm_new_mines();
        self.trigger_teller_mines();
        self.trigger_smine_fields();
    }

    /// Every mine arms [`MINE_ARM_SECS`] after it is laid (`mine_ext/initial_delay_seconds`).
    fn arm_new_mines(&mut self) {
        let at = self.tick + (MINE_ARM_SECS * SIM_TICK_HZ as f32).round() as u64;
        for d in &self.field_defenses {
            if d.destroyed {
                continue;
            }
            match d.kind {
                FieldDefenseKind::TellerMine if d.build_progress >= 0.999 => {
                    self.m22.mine_armed_at.entry((d.id, 0)).or_insert(at);
                }
                FieldDefenseKind::SMineField => {
                    for i in 0..d.square_mines.len() as u8 {
                        self.m22.mine_armed_at.entry((d.id, i)).or_insert(at);
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether mine `(defense_id, square)` has armed.
    pub fn mine_armed(&self, defense_id: u32, square: u8) -> bool {
        self.m22
            .mine_armed_at
            .get(&(defense_id, square))
            .is_some_and(|&t| self.tick >= t)
    }

    fn trigger_teller_mines(&mut self) {
        let hits: Vec<(u32, SquadId)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed && d.kind == FieldDefenseKind::TellerMine && d.build_progress >= 0.999
            })
            .filter(|d| self.mine_armed(d.id, 0))
            .filter_map(|d| {
                self.squads
                    .values()
                    .filter(|s| {
                        s.team != d.team
                            && s.models > 0
                            && s.role.is_vehicle()
                            && s.boarded_in.is_none()
                            && dist_sq(s.x, s.z, d.x, d.z)
                                <= TELLER_MINE_TRIGGER_M * TELLER_MINE_TRIGGER_M
                    })
                    .map(|s| s.id)
                    .next()
                    .map(|sid| (d.id, sid))
            })
            .collect();
        for (did, sid) in hits {
            self.detonate_teller_mine(did, sid);
        }
    }

    fn detonate_teller_mine(&mut self, defense_id: u32, victim: SquadId) {
        let Some((x, z, owner, label)) = self
            .field_defenses
            .iter_mut()
            .find(|d| d.id == defense_id && !d.destroyed)
            .map(|d| {
                d.destroyed = true;
                d.hp = 0.0;
                (
                    d.x,
                    d.z,
                    d.owner,
                    d.kind.display_name(d.faction).to_string(),
                )
            })
        else {
            return;
        };
        let source = DamageSource::labeled(owner, label, SquadRole::Pioneer, false);
        let wiped = self.hurt_and_record(victim, TELLER_MINE_DAMAGE, &source);
        let mut crits = Vec::new();
        if let Some(sq) = self.squads.get_mut(&victim) {
            let snare = (TELLER_MINE_ENGINE_SNARE_SECS * SIM_TICK_HZ as f32).round() as u32;
            sq.engine_damaged_ticks = sq.engine_damaged_ticks.max(snare);
            sq.engine_damaged = true;
            crits.push((sq.x, sq.z));
        }
        if wiped {
            self.cleanup_dead_squads(vec![victim]);
        }
        for (cx, cz) in crits {
            self.push_ticker(cx, cz, "ENGINE DAMAGED!", TickerKind::Critical);
        }
        let boom = ExplosionEvent {
            x,
            z,
            radius: 4.0,
            remaining_secs: 0.7,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        self.push_ticker(x, z, "TELLER MINE!", TickerKind::Critical);
    }

    /// Squares laid so far follow the build progress. A field nobody is laying any more
    /// (its engineers took another order or died) keeps the squares it has and refunds the
    /// rest: [`SMINE_SQUARE_COST_MUN`] for each square never laid.
    fn settle_smine_fields(&mut self) {
        let mut refunds: Vec<(PlayerId, f32, f32, f32)> = Vec::new();
        let builders: std::collections::BTreeSet<u32> = self
            .squads
            .values()
            .filter(|s| s.models > 0)
            .filter_map(|s| match s.order {
                OrderKind::ConstructDefense(id) => Some(id),
                _ => None,
            })
            .collect();
        for d in &mut self.field_defenses {
            if d.destroyed || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            let target = d.squares_target.max(1);
            let laid = ((d.build_progress * target as f32) + 1e-3)
                .floor()
                .min(target as f32) as u8;
            while d.square_mines.len() < laid as usize {
                d.square_mines.push(SMINE_MINES_PER_SQUARE);
            }
            d.squares_built = d.square_mines.len() as u8;
            if d.build_progress >= 0.999 || builders.contains(&d.id) {
                continue;
            }
            // Abandoned: keep what is laid, refund the rest.
            let k = d.squares_built;
            let refund = SMINE_SQUARE_COST_MUN * f32::from(target.saturating_sub(k));
            refunds.push((d.owner, d.x, d.z, refund));
            d.squares_target = k;
            if k == 0 {
                d.destroyed = true;
                d.hp = 0.0;
            } else {
                d.build_progress = 1.0;
                d.hp = d.max_hp;
            }
        }
        for (owner, x, z, refund) in refunds {
            if refund <= 0.0 {
                continue;
            }
            if let Some(p) = self.players.get_mut(owner as usize) {
                p.resources.munitions += refund;
            }
            self.push_ticker(
                x,
                z,
                format!("MINEFIELD STOPPED +{refund:.0} MUN"),
                TickerKind::Bounce,
            );
        }
    }

    /// Enemy infantry on a laid square sets off one of its S-mines (vehicles never do).
    fn trigger_smine_fields(&mut self) {
        for v in self.m22.smine_rearm.values_mut() {
            *v -= SIM_DT;
        }
        self.m22.smine_rearm.retain(|_, v| *v > 0.0);
        let mut blasts: Vec<(u32, u8, f32, f32, PlayerId, String)> = Vec::new();
        for d in &self.field_defenses {
            if d.destroyed || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &left) in d.square_mines.iter().enumerate() {
                let i = i as u8;
                if left == 0
                    || self.m22.smine_rearm.contains_key(&(d.id, i))
                    || !self.mine_armed(d.id, i)
                {
                    continue;
                }
                let (cx, cz) = smine_square_center(d.x, d.z, d.yaw, i);
                let tripped = self.squads.values().any(|s| {
                    s.team != d.team
                        && s.models > 0
                        && s.role.is_infantry()
                        && !s.role.is_vehicle()
                        && s.boarded_in.is_none()
                        && s.garrisoned_in.is_none()
                        && dist_sq(s.x, s.z, cx, cz) <= SMINE_TRIGGER_M * SMINE_TRIGGER_M
                });
                if tripped {
                    blasts.push((
                        d.id,
                        i,
                        cx,
                        cz,
                        d.owner,
                        d.kind.display_name(d.faction).to_string(),
                    ));
                }
            }
        }
        for (did, square, cx, cz, owner, label) in blasts {
            if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == did) {
                if let Some(left) = d.square_mines.get_mut(square as usize) {
                    *left = left.saturating_sub(1);
                }
                if d.square_mines.iter().all(|&m| m == 0) && d.build_progress >= 0.999 {
                    d.destroyed = true;
                    d.hp = 0.0;
                }
            }
            self.m22.smine_rearm.insert((did, square), SMINE_REARM_SECS);
            self.detonate_smine(cx, cz, owner, label);
        }
    }

    fn detonate_smine(&mut self, x: f32, z: f32, owner: PlayerId, label: String) {
        let source = DamageSource::labeled(owner, label, SquadRole::Pioneer, false);
        let team = self.players.get(owner as usize).map(|p| p.team);
        let victims: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                Some(s.team) != team
                    && s.models > 0
                    && s.role.is_infantry()
                    && !s.role.is_vehicle()
                    && s.boarded_in.is_none()
                    && dist_sq(s.x, s.z, x, z) <= (SMINE_BLAST_RADIUS_M + 2.0).powi(2)
            })
            .map(|s| s.id)
            .collect();
        let profile = stats::AoeProfile {
            near_frac: 0.25,
            mid_frac: 0.5,
            far_frac: 0.75,
            mid_mult: 0.6,
            far_mult: 0.3,
            max_members: -1,
            near_mult: 1.0,
        };
        let tick = self.tick;
        let mut dead = Vec::new();
        for sid in victims {
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.receive_suppression(SMINE_SUPPRESSION, tick);
            }
            if self.blast_and_record(
                sid,
                x,
                z,
                SMINE_BLAST_RADIUS_M,
                SMINE_DAMAGE,
                &profile,
                &source,
            ) {
                dead.push(sid);
            }
        }
        self.cleanup_dead_squads(dead);
        let boom = ExplosionEvent {
            x,
            z,
            radius: SMINE_BLAST_RADIUS_M,
            remaining_secs: 0.6,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        self.push_ticker(x, z, "S-MINE!", TickerKind::Critical);
    }

    /// A minesweeper clears every S-mine of one square it walks over.
    pub(crate) fn sweep_smine_square(
        &mut self,
        team: TeamId,
        x: f32,
        z: f32,
        radius: f32,
    ) -> Option<(f32, f32)> {
        // The nearest live square in reach, so a sweeper standing on one segment clears that
        // segment and not a neighbour 7 m away.
        let mut best: Option<(usize, usize, f32, (f32, f32))> = None;
        for (di, d) in self.field_defenses.iter().enumerate() {
            if d.destroyed || d.team == team || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &mines) in d.square_mines.iter().enumerate() {
                if mines == 0 {
                    continue;
                }
                let (cx, cz) = smine_square_center(d.x, d.z, d.yaw, i as u8);
                let d2 = dist_sq(cx, cz, x, z);
                if d2 <= radius * radius && best.is_none_or(|b| d2 < b.2) {
                    best = Some((di, i, d2, (cx, cz)));
                }
            }
        }
        let (di, i, _, at) = best?;
        let d = &mut self.field_defenses[di];
        d.square_mines[i] = 0;
        if d.square_mines.iter().all(|&m| m == 0) && d.build_progress >= 0.999 {
            d.destroyed = true;
            d.hp = 0.0;
        }
        Some(at)
    }

    /// Price back for cancelling an unfinished S-mine field: only the squares not laid yet.
    /// The laid squares stay on the ground.
    pub(crate) fn cancel_smine_field(&mut self, player_id: PlayerId, defense_id: u32) -> bool {
        let Some(d) = self.field_defenses.iter_mut().find(|d| {
            d.id == defense_id
                && d.owner == player_id
                && !d.destroyed
                && d.kind == FieldDefenseKind::SMineField
                && d.build_progress < 0.999
        }) else {
            return false;
        };
        let target = d.squares_target.max(1);
        let k = d.square_mines.len().min(target as usize) as u8;
        let refund = SMINE_SQUARE_COST_MUN * f32::from(target.saturating_sub(k));
        d.squares_target = k;
        d.squares_built = k;
        if k == 0 {
            d.destroyed = true;
            d.hp = 0.0;
        } else {
            d.build_progress = 1.0;
            d.hp = d.max_hp;
        }
        let (x, z) = (d.x, d.z);
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.munitions += refund;
        }
        for sq in self.squads.values_mut() {
            if sq.owner == player_id && sq.order == OrderKind::ConstructDefense(defense_id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
        self.push_ticker(
            x,
            z,
            format!("CANCELLED +{refund:.0} MUN"),
            TickerKind::Bounce,
        );
        true
    }

    // -----------------------------------------------------------------------------------
    // 3. Ambush camouflage
    // -----------------------------------------------------------------------------------

    /// Squads that may buy Ambush camouflage ([`ambush_camo_squad`]) of a Wehrmacht player
    /// whose commander bought Ambush Training.
    pub(crate) fn ambush_camo_offered(&self, sq: &Squad) -> bool {
        let Some(p) = self.players.get(sq.owner as usize) else {
            return false;
        };
        p.faction == Faction::Wehrmacht
            && self.has_doctrine_unlock(sq.owner, crate::DoctrineUnlock::AmbushCamouflage)
            && !sq.has_upgrade(SquadUpgrade::AmbushCamo)
            && ambush_camo_squad(sq)
    }

    /// Per tick after the stealth pass: an Ambush-camouflaged squad hides while it stands
    /// still in cover (a team weapon set up in place counts) and has not just fired.
    pub(crate) fn step_ambush_camo(&mut self) {
        let tick = self.tick;
        let calm_ticks = (AMBUSH_OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32).round() as u64;
        for sq in self.squads.values_mut() {
            if !sq.has_upgrade(SquadUpgrade::AmbushCamo) {
                continue;
            }
            // `ambush_camouflage_upgrade`: infantry in light or heavy cover, team weapons
            // set up in place, not retreating and out of combat for 5 s.
            let active = sq.models > 0
                && !sq.retreating
                && sq.boarded_in.is_none()
                && sq.garrisoned_in.is_none();
            let stationary =
                sq.cur_speed < 0.25 && sq.target_pos.is_none() && sq.waypoints.is_empty();
            let placed = if sq.role.is_team_weapon() {
                stationary
            } else {
                sq.cover != CoverLevel::Open && sq.cur_speed < 0.25
            };
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm_ticks);
            sq.stealthed = active && placed && calm && sq.stealth_reveal_ticks == 0;
        }
        self.m22.ambush_until.retain(|_, until| *until > tick);
    }

    /// A camouflaged ambusher opening fire: it breaks camouflage and fights with the ambush
    /// bonus for [`AMBUSH_BONUS_SECS`].
    pub(crate) fn note_ambush_shot(&mut self, squad_id: SquadId) {
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if !sq.has_upgrade(SquadUpgrade::AmbushCamo) {
            return;
        }
        if sq.stealthed {
            let until = tick + (AMBUSH_BONUS_SECS * SIM_TICK_HZ as f32).round() as u64;
            self.m22.ambush_until.insert(squad_id, until);
        }
        sq.stealthed = false;
        sq.stealth_reveal_ticks = sq
            .stealth_reveal_ticks
            .max((AMBUSH_REVEAL_SECS * SIM_TICK_HZ as f32).round() as u32);
    }

    /// `(accuracy, damage)` multipliers of a squad's ambush first strike, `(1, 1)` otherwise.
    pub fn ambush_strike_mults(&self, squad_id: SquadId) -> (f32, f32) {
        if self
            .m22
            .ambush_until
            .get(&squad_id)
            .is_some_and(|&t| t > self.tick)
        {
            (AMBUSH_ACCURACY_MULT, AMBUSH_DAMAGE_MULT)
        } else {
            (1.0, 1.0)
        }
    }

    // -----------------------------------------------------------------------------------
    // 7. Directional smoke runs
    // -----------------------------------------------------------------------------------

    /// Slot `slot` of `player_id`'s commander aimed along `start -> end`. Only smoke runs are
    /// directional; any other slot falls back to its point-target use at `end`.
    pub(crate) fn use_directional_commander_ability(
        &mut self,
        player_id: PlayerId,
        slot: u8,
        start: (f32, f32),
        end: (f32, f32),
    ) {
        let Some(commander) = self.active_retail_commander(player_id) else {
            return;
        };
        let Some(row) = commander.doctrine().get(slot as usize).copied() else {
            return;
        };
        // Milestone 55 (BUG-096): a directional air strike flies the drag, centred on the
        // click; a drag under 1 m comes in from the caster's base.
        if !row.is_smoke_plane_run() && crate::m55::doctrine_directional_air_strike(row).is_some() {
            let (dx, dz) = (end.0 - start.0, end.1 - start.1);
            if dx * dx + dz * dz >= 1.0 {
                self.m55_call_directional(player_id, slot, start, dx.atan2(dz));
            } else {
                self.use_retail_commander_ability(player_id, slot, start.0, start.1);
            }
            return;
        }
        if !row.is_smoke_plane_run() {
            self.use_retail_commander_ability(player_id, slot, end.0, end.1);
            return;
        }
        if self.retail_ability_block(player_id, slot).is_some() {
            return;
        }
        // No vision needed; an HQ sector still refuses the run.
        let (mx, mz) = ((start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5);
        if let Some(block) = self.retail_ability_target_block(player_id, slot, mx, mz) {
            self.push_ticker(mx, mz, block.ticker_text(), TickerKind::Bounce);
            return;
        }
        let Some(terms) = self.doctrine_terms(player_id, row) else {
            return;
        };
        {
            let p = &mut self.players[player_id as usize];
            p.resources.manpower -= terms.manpower;
            p.resources.munitions -= terms.munitions;
            p.resources.fuel -= terms.fuel;
            if terms.recharge_secs > 0.0 && !terms.is_passive {
                p.doctrine_cooldowns
                    .insert(row.rgd_path.to_string(), terms.recharge_secs);
            }
        }
        let name = self
            .stats
            .doctrine_ability(row.rgd_path)
            .map(|s| s.display_name.clone())
            .unwrap_or_else(|| row.name.to_string());
        self.launch_smoke_run(player_id, start, end, name);
    }

    /// Send a smoke-run plane along `start -> end` (clamped to [`SMOKE_RUN_MAX_LENGTH_M`];
    /// a click with no drag runs toward the map centre). Returns the aircraft id.
    pub fn launch_smoke_run(
        &mut self,
        player_id: PlayerId,
        start: (f32, f32),
        end: (f32, f32),
        name: String,
    ) -> u32 {
        let team = self.players.get(player_id as usize).map_or(0, |p| p.team);
        let mut start = start;
        let (mut dx, mut dz) = (end.0 - start.0, end.1 - start.1);
        let mut len = (dx * dx + dz * dz).sqrt();
        if len < 1.0 {
            // A plain click: fly from the player's side across the target, centred on it.
            let (hx, hz) = self
                .players
                .get(player_id as usize)
                .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
            let (tx, tz) = (start.0 - hx, start.1 - hz);
            let tl = (tx * tx + tz * tz).sqrt().max(0.01);
            dx = tx / tl * SMOKE_RUN_MAX_LENGTH_M;
            dz = tz / tl * SMOKE_RUN_MAX_LENGTH_M;
            len = SMOKE_RUN_MAX_LENGTH_M;
            start = (start.0 - dx * 0.5, start.1 - dz * 0.5);
        }
        let k = (SMOKE_RUN_MAX_LENGTH_M / len).min(1.0);
        let end = (start.0 + dx * k, start.1 + dz * k);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let mut plane = ActiveAircraft {
            id,
            owner: player_id,
            team,
            mission: AircraftMission::SmokeRun,
            start_x: start.0,
            start_z: start.1,
            end_x: end.0,
            end_z: end.1,
            x: 0.0,
            z: 0.0,
            yaw: dx.atan2(dz),
            flown_m: 0.0,
            speed_mps: SMOKE_PLANE_SPEED_MPS,
            sight_radius_m: SMOKE_PLANE_SIGHT_M,
            drops_done: 0,
            drops_total: SMOKE_RUN_DROPS,
            name: name.clone(),
        };
        let (px, pz) = plane.pos_at(0.0);
        plane.x = px;
        plane.z = pz;
        self.active_aircraft.push(plane);
        self.push_ticker(
            start.0,
            start.1,
            format!("{} INBOUND!", name.to_uppercase()),
            TickerKind::Xp,
        );
        id
    }

    /// Per tick: aircraft fly on, see around themselves and make their drops.
    pub(crate) fn step_aircraft(&mut self) {
        let mut smoke: Vec<(f32, f32)> = Vec::new();
        let mut sight: Vec<(TeamId, f32, f32, f32)> = Vec::new();
        for a in &mut self.active_aircraft {
            a.flown_m += a.speed_mps * SIM_DT;
            let (x, z) = a.pos_at(a.flown_m);
            a.x = x;
            a.z = z;
            while a.drops_done < a.drops_total && a.flown_m >= a.drop_at(a.drops_done) {
                let (dx, dz) = a.pos_at(a.drop_at(a.drops_done));
                smoke.push((dx, dz));
                a.drops_done += 1;
            }
            // The forward sight cone, as its inscribed circle ahead of the plane.
            let (fx, fz) = (a.yaw.sin(), a.yaw.cos());
            sight.push((
                a.team,
                x + fx * SMOKE_PLANE_SIGHT_AHEAD_M,
                z + fz * SMOKE_PLANE_SIGHT_AHEAD_M,
                a.sight_radius_m,
            ));
        }
        self.active_aircraft.retain(|a| a.flown_m < a.path_len());
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        for (team, x, z, r) in sight {
            // Nothing to lift beyond the map edge.
            if x.abs() > hw + r || z.abs() > hh + r {
                continue;
            }
            // Refreshed every tick and gone a tick later: the fog follows the plane and its
            // wake lingers ([`SimWorld::linger_expiring_recon`]).
            self.recon_reveals.push(ReconReveal {
                team,
                x,
                z,
                radius: r,
                remaining_secs: SIM_DT * 1.5,
            });
        }
        for (x, z) in smoke {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x,
                z,
                radius: SMOKE_RUN_RADIUS_M,
                remaining_secs: SMOKE_RUN_SMOKE_SECS,
            });
        }
    }
}

/// Squads whose `squad_upgrade_ext` lists `ambush_camou_package` (Wehrmacht side):
/// `grenadier_squad_mp`, `panzer_grenadier_squad_mp`, `mg42_heavy_machine_gun_squad_mp`.
/// The PaK 40 crew does not carry it in this build. Offline squads without a retail stem
/// count by role (line infantry, elite infantry, machine gun).
pub fn ambush_camo_squad(sq: &Squad) -> bool {
    if is_jaeger_command_squad(sq) {
        return false;
    }
    match sq.retail_squad.as_str() {
        "grenadier_squad_mp" | "panzer_grenadier_squad_mp" | "mg42_heavy_machine_gun_squad_mp" => {
            true
        }
        "" => matches!(
            sq.role,
            SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::MachineGun
        ),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------
// 8. US Forces and British base modules
// ---------------------------------------------------------------------------------------

/// Pending smoke shells of a base artillery smoke mission: `(seconds left, x, z, radius)`.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct PendingSmokeShell {
    secs: f32,
    x: f32,
    z: f32,
    radius: f32,
}

/// Fallback pad offsets `(side, forward)` tried after a module's own offset.
const PAD_ALTERNATES: [(f32, f32); 10] = [
    (24.0, -6.0),
    (-24.0, -6.0),
    (20.0, -20.0),
    (-20.0, -20.0),
    (28.0, 10.0),
    (-28.0, 10.0),
    (12.0, -28.0),
    (-12.0, -28.0),
    (32.0, -14.0),
    (-32.0, -14.0),
];

impl SimWorld {
    /// Lay `pid`'s base module pads (US Forces and British only) on clear ground beside the
    /// HQ, each module on its own pad.
    pub(crate) fn lay_base_module_pads(&mut self, pid: PlayerId) {
        let Some((hx, hz, team, faction)) = self
            .players
            .get(pid as usize)
            .map(|p| (p.hq_x, p.hq_z, p.team, p.faction))
        else {
            return;
        };
        let kinds = BaseModuleKind::for_faction(faction);
        if kinds.is_empty() {
            return;
        }
        let hq_yaw = self
            .buildings
            .iter()
            .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
            .map_or_else(|| (-hx).atan2(-hz), |b| b.yaw);
        let (fx, fz) = (hq_yaw.sin(), hq_yaw.cos());
        let (rx, rz) = (fz, -fx);
        let hw = self.playable_width * 0.47;
        let hh = self.playable_height * 0.47;
        let at = |side: f32, fwd: f32| {
            (
                (hx + rx * side + fx * fwd).clamp(-hw, hw),
                (hz + rz * side + fz * fwd).clamp(-hh, hh),
            )
        };
        let mut taken: Vec<(f32, f32)> = Vec::new();
        let mut taken_usf: Vec<(f32, f32, f32)> = Vec::new();
        for &kind in kinds {
            let footprint = kind.building().unwrap_or(BuildingKind::BaseBunker);
            // BUG-251 (M68): US Forces pads try the inner ring first, spaced by footprint.
            if faction == Faction::UsForces {
                let r = crate::m68::usf_module_radius(kind);
                let inner = std::iter::once(kind.pad_offset())
                    .chain(crate::m68::usf_inner_pad_alternates())
                    .map(|(side, fwd)| at(side, fwd))
                    .find(|&(x, z)| self.usf_pad_clear(x, z, footprint, r, &taken_usf, None));
                if let Some(site) = inner {
                    taken.push(site);
                    taken_usf.push((site.0, site.1, r));
                    let id = self.m22.next_module_id;
                    self.m22.next_module_id += 1;
                    self.base_modules.push(BaseModule {
                        id,
                        owner: pid,
                        team,
                        kind,
                        x: site.0,
                        z: site.1,
                        yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                        state: BaseModuleState::Pad,
                        progress: 0.0,
                        hp: 0.0,
                        max_hp: kind.max_hp(),
                        building_id: None,
                    });
                    // BUG-524 (M85): a post stands from the start, before its officer comes.
                    if kind.building().is_some() {
                        self.nav.set_obstacle_disc(site.0, site.1, r, true);
                    }
                    continue;
                }
            }
            // BUG-462 (M82): the British posts are the HQ's wings, with the two racks between
            // them, spaced by footprint (the 13.5 m building spacing always failed there).
            if faction == Faction::British
                && let Some(site) = self.m82_british_pad_site(pid, kind, &at, &taken_usf)
            {
                taken.push(site);
                taken_usf.extend(Self::m85_post_discs(kind, site, hq_yaw));
                let id = self.m22.next_module_id;
                self.m22.next_module_id += 1;
                self.base_modules.push(BaseModule {
                    id,
                    owner: pid,
                    team,
                    kind,
                    x: site.0,
                    z: site.1,
                    yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                    state: BaseModuleState::Pad,
                    progress: 0.0,
                    hp: 0.0,
                    max_hp: kind.max_hp(),
                    building_id: None,
                });
                continue;
            }
            let site = std::iter::once(kind.pad_offset())
                .chain(PAD_ALTERNATES)
                .map(|(side, fwd)| at(side, fwd))
                .find(|&(x, z)| {
                    self.can_place_building(x, z, footprint)
                        && !self.nav.is_blocked_world(x, z)
                        && taken
                            .iter()
                            .all(|&(tx, tz)| dist_sq(tx, tz, x, z) >= 13.0 * 13.0)
                })
                .unwrap_or_else(|| {
                    let (side, fwd) = kind.pad_offset();
                    at(side, fwd)
                });
            taken.push(site);
            let id = self.m22.next_module_id;
            self.m22.next_module_id += 1;
            let max_hp = kind.max_hp();
            self.base_modules.push(BaseModule {
                id,
                owner: pid,
                team,
                kind,
                x: site.0,
                z: site.1,
                yaw: wrap_angle(hq_yaw + kind.pad_turn()),
                state: BaseModuleState::Pad,
                progress: 0.0,
                hp: 0.0,
                max_hp,
                building_id: None,
            });
            if faction == Faction::UsForces && kind.building().is_some() {
                let r = crate::m68::usf_module_radius(kind);
                self.nav.set_obstacle_disc(site.0, site.1, r, true);
            }
        }
    }

    /// The pad a raised US Forces / British post of `kind` stands on, if `player_id` has one
    /// and the post fits there.
    pub(crate) fn module_pad_for_building(
        &self,
        player_id: PlayerId,
        kind: BuildingKind,
    ) -> Option<(f32, f32)> {
        let m = self
            .base_modules
            .iter()
            .find(|m| m.owner == player_id && m.kind.building() == Some(kind))?;
        let fits = if m.kind.faction() == Faction::British {
            // BUG-462 (M82): the post is a wing of the HQ, on its own pad.
            let discs = Self::m85_post_discs(m.kind, (m.x, m.z), self.base_front(player_id));
            self.m82_british_pad_clear(&discs, &[], Some(m.id))
        } else if m.kind.faction() == Faction::UsForces {
            // BUG-251 (M68): an inner-ring US pad is spaced by footprint, not 13.5 m.
            self.usf_pad_clear(
                m.x,
                m.z,
                kind,
                crate::m68::usf_module_radius(m.kind),
                &[],
                Some(m.id),
            )
        } else {
            self.can_place_building(m.x, m.z, kind)
        };
        fits.then_some((m.x, m.z))
    }

    /// Whether a destroyed `b` stays as a repairable husk instead of rubble: the HQ, and the
    /// US Forces and British command posts (base modules).
    pub(crate) fn building_leaves_husk(&self, b: &PlacedBuilding) -> bool {
        if b.kind == BuildingKind::Hq {
            return true;
        }
        let faction = self.players.get(b.owner as usize).map(|p| p.faction);
        matches!(faction, Some(Faction::UsForces | Faction::British))
            && matches!(
                b.kind,
                BuildingKind::Barracks
                    | BuildingKind::SupportDepot
                    | BuildingKind::MotorPool
                    | BuildingKind::TankDepot
            )
    }

    /// Seconds an engineer squad takes to rebuild a husk of `b` from nothing.
    pub(crate) fn husk_rebuild_secs(&self, b: &PlacedBuilding) -> f32 {
        if b.kind == BuildingKind::Hq {
            26.0
        } else {
            (b.max_hp / BASE_MODULE_REPAIR_HP_PER_SEC).max(10.0)
        }
    }

    /// Whether `player_id`'s module of `kind` works (built and not wrecked). A player without
    /// that module (another army) counts as working, so older rules still apply.
    pub fn base_module_functional(&self, player_id: PlayerId, kind: BaseModuleKind) -> bool {
        let mut mine = self
            .base_modules
            .iter()
            .filter(|m| m.owner == player_id && m.kind == kind)
            .peekable();
        if mine.peek().is_none() {
            return true;
        }
        mine.any(BaseModule::is_functional)
    }

    /// Whether the weapon racks of `player_id` stand (US Forces and British): a wrecked
    /// rack module hands out nothing until engineers repair it to full health.
    pub(crate) fn weapon_rack_module_ok(&self, player_id: PlayerId) -> bool {
        !self.base_modules.iter().any(|m| {
            m.owner == player_id
                && matches!(
                    m.kind,
                    BaseModuleKind::UsfWeaponRack
                        | BaseModuleKind::BritishWeaponRack
                        | BaseModuleKind::BritishPiatRack
                )
                && m.state == BaseModuleState::Wrecked
                // BUG-463 (M82): a wrecked British rack closes only its own weapon
                // ([`Self::british_rack_in_reach`]).
                && m.kind == BaseModuleKind::UsfWeaponRack
        })
    }

    /// Per tick: modules follow their research (self-construction), their production
    /// building, and the base artillery's pending smoke.
    pub(crate) fn step_base_modules(&mut self) {
        let mut done: Vec<(f32, f32, &'static str)> = Vec::new();
        let solid = self.m86_solid_modules();
        for i in 0..self.base_modules.len() {
            let (owner, kind, state) = {
                let m = &self.base_modules[i];
                (m.owner, m.kind, m.state)
            };
            let tech = kind.tech();
            let researched = self.has_building_tech(owner, tech);
            let progress = self
                .building_tech_progress(owner, tech)
                .map(|(left, total)| (1.0 - left / total.max(0.01)).clamp(0.0, 1.0));
            if let Some(bk) = kind.building() {
                let building = self
                    .buildings
                    .iter()
                    .find(|b| b.owner == owner && b.kind == bk)
                    .map(|b| (b.id, b.hp, b.max_hp, b.is_complete()));
                let m = &mut self.base_modules[i];
                match building {
                    Some((id, hp, max_hp, complete)) => {
                        m.building_id = Some(id);
                        m.max_hp = max_hp;
                        m.hp = hp.max(0.0);
                        m.progress = 1.0;
                        m.state = if complete && hp > 0.0 {
                            BaseModuleState::Built
                        } else {
                            BaseModuleState::Wrecked
                        };
                    }
                    None => {
                        m.building_id = None;
                        match progress {
                            Some(p) => {
                                m.state = BaseModuleState::Constructing;
                                m.progress = p;
                                m.hp = m.max_hp * p.max(0.05);
                            }
                            None if !researched => {
                                m.state = BaseModuleState::Pad;
                                m.progress = 0.0;
                                m.hp = 0.0;
                            }
                            None => {}
                        }
                    }
                }
                continue;
            }
            let m = &mut self.base_modules[i];
            match state {
                BaseModuleState::Pad | BaseModuleState::Constructing => {
                    if researched {
                        m.state = BaseModuleState::Built;
                        m.progress = 1.0;
                        m.hp = m.max_hp;
                        done.push((m.x, m.z, kind.label()));
                    } else if let Some(p) = progress {
                        m.state = BaseModuleState::Constructing;
                        m.progress = p;
                        m.hp = m.max_hp * p.max(0.05);
                    } else {
                        m.state = BaseModuleState::Pad;
                        m.progress = 0.0;
                        m.hp = 0.0;
                    }
                }
                BaseModuleState::Built | BaseModuleState::Wrecked => {}
            }
        }
        self.m86_stamp_modules(&solid);
        for (x, z, label) in done {
            self.push_ticker(
                x,
                z,
                format!("{} READY!", label.to_uppercase()),
                TickerKind::Xp,
            );
        }
        // Base artillery smoke shells land.
        let mut landed = Vec::new();
        for s in &mut self.m22.pending_smoke {
            s.secs -= SIM_DT;
            if s.secs <= 0.0 {
                landed.push(*s);
            }
        }
        self.m22.pending_smoke.retain(|s| s.secs > 0.0);
        for s in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x: s.x,
                z: s.z,
                radius: s.radius,
                remaining_secs: SMOKE_RUN_SMOKE_SECS,
            });
        }
        for cd in self.m22.artillery_cd.values_mut() {
            *cd = (*cd - SIM_DT).max(0.0);
        }
        self.advance_base_module_repairs();
    }

    /// Damage `module_id` (a weapon rack or the base artillery; command posts take damage as
    /// their production building). At zero health it becomes a wrecked husk.
    pub(crate) fn damage_base_module(&mut self, module_id: u32, dmg: f32) {
        if dmg <= 0.0 {
            return;
        }
        let Some(m) = self
            .base_modules
            .iter_mut()
            .find(|m| m.id == module_id && m.kind.building().is_none())
        else {
            return;
        };
        if !matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked) || m.hp <= 0.0 {
            return;
        }
        m.hp = (m.hp - dmg).max(0.0);
        if m.hp <= 0.0 {
            m.state = BaseModuleState::Wrecked;
            let (x, z, label) = (m.x, m.z, m.kind.label());
            self.push_ticker(
                x,
                z,
                format!("{} WRECKED!", label.to_uppercase()),
                TickerKind::Critical,
            );
        }
    }

    /// A blast at `(x, z)` hurts the enemy weapon racks and base artillery inside it.
    pub(crate) fn blast_base_modules(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        dmg: f32,
        attacker: Option<TeamId>,
    ) {
        let hits: Vec<(u32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.building().is_none() && m.hp > 0.0 && Some(m.team) != attacker)
            .filter_map(|m| {
                let reach = radius + 3.0;
                let d = dist_sq(m.x, m.z, x, z).sqrt();
                (d <= reach).then(|| (m.id, dmg * (1.0 - d / reach).clamp(0.2, 1.0) * 0.85))
            })
            .collect();
        for (id, amount) in hits {
            self.damage_base_module(id, amount);
        }
    }

    /// Nearest enemy weapon rack or base artillery a squad at `(x, z)` of `team` may shoot
    /// at within `range`: `(module id, squared distance, x, z)`.
    pub(crate) fn nearest_enemy_base_module(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        range: f32,
    ) -> Option<(u32, f32, f32, f32)> {
        self.base_modules
            .iter()
            .filter(|m| m.team != team && m.kind.building().is_none() && m.hp > 0.0)
            .filter(|m| matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked))
            .map(|m| (m.id, dist_sq(x, z, m.x, m.z), m.x, m.z))
            .filter(|&(_, d2, mx, mz)| {
                d2 <= range * range && self.is_point_visible_to_team(team, mx, mz)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Engineers of `player_id` walk to a damaged or wrecked module and repair it.
    pub(crate) fn order_repair_base_module(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        module_id: u32,
    ) {
        let Some((mx, mz, building)) = self
            .base_modules
            .iter()
            .find(|m| m.id == module_id && m.owner == player_id)
            .map(|m| (m.x, m.z, m.building_id))
        else {
            return;
        };
        // A command post is its production building: repair it the usual way.
        if let Some(bid) = building {
            self.apply_commands(
                player_id,
                &[SimCommand::ConstructBuilding {
                    squad_id,
                    building_id: bid,
                }],
            );
            return;
        }
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.models > 0
                    && !s.retreating
                    && s.role == SquadRole::Pioneer
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        let path = self.nav.find_path_for(sx, sz, mx, mz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.capturing_point = None;
            sq.desired_facing = None;
            sq.waypoints = if path.is_empty() {
                vec![(mx, mz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
            sq.order = OrderKind::RepairBaseModule(module_id);
        }
    }

    /// Where a squad repairing `module_id` heads, or `None` once there is nothing to repair.
    pub(crate) fn base_module_repair_site(&self, module_id: u32) -> Option<(f32, f32)> {
        self.base_modules
            .iter()
            .find(|m| m.id == module_id)
            .filter(|m| {
                matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked)
                    && m.hp < m.max_hp - 0.5
            })
            .map(|m| (m.x, m.z))
    }

    fn advance_base_module_repairs(&mut self) {
        let repairers: Vec<(SquadId, u32, f32, f32, f32)> = self
            .squads
            .values()
            .filter_map(|sq| match sq.order {
                OrderKind::RepairBaseModule(mid) if sq.models > 0 && !sq.retreating => {
                    let ratio = (sq.models as f32 / sq.max_models.max(1) as f32).clamp(0.4, 1.5);
                    Some((sq.id, mid, ratio, sq.x, sq.z))
                }
                _ => None,
            })
            .collect();
        let mut finished = Vec::new();
        let mut busy = Vec::new();
        for (sid, mid, ratio, sx, sz) in repairers {
            let Some(m) = self.base_modules.iter_mut().find(|m| m.id == mid) else {
                finished.push((sid, None));
                continue;
            };
            if !matches!(m.state, BaseModuleState::Built | BaseModuleState::Wrecked)
                || m.hp >= m.max_hp - 0.5
            {
                finished.push((sid, None));
                continue;
            }
            if dist_sq(sx, sz, m.x, m.z) > 9.0 * 9.0 {
                continue;
            }
            busy.push(sid);
            m.hp = (m.hp + BASE_MODULE_REPAIR_HP_PER_SEC * ratio * SIM_DT).min(m.max_hp);
            if m.hp >= m.max_hp - 0.5 {
                m.hp = m.max_hp;
                let back = m.state == BaseModuleState::Wrecked;
                // A husk works again only once it is whole.
                m.state = BaseModuleState::Built;
                finished.push((sid, back.then_some((m.x, m.z, m.kind.label()))));
            }
        }
        for sid in busy {
            self.m86_note_work(sid, crate::m86::Work::Repair);
        }
        for (sid, restored) in finished {
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.order = OrderKind::None;
                sq.target_pos = None;
                sq.waypoints.clear();
            }
            if let Some((x, z, label)) = restored {
                self.push_ticker(
                    x,
                    z,
                    format!("{} REPAIRED!", label.to_uppercase()),
                    TickerKind::Xp,
                );
            }
        }
    }

    /// BUG-238 (M66): the indestructible 25-pounders fixed to `player_id`'s standing
    /// British command posts, one per post (see [`BritishBaseGun`]). Empty for other armies
    /// and before a post stands; a wrecked post's gun is gone until it is rebuilt.
    pub fn british_base_guns(&self, player_id: PlayerId) -> Vec<BritishBaseGun> {
        let british = self
            .players
            .get(player_id as usize)
            .is_some_and(|p| p.faction == Faction::British);
        if !british {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (post, origin, salvos) in [
            (
                BaseModuleKind::BritishPlatoonPost,
                BRITISH_PLATOON_POST_GUN_ORIGIN,
                crate::m56::BRITISH_PLATOON_POST_SALVOS,
            ),
            (
                BaseModuleKind::BritishCompanyPost,
                BRITISH_COMPANY_POST_GUN_ORIGIN,
                crate::m56::BRITISH_COMPANY_POST_SALVOS,
            ),
        ] {
            if !self.has_building_tech(player_id, post.tech()) {
                continue;
            }
            let Some(kind) = post.building() else {
                continue;
            };
            let Some(b) = self
                .buildings
                .iter()
                .filter(|b| b.owner == player_id && b.kind == kind && b.is_complete() && b.hp > 0.0)
                .min_by_key(|b| b.id)
            else {
                continue;
            };
            // Building frame: +x right, +z forward along the yaw (`sin`, `cos`).
            let (fx, fz) = (b.yaw.sin(), b.yaw.cos());
            let (rx, rz) = (fz, -fx);
            out.push(BritishBaseGun {
                building_id: b.id,
                post,
                x: b.x + rx * origin.0 + fx * origin.1,
                z: b.z + rz * origin.0 + fz * origin.1,
                yaw: b.yaw,
                salvos,
            });
        }
        out
    }

    /// Recharge left on `player_id`'s base artillery `mode` (s).
    pub fn base_artillery_cooldown(&self, player_id: PlayerId, mode: BaseArtilleryMode) -> f32 {
        self.m22
            .artillery_cd
            .get(&(player_id, mode))
            .copied()
            .unwrap_or(0.0)
    }

    /// Whether `player_id` may call the base artillery mission `mode`. BUG-109 (M58):
    /// retail `howitzer_counter_barrage_commander_mp` requires the player upgrade
    /// `counter_battery`, which only the commander passive
    /// [`crate::m58::BRITISH_COUNTER_BATTERY_PASSIVE`] grants. No commander of patch
    /// 4.0.24336.0 lists that passive, so in a retail match the mission never unlocks; the
    /// sim offered it to every British player with a Platoon Command Post.
    pub fn base_artillery_unlocked(&self, player_id: PlayerId, mode: BaseArtilleryMode) -> bool {
        match mode {
            BaseArtilleryMode::CounterBattery => {
                self.active_retail_commander(player_id).is_some_and(|c| {
                    c.abilities
                        .iter()
                        .any(|a| a.rgd_path == crate::m58::BRITISH_COUNTER_BATTERY_PASSIVE)
                })
            }
            BaseArtilleryMode::HighExplosive | BaseArtilleryMode::Smoke => true,
        }
    }

    /// The British base 25-pounders fire `mode` at `(x, z)`: the Platoon Command Post must be
    /// researched, built and whole (a wrecked post fires nothing), the mode off recharge and
    /// paid for, and the target seen. High explosive is not a free button on the post: a
    /// living spotter (Infantry Section pyrotechnics, Artillery Officer, British sniper,
    /// Forward Assembly, or a commander 25-pounder with fire support) must call it for 45
    /// munitions, and every standing post and commander 25-pounder answers
    /// ([`crate::m56::british_he_mission`]). Counter-battery picks the nearest enemy artillery seen within
    /// [`BASE_COUNTER_BATTERY_RADIUS_M`] of the click.
    pub(crate) fn fire_base_artillery(
        &mut self,
        player_id: PlayerId,
        mode: BaseArtilleryMode,
        x: f32,
        z: f32,
    ) {
        let Some((team, faction)) = self
            .players
            .get(player_id as usize)
            .map(|p| (p.team, p.faction))
        else {
            return;
        };
        if faction != Faction::British {
            return;
        }
        // BUG-109 (M58): Counter Battery needs the commander's `counter_battery` upgrade.
        if !self.base_artillery_unlocked(player_id, mode) {
            self.push_ticker(
                x,
                z,
                "NEEDS THE COUNTER BATTERY DOCTRINE!",
                TickerKind::Bounce,
            );
            return;
        }
        let he = if mode == BaseArtilleryMode::HighExplosive {
            if crate::m56::british_he_mission(self, player_id).is_none() {
                return;
            }
            // The marker is thrown by a spotter: it must reach the target. Retail
            // `can_target_in_fow` is true, so the fog does not stop the call.
            match crate::m56::british_he_mission_at(self, player_id, x, z) {
                Some(m) => Some(m),
                None => {
                    self.push_ticker(x, z, "NO SPOTTER IN RANGE!", TickerKind::Bounce);
                    return;
                }
            }
        } else {
            if !crate::m56::british_post_standing(
                self,
                player_id,
                BaseModuleKind::BritishPlatoonPost,
            ) {
                return;
            }
            None
        };
        if self.base_artillery_cooldown(player_id, mode) > 0.0 {
            return;
        }
        if he.is_none() && !self.is_point_visible_to_team(team, x, z) {
            self.push_ticker(
                x,
                z,
                DoctrineTargetBlock::FogOfWar.ticker_text(),
                TickerKind::Bounce,
            );
            return;
        }
        let (mun, recharge, shells, spread, radius, damage) = base_artillery_mission(mode);
        let recharge = he.map_or(recharge, |m| m.recharge_secs);
        if self.players[player_id as usize].resources.munitions < mun {
            return;
        }
        let (tx, tz) = if mode == BaseArtilleryMode::CounterBattery {
            match self.nearest_enemy_artillery(team, x, z, BASE_COUNTER_BATTERY_RADIUS_M) {
                Some(p) => p,
                None => {
                    self.push_ticker(x, z, "NO ENEMY ARTILLERY!", TickerKind::Bounce);
                    return;
                }
            }
        } else {
            (x, z)
        };
        self.players[player_id as usize].resources.munitions -= mun;
        self.m22.artillery_cd.insert((player_id, mode), recharge);
        if mode == BaseArtilleryMode::Smoke {
            for i in 0..shells {
                let ox = (self.next_rand_f32() - 0.5) * spread;
                let oz = (self.next_rand_f32() - 0.5) * spread;
                self.m22.pending_smoke.push(PendingSmokeShell {
                    secs: BASE_ARTILLERY_DELAY_SECS + i as f32 * BASE_ARTILLERY_INTERVAL_SECS,
                    x: tx + ox,
                    z: tz + oz,
                    radius,
                });
            }
        } else {
            // BUG-481 (M84b): red signal smoke now, then each gun at its own pace. BUG-238
            // (M66): the shells leave the posts' own 25-pounders, Anvil's airbursts off-map.
            self.m84_call_barrage(
                player_id,
                team,
                (tx, tz),
                he.is_none().then_some(shells),
                spread * 0.5,
                radius,
                damage,
                he.map_or(0, |m| m.airburst_shells),
            );
        }
        let label = match mode {
            BaseArtilleryMode::HighExplosive => "25-POUNDER BARRAGE!",
            BaseArtilleryMode::Smoke => "25-POUNDER SMOKE!",
            BaseArtilleryMode::CounterBattery => "COUNTER-BATTERY FIRE!",
        };
        self.push_ticker(tx, tz, label, TickerKind::Critical);
    }

    /// Nearest enemy artillery `team` sees within `reach` of `(x, z)`: mortars, rocket
    /// artillery and howitzers, or a mortar pit.
    fn nearest_enemy_artillery(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        reach: f32,
    ) -> Option<(f32, f32)> {
        let squads = self
            .squads
            .iter()
            .filter(|(_, s)| {
                s.team != team
                    && s.models > 0
                    && matches!(s.role, SquadRole::Mortar | SquadRole::RocketArtillery)
            })
            .filter(|(id, _)| self.is_squad_visible_to_team(**id, team))
            .map(|(_, s)| (s.x, s.z));
        let pits = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.team != team && d.kind == FieldDefenseKind::MortarPit)
            .filter(|d| self.is_point_visible_to_team(team, d.x, d.z))
            .map(|d| (d.x, d.z));
        squads
            .chain(pits)
            .filter(|&(px, pz)| dist_sq(px, pz, x, z) <= reach * reach)
            .min_by(|a, b| dist_sq(a.0, a.1, x, z).total_cmp(&dist_sq(b.0, b.1, x, z)))
    }
}

// ---------------------------------------------------------------------------------------
// 4. Jaeger Command Squad (`jaeger_officer_squad_mp`)
// ---------------------------------------------------------------------------------------

/// Retail stem of the Jaeger Command Squad the `jaeger_commander` call-in fields.
pub const JAEGER_COMMAND_SQUAD: &str = "jaeger_officer_squad_mp";
/// `squad_loadout_ext`: five `jaeger_officer_mp`.
pub const JAEGER_COMMAND_MODELS: u32 = 5;
/// `jaeger_officer_mp` `health_ext.hitpoints`.
pub const JAEGER_COMMAND_HP: f32 = 80.0;
/// `jaeger_officer_mp` `sight_ext.sight_package.outer_radius`.
pub const JAEGER_COMMAND_SIGHT_M: f32 = 42.0;
/// `jaeger_officer_mp` `combat_ext.target_size`.
pub const JAEGER_COMMAND_TARGET_SIZE: f32 = 0.91;
/// `jaeger_officer_mp` `moving_ext.speed_max`.
pub const JAEGER_COMMAND_SPEED: f32 = 3.0;
/// `squad_population_ext.personnel_pop` 3 plus `population_ext.personnel_pop` 1 for each
/// of the five `jaeger_officer_mp` (BUG-145: the squad share alone was counted before).
pub const JAEGER_COMMAND_POP: u32 = 8;
/// `squad_action_apply_ext`: three permanent `jaeger_g43_rifle_item_mp` at spawn.
pub const JAEGER_COMMAND_G43_CARRIERS: u32 = 3;

/// Retail weapon of `jaeger_g43_rifle_item_mp`.
pub const JAEGER_G43_WEAPON: &str = "jaeger_g43_rifle_mp";

/// Whether `sq` is the Jaeger Command Squad.
pub fn is_jaeger_command_squad(sq: &Squad) -> bool {
    sq.retail_squad == JAEGER_COMMAND_SQUAD
}

/// The Jaeger Command Squad's offline blueprint, built on the Grenadier blueprint (the
/// soldiers' `grenadier_kar_98k_rifle_mp`), never the Panzergrenadier one: retail
/// `jaeger_officer_mp` carries a Kar 98k and a flare pistol, and three of the five also get
/// a G43 at spawn ([`jaeger_g43_weapon`]).
pub fn jaeger_command_blueprint(grenadier: &UnitBlueprintStats) -> UnitBlueprintStats {
    let mut bp = grenadier.clone();
    bp.display_name = "Jaeger Command Squad".to_string();
    bp.help_text = "Jaeger officer squad: camouflaged in cover, rifle grenades, flares and \
                    interrogation."
        .to_string();
    bp.brief_text = "Officer, anti-infantry.".to_string();
    bp.role = SquadRole::EliteInfantry;
    bp.models = JAEGER_COMMAND_MODELS;
    bp.hp_per_model = JAEGER_COMMAND_HP;
    bp.vision_radius = JAEGER_COMMAND_SIGHT_M;
    bp.target_size = JAEGER_COMMAND_TARGET_SIZE;
    bp.speed = JAEGER_COMMAND_SPEED;
    bp.popcap = JAEGER_COMMAND_POP;
    bp.retail_squad = JAEGER_COMMAND_SQUAD.to_string();
    bp
}

/// `jaeger_g43_rifle_mp` (`AttribArchive.sga`): damage 16, range 6 / 18 / 35 m, accuracy
/// 0.633 / 0.483 / 0.426, cooldown 0.5-1.0 s (x0.25 / 0.75 / 1.5), reload 2.0-3.5 s every
/// 8 shots, fire aim 0.25-0.5 s (x0.25 / 1.5 / 3.5), wind-down 0.25 s, moving accuracy x0.8
/// and cooldown x0.5. Cover tables and area effect follow the Kar 98k `base`.
pub fn jaeger_g43_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "G43 Rifle".to_string();
    w.damage = 16.0;
    (w.range_near, w.range_mid, w.range_far) = (6.0, 18.0, 35.0);
    (w.acc_near, w.acc_mid, w.acc_far) = (0.633, 0.483, 0.426);
    (w.pen_near, w.pen_mid, w.pen_far) = (1.0, 1.0, 1.0);
    w.cooldown_secs = 0.75;
    (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.25, 0.75, 1.5);
    w.reload_secs = 2.75;
    w.mag_size = 9;
    w.rounds_per_burst = 1;
    w.aim_time_secs = 0.375;
    (w.aim_mult_near, w.aim_mult_mid, w.aim_mult_far) = (0.25, 1.5, 3.5);
    w.wind_up_secs = 0.0;
    w.wind_down_secs = 0.25;
    w.moving_acc_mult = 0.8;
    w.moving_cooldown_mult = 0.5;
    w.disable_moving_firing = false;
    w.suppression_per_shot = 0.0;
    w
}

impl SimWorld {
    /// A freshly fielded Jaeger Command Squad: three G43s and Ambush camouflage from the
    /// start (`squad_action_apply_ext`: `slot_item_add` x3, `upgrade_add
    /// ambush_camou_package`).
    pub(crate) fn outfit_jaeger_command_squad(sq: &mut Squad) {
        if !is_jaeger_command_squad(sq) {
            return;
        }
        // Milestone 63 (BUG-205): the live blueprint already hands out the retail
        // `jaeger_g43_rifle_mp` ([`UnitBlueprintStats::spawn_weapons`]); this hand-made copy
        // is the offline stand-in and now carries the G43's own stem, not the Kar 98k's.
        if !sq
            .slot_weapons
            .iter()
            .any(|s| s.weapon.weapon_stem == JAEGER_G43_WEAPON || s.weapon.name == "G43 Rifle")
        {
            let mut weapon = jaeger_g43_weapon(&sq.weapon);
            weapon.weapon_stem = JAEGER_G43_WEAPON.to_string();
            let mag = weapon.mag_size.max(1);
            sq.slot_weapons.push(SlotWeapon {
                upgrade: None,
                commander_upgrade: None,
                weapon,
                carriers: JAEGER_COMMAND_G43_CARRIERS,
                cooldown_secs: 0.0,
                mag_remaining: mag,
                // `jaeger_g43_rifle_item_mp`: `slot_size` 0, `drop_rate` 0.
                fixed: true,
                item_slots: 0,
            });
        }
        if !sq.squad_upgrades.contains(&SquadUpgrade::AmbushCamo) {
            sq.squad_upgrades.push(SquadUpgrade::AmbushCamo);
        }
    }
}
