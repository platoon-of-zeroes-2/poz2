//! Milestone 42 lane A: the last unsimulated retail engineer constructions and a handful of
//! iconic faction mechanics.
//!
//! Retail sources (patch 4.0.24336.0, read live from `AttribArchive.sga`; the live tests in
//! `m42_sim_tests.rs` check every number below against the installed game):
//!
//! 1. **Howitzer emplacements.** `howitzer_105mm_le_fh18_mp` (Pioneers),
//!    `okw_howitzer_105mm_le_fh18_mp` (Sturmpioneers), `m1937_152mm_ml_20_artillery_mp` and
//!    `m1931_203mm_b-4_howitzer_artillery_commander_mp` (Combat Engineers) are built at their
//!    retail `cost_ext/time_cost` (leFH 160 MP / 50 fuel / 240 s, ML-20 160/50/240, B-4
//!    100/50/240) and, once finished, become their crewed retail squad
//!    ([`HOWITZER_EMPLACEMENTS`]) with the squad's own retail barrages from the kit table
//!    (B-4 `b4_203mm_barrage_commander_mp`: 3 shells of 400, AoE 12 m, 35-332.5 m, 90 s;
//!    ML-20 `ml_20_152mm_barrage_ability_mp`: 9 x 200, 8 m, 35-250 m, 70 s; leFH
//!    `howitzer_105mm_barrage_ability_mp`: 10 x 160, 8 m, 35-250 m, 70 s). The gun stays on
//!    its emplacement; a wiped crew leaves the usual abandoned team weapon that any infantry
//!    can recrew, and a recrewed gun is held on the emplacement again. Built guns answer enemy
//!    barrages (counter-battery) until [`crate::SimCommand::ToggleEmplacementCounterBattery`]
//!    switches it off.
//! 2. **Airborne Rally Point** (`soviet_rally_point_airbourne_mp`, 240 hp, 100 MP / 15 fuel,
//!    90 s): `spawner_ext/reinforce_radius` 20 m, `repair_station_ext` medics (`medic_mp`,
//!    30 m) and the `airbourne_retreat_point_mp` retreat point (`initial_delay_time` 10 s):
//!    once standing [`RALLY_POINT_RETREAT_DELAY_SECS`], the owner's infantry retreat to it
//!    when it is nearer than the HQ.
//! 3. **British Brace** (`brit_emplacement_braced_mp`): `duration_time` 20 s,
//!    `recharge_time` 75 s, `health_maximum_modifier` x4 (every hit counts a quarter),
//!    `armor_modifier` +5 and `enable_weapon_modifier` -1 on every hardpoint (the emplacement
//!    holds its fire while braced). Works on the Bofors, the 17-pounder and the mortar pit.
//! 4. **USF Fighting Position** (`fighting_position_mp`, 400 hp): `hold_ext/num_squad_slots`
//!    1 infantry squad (Heavy cover inside), `fighting_position_mg_addition_mp` .50 cal
//!    (60 munitions, the existing [`crate::SimCommand::UpgradeBunker`] MG upgrade). Retail
//!    offers no mortar upgrade on it.
//! 5. **OKW sWS trucks.** An OKW `BuildStructure` of the Battlegroup, Mechanized Regiment or
//!    Schwerer Panzer HQ pays the building's price and sends an `sws_halftrack_squad_mp` from
//!    the HQ. It drives to the site (it can be shot and destroyed on the way) and unpacks into
//!    the headquarters there, which sets up over its build time.
//! 6. **USF vehicle crews** (`vehicle_crew_squad_mp`): the existing
//!    [`crate::SimCommand::DismountVehicleCrew`] now needs the vehicle stopped; the crew
//!    auto-repairs its parked vehicle (`vehicle_crew_auto_repair`: 10 m, 8 s out of combat,
//!    standing still) at the retail `aef_repair_ability_vehicle_crew_mp` rate (1.6 hp per
//!    crewman per second, +0.9 from Vet 2, +0.5 with Elite Vehicle Crews), clearing criticals
//!    at full health, then climbs back in with [`crate::SimCommand::RecrewVehicle`].
//! 7. **Construction rates.** `squad_engineer_ext/construction_rate_multiplier` is 1.0 on all
//!    five builders; the differences are veterancy `construction_rate` modifiers
//!    ([`RETAIL_CONSTRUCT_RATES`]).
//! 8. **Walking medics** ([`MedicRunner`], [`crate::SimWorld::active_medics`]): the medic
//!    attendants of Medical Bunkers, Battlegroup HQs, Soviet HQs, forward HQs and rally
//!    points, plus two runners that jog out of every healing WC54 ambulance.
//! 9. **Craters and plane crashes.** Blasts of [`HEAVY_CRATER_BLAST_RADIUS_M`] or more (B-4,
//!    Sturmtiger) dig deep Heavy-cover craters. Aircraft (`stuka_smoke_bomb_mp`
//!    `health_ext/hitpoints` 1000) take fire from flak emplacements and AA vehicles; one
//!    shot down crashes ahead of its track (`stuka_plane_crash_mp`: 240 damage, 6 m), digs a
//!    Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::m25_constructions::ConstructionRuntime;
use crate::protocol::{BuildingKind, FieldDefenseKind};
use crate::*;

// ---------------------------------------------------------------------------------------
// Retail constants
// ---------------------------------------------------------------------------------------

/// Built howitzer emplacements: `(construction ebp, crewed squad sbps)`.
pub const HOWITZER_EMPLACEMENTS: [(&str, &str); 4] = [
    (
        "howitzer_105mm_le_fh18_mp",
        "howitzer_105mm_le_fh18_artillery_mp",
    ),
    (
        "okw_howitzer_105mm_le_fh18_mp",
        "okw_howitzer_105mm_le_fh18_artillery_mp",
    ),
    (
        "m1937_152mm_ml_20_artillery_mp",
        "m1937_152mm_ml_20_artillery_mp",
    ),
    (
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
    ),
];

/// The crewed squad a built howitzer emplacement `ebp` becomes.
pub fn howitzer_emplacement_squad(ebp: &str) -> Option<&'static str> {
    HOWITZER_EMPLACEMENTS
        .iter()
        .find(|(e, _)| *e == ebp)
        .map(|(_, s)| *s)
}

/// Soviet Airborne Rally Point blueprint.
pub const RALLY_POINT_EBP: &str = "soviet_rally_point_airbourne_mp";
/// `soviet_rally_point_airbourne_mp` `spawner_ext/reinforce_radius`.
pub const RALLY_POINT_REINFORCE_M: f32 = 20.0;
/// `repair_station_ext` `repair_radius` of the rally point's medics.
pub const RALLY_POINT_MEDIC_RADIUS_M: f32 = 30.0;
/// `airbourne_retreat_point_mp` `initial_delay_time`: the retreat point opens this long after
/// the rally point stands.
pub const RALLY_POINT_RETREAT_DELAY_SECS: f32 = 10.0;

/// `brit_emplacement_braced_mp` `duration_time`.
pub const BRACE_DURATION_SECS: f32 = 20.0;
/// `brit_emplacement_braced_mp` `recharge_time`.
pub const BRACE_RECHARGE_SECS: f32 = 75.0;
/// `health_maximum_modifier` (multiplication) while braced.
pub const BRACE_HEALTH_MAX_MULT: f32 = 4.0;
/// Damage a braced emplacement takes per point dealt: four times the health, a quarter of
/// the damage.
pub const BRACE_DAMAGE_MULT: f32 = 1.0 / BRACE_HEALTH_MAX_MULT;
/// `armor_modifier` (addition) while braced.
pub const BRACE_ARMOR_ADD: f32 = 5.0;

/// `fighting_position_mp` `hold_ext/num_squad_slots`.
pub const FIGHTING_POSITION_SQUAD_SLOTS: usize = 1;
/// An occupant this close to its fighting position sits inside it (m).
pub const FIGHTING_POSITION_SEAT_M: f32 = 2.5;
/// `fighting_position_mg_addition_mp` `time_cost/cost/munition`.
pub const FIGHTING_POSITION_MG_COST_MUN: f32 = 60.0;

/// The sWS truck unpacks once this close to its site (m).
pub const SWS_DEPLOY_REACH_M: f32 = 3.0;
/// A truck this close (m) to a site it cannot drive onto looks for another beside it.
const SWS_RESITE_M: f32 = 14.0;
/// How it gets about.
const SWS_AGENT: NavAgent = NavAgent::LightTracked;
/// A truck stopped short this often looks for another site ...
const SWS_STOPS: u8 = 2;
/// ... and, when there is none, waits so long.
const SWS_WAIT_TICKS: u64 = 40;

/// `vehicle_crew_auto_repair` `area_info/radius`.
pub const VEHICLE_CREW_AUTO_REPAIR_RADIUS_M: f32 = 10.0;
/// `vehicle_crew_auto_repair` `required_in_state/in_combat_since` (s).
pub const VEHICLE_CREW_OUT_OF_COMBAT_SECS: f32 = 8.0;
/// `aef_repair_ability_vehicle_crew_mp` `heal_action/amount`: hp each crewman adds per second.
pub const VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC: f32 = 1.6;
/// The Vet 2 `heal_action` on top.
pub const VEHICLE_CREW_VET2_REPAIR_BONUS: f32 = 0.9;
/// The `elite_vehicle_crews` `heal_action` on top.
pub const VEHICLE_CREW_ELITE_REPAIR_BONUS: f32 = 0.5;
/// A vehicle faster than this is not stopped: its crew cannot dismount (m/s).
pub const DISMOUNT_MAX_SPEED_MPS: f32 = 0.5;

/// Blasts this wide or wider (B-4 203 mm 12 m, Sturmtiger 14 m, plane crashes) dig deep
/// Heavy-cover craters; smaller shells dig Light-cover ones (m).
pub const HEAVY_CRATER_BLAST_RADIUS_M: f32 = 10.0;
/// Radius and depth of a heavy shell crater (m).
pub const HEAVY_CRATER_RADIUS_M: f32 = 4.5;
pub const HEAVY_CRATER_DEPTH_M: f32 = 1.3;

/// `stuka_smoke_bomb_mp` `health_ext/hitpoints`.
pub const AIRCRAFT_HP: f32 = 1000.0;
/// `stuka_plane_crash_mp` `weapon_bag/damage/max`.
pub const PLANE_CRASH_DAMAGE: f32 = 240.0;
/// `stuka_plane_crash_mp` `area_effect/area_info/radius`.
pub const PLANE_CRASH_RADIUS_M: f32 = 6.0;
/// `stuka_plane_crash_mp` `damage_friendly`: the plane's own side takes this share.
pub const PLANE_CRASH_FRIENDLY_MULT: f32 = 0.025;
/// Impact pit: radius and depth (m). Heavy cover.
pub const PLANE_CRASH_PIT_RADIUS_M: f32 = 6.0;
pub const PLANE_CRASH_PIT_DEPTH_M: f32 = 1.6;
/// Seconds a crash site keeps smoking.
pub const PLANE_CRASH_SMOKE_SECS: f32 = 45.0;
/// `flight_ext/crash_fall_rate` 40 from `preferred_height` 60: the plane glides about 1.5 s
/// along its track before it hits the ground.
pub const PLANE_CRASH_GLIDE_SECS: f32 = 1.5;
/// Crash sites kept for the renderer.
pub const MAX_PLANE_CRASHES: usize = 16;
/// Flak emplacement damage per second against aircraft: one `flak_emplacement_20mm` cycle
/// (2.25 s at 3 rounds/s, 20 damage) every 5.75 s.
pub const FLAK_EMPLACEMENT_AA_DPS: f32 = 2.25 * 3.0 * 20.0 / 5.75;
/// Damage per second an anti-aircraft vehicle (quad .50, Ostwind, flak half-track) puts into
/// an aircraft in range.
pub const AA_VEHICLE_DPS: f32 = 30.0;
/// Ground distance within which anti-aircraft fire reaches a plane (m): the flak
/// emplacement's 40 m.
pub const AA_RANGE_M: f32 = 40.0;

/// Ambulance runners each healing WC54 keeps on the field.
pub const AMBULANCE_RUNNERS: usize = 2;
/// Walking medic jog speed (m/s), the retail medic soldier speed.
pub const MEDIC_RUNNER_SPEED: f32 = crate::attendants::ATTENDANT_SPEED;

/// Ability stem that marks a built howitzer's counter-battery mode in
/// [`crate::m23::M23State::counter_battery`].
pub const EMPLACEMENT_COUNTER_BATTERY_STEM: &str = "m42_emplacement_counter_battery";

/// Retail construction speed of one builder squad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailConstructRate {
    /// Squad blueprint stem.
    pub sbps: &'static str,
    /// `squad_engineer_ext/construction_rate_multiplier`.
    pub base: f32,
    /// `squad_veterancy_ext` `construction_rate` multipliers: `(veterancy rank, multiplier)`.
    pub vet: &'static [(u8, f32)],
}

/// Every retail multiplayer squad whose construction rate is not a plain 1.0
/// (`attrib/sbps/races/**`), plus the five builders.
pub const RETAIL_CONSTRUCT_RATES: &[RetailConstructRate] = &[
    RetailConstructRate {
        sbps: "combat_engineer_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "pioneer_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "rear_echelon_squad_mp",
        base: 1.0,
        vet: &[],
    },
    RetailConstructRate {
        sbps: "assault_pioneer_squad_mp",
        base: 1.0,
        vet: &[(3, 1.118_034), (4, 1.118_034)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_demolition_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "sapper_squad_recovery_mp",
        base: 1.0,
        vet: &[(2, 1.3)],
    },
    RetailConstructRate {
        sbps: "conscript_squad_mp",
        base: 1.0,
        vet: &[(1, 1.35)],
    },
    RetailConstructRate {
        sbps: "assault_engineer_squad_mp",
        base: 1.0,
        vet: &[(1, 1.5)],
    },
    RetailConstructRate {
        sbps: "assault_engineer_squad_5_man_mp",
        base: 1.0,
        vet: &[(1, 1.5)],
    },
];

/// The retail construction-rate multiplier of squad `sbps` at veterancy `vet_level`.
pub fn retail_construct_rate(sbps: &str, vet_level: u8) -> f32 {
    let Some(row) = RETAIL_CONSTRUCT_RATES.iter().find(|r| r.sbps == sbps) else {
        return 1.0;
    };
    row.vet
        .iter()
        .filter(|(rank, _)| *rank <= vet_level)
        .fold(row.base, |acc, (_, m)| acc * m)
}

/// Read `construction_rate_multiplier` and the veterancy `construction_rate` modifiers of
/// squad `sbps` from the archive: `(base, [(rank, multiplier)])`. `None` when the blueprint
/// is missing.
pub fn load_retail_construct_rate(
    vfs: &poz2_vfs::Vfs,
    sbps: &str,
) -> Option<(f32, Vec<(u8, f32)>)> {
    use poz2_rgd::{RgdFile, RgdValue};
    let suffix = format!("/{sbps}.rgd");
    let path = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .find(|p| p.starts_with("attrib/sbps/races/") && p.ends_with(&suffix))?;
    let rgd = RgdFile::parse(&vfs.read(&path).ok()?).ok()?;
    let base = rgd
        .root
        .get_path(&["squad_engineer_ext", "construction_rate_multiplier"])
        .and_then(RgdValue::as_f32)
        .unwrap_or(1.0);
    let rate_key = poz2_rgd::rgd_key_hash("construction_rate");
    let rank_key = poz2_rgd::rgd_key_hash("veterancy_rank");
    fn walk(t: &poz2_rgd::RgdTable, rank: u8, key: u32, out: &mut Vec<(u8, f32)>) {
        for e in &t.entries {
            let Some(child) = e.value.as_table() else {
                continue;
            };
            if e.key_hash == key {
                if let Some(v) = child.get("value").and_then(RgdValue::as_f32) {
                    out.push((rank, v));
                }
                continue;
            }
            walk(child, rank, key, out);
        }
    }
    // `race_list/<race>/info/veterancy_rank_info` repeats the key `veterancy_rank`, once
    // per rank: the `i`-th occurrence is veterancy rank `i + 1`.
    fn ranks_of(t: &poz2_rgd::RgdTable, rank_key: u32, rate_key: u32, out: &mut Vec<(u8, f32)>) {
        let mut rank = 0u8;
        for e in &t.entries {
            let Some(child) = e.value.as_table() else {
                continue;
            };
            if e.key_hash == rank_key {
                rank += 1;
                walk(child, rank, rate_key, out);
                continue;
            }
            ranks_of(child, rank_key, rate_key, out);
        }
    }
    let mut vet = Vec::new();
    if let Some(ranks) = rgd
        .root
        .get_path(&["squad_veterancy_ext", "race_list"])
        .and_then(RgdValue::as_table)
    {
        ranks_of(ranks, rank_key, rate_key, &mut vet);
    }
    Some((base, vet))
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// A finished howitzer emplacement: the site its crewed gun is held on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HowitzerSite {
    pub ebp: String,
    pub sbps: String,
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// The gun squad on it now (`None` until spawned, or while its crew is dead).
    pub squad: Option<SquadId>,
    /// The gun has been fielded once (a later empty site waits for a recrew).
    pub fielded: bool,
}

/// A braced British emplacement.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BraceState {
    /// Seconds left braced (0: not braced).
    pub remaining_secs: f32,
    /// Seconds until Brace can be used again.
    pub cooldown_secs: f32,
}

/// An sWS truck driving to unpack into an OKW headquarters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwsDispatch {
    pub truck: SquadId,
    pub owner: PlayerId,
    pub kind: BuildingKind,
    pub x: f32,
    pub z: f32,
    /// Price paid at the order.
    pub paid: (f32, f32),
    /// How often it has stopped short of its site (M85, BUG-595) ...
    #[serde(default)]
    pub stops: u8,
    /// ... and the tick before which it is not sent on.
    #[serde(default)]
    pub waits_until: u64,
}

/// Where a walking medic comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MedicRunnerSource {
    /// A building or field-defense medic ([`crate::BuildingAttendant`] of that id).
    Attendant { attendant_id: u32 },
    /// A runner of a healing WC54 ambulance.
    Ambulance { squad_id: SquadId },
}

/// What a walking medic is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MedicRunnerState {
    /// Waiting at its post.
    Idle,
    /// Jogging out to a wounded squad.
    Jogging,
    /// Kneeling beside the squad, healing.
    Healing,
    /// Jogging back to its post.
    Returning,
}

/// One walking medic for the renderer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MedicRunner {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub faction: Faction,
    pub source: MedicRunnerSource,
    pub x: f32,
    pub z: f32,
    /// `atan2(dx, dz)`, as [`crate::Squad::facing_yaw`].
    pub facing_yaw: f32,
    pub home_x: f32,
    pub home_z: f32,
    pub target_squad: Option<SquadId>,
    pub state: MedicRunnerState,
    pub cur_speed: f32,
}

/// A shot-down aircraft's crash site: wreckage smoking in a Heavy-cover impact pit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaneCrashSite {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    /// The plane's heading as it hit (`atan2(dx, dz)`).
    pub yaw: f32,
    pub remaining_smoke_secs: f32,
    /// Display name of the run it flew.
    pub name: String,
    /// The [`crate::ShellCrater::id`] of its impact pit.
    pub crater_id: Option<u32>,
}

/// Milestone 42 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M42State {
    pub howitzer_sites: Vec<HowitzerSite>,
    /// Built howitzers with counter-battery switched off.
    pub counter_battery_off: std::collections::BTreeSet<SquadId>,
    /// Rally points that stand complete, with the tick they did.
    pub rally_points_since: BTreeMap<u32, u64>,
    pub braces: BTreeMap<u32, BraceState>,
    /// Fighting position id -> its occupant.
    pub fighting_positions: BTreeMap<u32, SquadId>,
    pub sws_dispatches: Vec<SwsDispatch>,
    pub ambulance_runners: Vec<MedicRunner>,
    pub next_runner_id: u32,
    /// Hit points of aircraft that took fire, by [`crate::ActiveAircraft::id`].
    pub aircraft_hp: BTreeMap<u32, f32>,
    /// Who last hit each aircraft.
    pub aircraft_last_hit: BTreeMap<u32, PlayerId>,
    pub next_crash_id: u32,
}

/// Ambulance runner ids start here, clear of the attendant ids.
const AMBULANCE_RUNNER_ID_BASE: u32 = 0x4000_0000;

// ---------------------------------------------------------------------------------------
// SimWorld
// ---------------------------------------------------------------------------------------

impl SimWorld {
    // ---- command gate ------------------------------------------------------------------

    /// Milestone 42 commands, and the orders it reshapes: OKW headquarters go out on sWS
    /// trucks, and a moving US vehicle cannot drop its crew. Returns `None` when the command
    /// was handled (or refused) here.
    pub(crate) fn m42_gate_command(
        &mut self,
        player_id: PlayerId,
        cmd: SimCommand,
    ) -> Option<SimCommand> {
        match cmd {
            SimCommand::BuildStructure { kind, x, z }
                if self.players.get(player_id as usize).map(|p| p.faction)
                    == Some(Faction::Okw)
                    && matches!(
                        kind,
                        BuildingKind::Barracks
                            | BuildingKind::SupportDepot
                            | BuildingKind::MotorPool
                    ) =>
            {
                self.dispatch_sws_truck(player_id, kind, x, z);
                None
            }
            SimCommand::DismountVehicleCrew { squad_id } => {
                let moving = self
                    .squads
                    .get(&squad_id)
                    .is_some_and(|s| s.cur_speed > DISMOUNT_MAX_SPEED_MPS);
                if moving {
                    if let Some((x, z)) = self.squads.get(&squad_id).map(|s| (s.x, s.z)) {
                        self.push_ticker(x, z, "VEHICLE MUST BE STOPPED", TickerKind::Bounce);
                    }
                    return None;
                }
                Some(cmd)
            }
            _ => Some(cmd),
        }
    }

    /// Apply one Milestone 42 command.
    pub(crate) fn m42_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) {
        match *cmd {
            SimCommand::BraceEmplacement { defense_id } => {
                self.brace_emplacement(player_id, defense_id);
            }
            SimCommand::GarrisonFightingPosition {
                squad_id,
                defense_id,
            } => {
                self.order_garrison_fighting_position(player_id, squad_id, defense_id);
            }
            SimCommand::ToggleEmplacementCounterBattery { squad_id } => {
                self.toggle_emplacement_counter_battery(player_id, squad_id);
            }
            _ => {}
        }
    }

    // ---- per-tick ----------------------------------------------------------------------

    /// Before movement: hold built howitzers on their emplacements and fighting-position
    /// occupants in their seats.
    pub(crate) fn step_m42_before_movement(&mut self) {
        for site in &self.m42.howitzer_sites {
            let Some(id) = site.squad else {
                continue;
            };
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
                sq.x = site.x;
                sq.z = site.z;
                if matches!(
                    sq.order,
                    OrderKind::AttackMove { .. } | OrderKind::ReverseMove { .. }
                ) {
                    sq.order = OrderKind::None;
                }
            }
        }
    }

    /// After construction: finished howitzers and rally points, braces, fighting positions,
    /// sWS trucks, vehicle-crew repairs, walking medics, anti-aircraft fire and crash sites.
    pub(crate) fn step_m42(&mut self) {
        self.m42_finish_constructions();
        self.m42_hold_howitzer_sites();
        self.m42_step_braces();
        self.m42_step_fighting_positions();
        // M77 (BUG-439): with the Walk-in Trenches rule, squads that stop in a trench take it.
        self.m77_step_walk_in_trenches();
        self.m42_step_sws_dispatches();
        self.m42_step_vehicle_crew_repairs();
        self.m42_step_ambulance_runners();
        self.m42_refresh_active_medics();
        self.m42_step_anti_aircraft();
        self.m42_step_plane_crashes();
    }

    // ---- 1. howitzers and rally points -------------------------------------------------

    fn m42_finish_constructions(&mut self) {
        let done: Vec<(u32, String, PlayerId, f32, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.build_progress >= 0.999)
            .filter_map(|d| {
                let p = self.retail_placed.get(&d.id)?;
                Some((d.id, p.ebp.clone(), d.owner, d.x, d.z, d.yaw))
            })
            .collect();
        for (id, ebp, owner, x, z, yaw) in done {
            if let Some(sbps) = howitzer_emplacement_squad(&ebp) {
                // The site becomes the crewed gun.
                self.field_defenses.retain(|d| d.id != id);
                self.retail_placed.remove(&id);
                self.m42.howitzer_sites.push(HowitzerSite {
                    ebp: ebp.clone(),
                    sbps: sbps.to_string(),
                    owner,
                    x,
                    z,
                    yaw,
                    squad: None,
                    fielded: false,
                });
            } else if ebp == RALLY_POINT_EBP && !self.m42.rally_points_since.contains_key(&id) {
                let tick = self.tick;
                self.m42.rally_points_since.insert(id, tick);
                self.push_ticker(x, z, "RALLY POINT ESTABLISHED", TickerKind::Xp);
            }
        }
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed)
            .map(|d| d.id)
            .collect();
        self.m42
            .rally_points_since
            .retain(|id, _| live.contains(id));
    }

    /// Field each finished site's gun once, and re-hold a recrewed gun that stands on it.
    fn m42_hold_howitzer_sites(&mut self) {
        for i in 0..self.m42.howitzer_sites.len() {
            let site = self.m42.howitzer_sites[i].clone();
            if let Some(id) = site.squad {
                if self.squads.get(&id).is_some_and(|s| s.models > 0) {
                    continue;
                }
                self.m42.howitzer_sites[i].squad = None;
            }
            if !site.fielded {
                if let Some(id) = self.field_howitzer(&site) {
                    let s = &mut self.m42.howitzer_sites[i];
                    s.squad = Some(id);
                    s.fielded = true;
                }
                continue;
            }
            // A crew that recrewed the abandoned gun on this emplacement holds it again.
            let near = self
                .squads
                .values()
                .filter(|s| s.models > 0 && s.retail_squad == site.sbps)
                .find(|s| dist_sq(s.x, s.z, site.x, site.z) <= 3.0 * 3.0)
                .map(|s| s.id);
            if let Some(id) = near {
                self.m42.howitzer_sites[i].squad = Some(id);
            }
        }
        // A site whose gun was destroyed for good (nothing left to recrew) goes.
        let dropped: Vec<(f32, f32)> = self.dropped_weapons.iter().map(|d| (d.x, d.z)).collect();
        let squads = &self.squads;
        self.m42.howitzer_sites.retain(|s| {
            !s.fielded
                || s.squad.is_some_and(|id| squads.contains_key(&id))
                || dropped
                    .iter()
                    .any(|&(x, z)| dist_sq(x, z, s.x, s.z) <= 6.0 * 6.0)
        });
    }

    /// Spawn the crewed gun of a finished emplacement.
    fn field_howitzer(&mut self, site: &HowitzerSite) -> Option<SquadId> {
        let bp = self
            .stats
            .retail_unit_blueprint(&site.sbps)
            .cloned()
            .or_else(|| roster_unit(&site.sbps).map(|u| self.stats.roster_blueprint(u)))?;
        let id = self.spawn_blueprint(site.owner, bp)?;
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.x = site.x;
            sq.z = site.z;
            sq.facing_yaw = site.yaw;
            sq.turret_yaw = 0.0;
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.order = OrderKind::None;
            if sq.retail_squad.is_empty() {
                sq.retail_squad = site.sbps.clone();
            }
        }
        // Built guns answer enemy barrages until switched off.
        self.m23
            .counter_battery
            .insert(id, EMPLACEMENT_COUNTER_BATTERY_STEM.to_string());
        let name = self
            .squads
            .get(&id)
            .map(|s| s.display_name.to_uppercase())
            .unwrap_or_default();
        self.push_ticker(site.x, site.z, format!("{name} READY!"), TickerKind::Xp);
        Some(id)
    }

    /// [`SimCommand::ToggleEmplacementCounterBattery`].
    fn toggle_emplacement_counter_battery(&mut self, player_id: PlayerId, squad_id: SquadId) {
        if !self
            .m42
            .howitzer_sites
            .iter()
            .any(|s| s.squad == Some(squad_id))
            || self
                .squads
                .get(&squad_id)
                .is_none_or(|s| s.owner != player_id)
        {
            return;
        }
        let (x, z) = self
            .squads
            .get(&squad_id)
            .map(|s| (s.x, s.z))
            .unwrap_or_default();
        if self.m23.counter_battery.remove(&squad_id).is_some() {
            self.m42.counter_battery_off.insert(squad_id);
            self.push_ticker(x, z, "COUNTER-BATTERY OFF", TickerKind::Xp);
        } else {
            self.m42.counter_battery_off.remove(&squad_id);
            self.m23
                .counter_battery
                .insert(squad_id, EMPLACEMENT_COUNTER_BATTERY_STEM.to_string());
            self.push_ticker(x, z, "COUNTER-BATTERY ON", TickerKind::Xp);
        }
    }

    /// The emplacement a built howitzer squad stands on.
    pub fn howitzer_site_of(&self, squad_id: SquadId) -> Option<&HowitzerSite> {
        self.m42
            .howitzer_sites
            .iter()
            .find(|s| s.squad == Some(squad_id))
    }

    /// Every finished howitzer emplacement.
    pub fn howitzer_sites(&self) -> &[HowitzerSite] {
        &self.m42.howitzer_sites
    }

    /// Whether built howitzer `squad_id` answers enemy barrages.
    pub fn emplacement_counter_battery_on(&self, squad_id: SquadId) -> bool {
        self.m23.counter_battery.contains_key(&squad_id)
    }

    /// Complete rally points `player_id` may retreat to now: `(x, z)`.
    pub fn rally_point_retreats(&self, player_id: PlayerId) -> Vec<(f32, f32)> {
        let delay = (RALLY_POINT_RETREAT_DELAY_SECS * SIM_TICK_HZ as f32).round() as u64;
        self.m42
            .rally_points_since
            .iter()
            .filter(|(_, since)| self.tick >= **since + delay)
            .filter_map(|(id, _)| {
                self.field_defenses
                    .iter()
                    .find(|d| d.id == *id && d.owner == player_id && !d.destroyed && d.hp > 0.0)
                    .map(|d| (d.x, d.z))
            })
            .collect()
    }

    /// Whether field defense `id` is a rally point.
    pub(crate) fn is_rally_point(&self, id: u32) -> bool {
        self.retail_placed
            .get(&id)
            .is_some_and(|p| p.ebp == RALLY_POINT_EBP)
    }

    // ---- 2. brace and fighting positions -----------------------------------------------

    /// Whether `kind` can brace (`brit_emplacement_braced_mp`).
    pub fn emplacement_can_brace(kind: FieldDefenseKind) -> bool {
        matches!(
            kind,
            FieldDefenseKind::Bofors
                | FieldDefenseKind::SeventeenPounder
                | FieldDefenseKind::MortarPit
        )
    }

    /// [`SimCommand::BraceEmplacement`]: a complete British emplacement braces for
    /// [`BRACE_DURATION_SECS`].
    pub fn brace_emplacement(&mut self, player_id: PlayerId, defense_id: u32) -> bool {
        let Some((x, z)) = self
            .field_defenses
            .iter()
            .find(|d| {
                d.id == defense_id
                    && d.owner == player_id
                    && !d.destroyed
                    && d.build_progress >= 0.999
                    && d.faction == Faction::British
                    && Self::emplacement_can_brace(d.kind)
            })
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        let state = self.m42.braces.entry(defense_id).or_insert(BraceState {
            remaining_secs: 0.0,
            cooldown_secs: 0.0,
        });
        if state.remaining_secs > 0.0 || state.cooldown_secs > 0.0 {
            return false;
        }
        state.remaining_secs = BRACE_DURATION_SECS;
        state.cooldown_secs = BRACE_DURATION_SECS + BRACE_RECHARGE_SECS;
        self.push_ticker(x, z, "BRACED!", TickerKind::Xp);
        true
    }

    /// Seconds field defense `id` stays braced (0 when it is not).
    pub fn brace_remaining_secs(&self, defense_id: u32) -> f32 {
        self.m42
            .braces
            .get(&defense_id)
            .map_or(0.0, |b| b.remaining_secs)
    }

    /// Seconds until field defense `id` can brace again.
    pub fn brace_cooldown_secs(&self, defense_id: u32) -> f32 {
        self.m42
            .braces
            .get(&defense_id)
            .map_or(0.0, |b| b.cooldown_secs)
    }

    /// Whether field defense `id` is braced (holds fire, takes a quarter damage).
    pub fn defense_braced(&self, defense_id: u32) -> bool {
        self.brace_remaining_secs(defense_id) > 0.0
    }

    /// Multiplier on damage dealt to field defense `id`.
    pub(crate) fn m42_defense_damage_mult(&self, defense_id: u32) -> f32 {
        if self.defense_braced(defense_id) {
            BRACE_DAMAGE_MULT
        } else {
            1.0
        }
    }

    fn m42_step_braces(&mut self) {
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed)
            .map(|d| d.id)
            .collect();
        let mut ended = Vec::new();
        for (id, b) in self.m42.braces.iter_mut() {
            let was = b.remaining_secs > 0.0;
            b.remaining_secs = (b.remaining_secs - SIM_DT).max(0.0);
            b.cooldown_secs = (b.cooldown_secs - SIM_DT).max(0.0);
            if was && b.remaining_secs <= 0.0 {
                ended.push(*id);
            }
        }
        self.m42
            .braces
            .retain(|id, b| live.contains(id) && (b.remaining_secs > 0.0 || b.cooldown_secs > 0.0));
        for id in ended {
            if let Some((x, z)) = self
                .field_defenses
                .iter()
                .find(|d| d.id == id)
                .map(|d| (d.x, d.z))
            {
                self.push_ticker(x, z, "BRACE ENDED", TickerKind::Xp);
            }
        }
    }

    /// Whether field defense `id` is a US Forces fighting position.
    pub fn is_fighting_position(&self, defense_id: u32) -> bool {
        self.retail_placed
            .get(&defense_id)
            .is_some_and(|p| p.ebp == "fighting_position_mp")
    }

    /// Whether a squad can sit in field defense `defense_id`: a US Forces fighting
    /// position or (M75, BUG-411) a slit trench.
    pub fn is_garrisonable_position(&self, defense_id: u32) -> bool {
        self.is_fighting_position(defense_id) || crate::m75::is_slit_trench(self, defense_id)
    }

    /// The squad holding fighting position `defense_id`.
    pub fn fighting_position_occupant(&self, defense_id: u32) -> Option<SquadId> {
        self.m42.fighting_positions.get(&defense_id).copied()
    }

    /// The fighting position `squad_id` holds.
    pub fn fighting_position_of(&self, squad_id: SquadId) -> Option<u32> {
        self.m42
            .fighting_positions
            .iter()
            .find(|(_, s)| **s == squad_id)
            .map(|(d, _)| *d)
    }

    /// [`SimCommand::GarrisonFightingPosition`]: an infantry squad walks into a complete
    /// friendly fighting position with room ([`FIGHTING_POSITION_SQUAD_SLOTS`]).
    pub fn order_garrison_fighting_position(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
    ) -> bool {
        let Some((dx, dz, team)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed && d.build_progress >= 0.999)
            .filter(|_| self.is_garrisonable_position(defense_id))
            .map(|d| (d.x, d.z, d.team))
        else {
            return false;
        };
        // M75 (BUG-411): a slit trench's retail `hold_ext` also takes a machine gun team
        // (`hold_heavy_machine_gun`); a fighting position takes infantry only.
        let trench = crate::m75::is_slit_trench(self, defense_id);
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.team == team
                    && s.models > 0
                    && !s.retreating
                    && s.role.is_infantry()
                    && (!s.role.is_team_weapon() || (trench && s.role == SquadRole::MachineGun))
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return false;
        };
        if self
            .m42
            .fighting_positions
            .get(&defense_id)
            .is_some_and(|s| *s != squad_id && self.squads.contains_key(s))
        {
            self.push_ticker(dx, dz, "FIGHTING POSITION FULL", TickerKind::Bounce);
            return false;
        }
        self.m42.fighting_positions.retain(|_, s| *s != squad_id);
        self.m42.fighting_positions.insert(defense_id, squad_id);
        self.release_garrison_for_order(player_id, squad_id);
        let path = self.nav.find_path_for(sx, sz, dx, dz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.capturing_point = None;
            sq.waypoints = if path.is_empty() {
                vec![(dx, dz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        true
    }

    /// Whether `squad_id` sits inside its fighting position now.
    pub fn in_fighting_position(&self, squad_id: SquadId) -> bool {
        let Some(did) = self.fighting_position_of(squad_id) else {
            return false;
        };
        let (Some(d), Some(s)) = (
            self.field_defenses.iter().find(|d| d.id == did),
            self.squads.get(&squad_id),
        ) else {
            return false;
        };
        dist_sq(d.x, d.z, s.x, s.z) <= FIGHTING_POSITION_SEAT_M * FIGHTING_POSITION_SEAT_M
    }

    fn m42_step_fighting_positions(&mut self) {
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        let squads = &self.squads;
        self.m42.fighting_positions.retain(|did, sid| {
            live.contains(did)
                && squads
                    .get(sid)
                    .is_some_and(|s| s.models > 0 && !s.retreating)
        });
        // An occupant that walked off of its own accord leaves the position.
        let mut left = Vec::new();
        for (&did, &sid) in &self.m42.fighting_positions {
            let (Some(d), Some(s)) = (
                self.field_defenses.iter().find(|d| d.id == did),
                self.squads.get(&sid),
            ) else {
                continue;
            };
            let far = dist_sq(d.x, d.z, s.x, s.z) > (FIGHTING_POSITION_SEAT_M * 4.0).powi(2);
            let heading_away = s.target_pos.is_some_and(|t| {
                dist_sq(t.0, t.1, d.x, d.z) > FIGHTING_POSITION_SEAT_M * FIGHTING_POSITION_SEAT_M
            });
            if far && heading_away {
                left.push(did);
            }
        }
        for did in left {
            self.m42.fighting_positions.remove(&did);
        }
        // Seated squads take the position's Heavy cover.
        let seated: Vec<SquadId> = self
            .m42
            .fighting_positions
            .values()
            .copied()
            .filter(|id| self.in_fighting_position(*id))
            .collect();
        for id in seated {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.cover = CoverLevel::Heavy;
                sq.negative_cover = false;
            }
        }
    }

    // ---- 3. OKW sWS trucks -------------------------------------------------------------

    /// Whether an sWS truck is on its way to set up `kind` for `player_id`.
    pub fn sws_dispatch_pending(&self, player_id: PlayerId, kind: BuildingKind) -> bool {
        self.m42
            .sws_dispatches
            .iter()
            .any(|d| d.owner == player_id && d.kind == kind)
    }

    /// sWS trucks on their way, for the HUD.
    pub fn sws_dispatches(&self) -> &[SwsDispatch] {
        &self.m42.sws_dispatches
    }

    /// An OKW `BuildStructure`: pay the headquarters' price and send an sWS truck from the HQ.
    pub(crate) fn dispatch_sws_truck(
        &mut self,
        player_id: PlayerId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    ) -> Option<SquadId> {
        if self.has_structure_placed(player_id, kind)
            || self.sws_dispatch_pending(player_id, kind)
            || !self.building_unlocked(player_id, kind)
        {
            return None;
        }
        let team = self.players.get(player_id as usize)?.team;
        if !self.point_in_team_supply(team, x, z) {
            self.push_ticker(x, z, "MUST BE IN SUPPLIED TERRITORY", TickerKind::Bounce);
            return None;
        }
        // The truck must be able to drive onto the site to unpack there (Milestone 45: a
        // site on a prop or cliff cell left the truck parked short of it forever, holding
        // the paid-for building).
        if !self.can_place_building(x, z, kind) || self.nav.is_blocked_world_for(x, z, SWS_AGENT) {
            self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
            return None;
        }
        let (mp, fuel) = building_cost_for_faction(Faction::Okw, kind);
        let mut d = SwsDispatch {
            truck: SquadId::MAX,
            owner: player_id,
            kind,
            x,
            z,
            paid: (mp, fuel),
            stops: 0,
            waits_until: 0,
        };
        // Milestone 85 (BUG-595): it comes out before the headquarters and drives to a site it
        // can get to from there. It used to stand before the first building half-tracks are
        // bought in, whatever lay there: between two buildings and a wall on The Steppes, and
        // behind its base at the map's edge on Red Ball Express. In four of sixty matches a
        // truck stood there to the end.
        let hq = self
            .players
            .get(player_id as usize)
            .map(|p| (p.hq_x, p.hq_z))?;
        let out = self.m85_before_hq(player_id, hq, SWS_AGENT);
        let reach = self.nav.reach_from_for(out.0, out.1, SWS_AGENT);
        if !reach.contains(x, z) {
            let others: Vec<(f32, f32)> =
                self.m42.sws_dispatches.iter().map(|o| (o.x, o.z)).collect();
            let Some(site) = self.sws_site_near(&d, &others, &reach) else {
                self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
                return None;
            };
            (d.x, d.z) = site;
        }
        if !self.afford_or_deny(player_id, mp, 0.0, fuel, 0) {
            return None;
        }
        let unit = roster_unit("sws_halftrack_squad_mp")?;
        let mut bp = self.stats.roster_blueprint(unit);
        // The truck is the building's price; it takes no population of its own.
        bp.popcap = 0;
        let truck = self.spawn_blueprint(player_id, bp)?;
        {
            let r = &mut self.players[player_id as usize].resources;
            r.manpower -= mp;
            r.fuel -= fuel;
        }
        d.truck = truck;
        if let Some(sq) = self.squads.get_mut(&truck) {
            if sq.retail_squad.is_empty() {
                sq.retail_squad = "sws_halftrack_squad_mp".to_string();
            }
            m85_base::fall_in(sq, out, (out.0 - hq.0).atan2(out.1 - hq.1));
        }
        self.send_sws_truck(&d);
        self.m42.sws_dispatches.push(d);
        self.push_ticker(out.0, out.1, "sWS TRUCK DISPATCHED", TickerKind::Xp);
        Some(truck)
    }

    /// Send the truck of `d` to its site. Returns where its way ends.
    fn send_sws_truck(&mut self, d: &SwsDispatch) -> (f32, f32) {
        let Some(sq) = self.squads.get_mut(&d.truck) else {
            return (d.x, d.z);
        };
        let agent = sq.nav_agent();
        let mut path = self.nav.find_path_for(sq.x, sq.z, d.x, d.z, agent);
        if path.is_empty() {
            path.push((d.x, d.z));
        }
        let end = path[path.len() - 1];
        sq.order = OrderKind::None;
        sq.target_pos = path.first().copied();
        sq.waypoints = path;
        end
    }

    fn m42_step_sws_dispatches(&mut self) {
        let mut keep = Vec::new();
        let mut waiting: std::collections::VecDeque<_> =
            std::mem::take(&mut self.m42.sws_dispatches).into();
        while let Some(mut d) = waiting.pop_front() {
            let Some((tx, tz, yaw, alive, moving)) = self
                .squads
                .get(&d.truck)
                .map(|s| (s.x, s.z, s.facing_yaw, s.models > 0, s.target_pos.is_some()))
            else {
                // Destroyed on the way: the price is lost, as in retail.
                self.push_ticker(d.x, d.z, "sWS TRUCK LOST", TickerKind::Critical);
                continue;
            };
            if !alive {
                continue;
            }
            let arrived = dist_sq(tx, tz, d.x, d.z) <= SWS_DEPLOY_REACH_M * SWS_DEPLOY_REACH_M;
            if !arrived {
                // A wreck or works on the site since the order (M70): unpack beside it.
                if dist_sq(tx, tz, d.x, d.z) < SWS_RESITE_M * SWS_RESITE_M
                    && self.sws_site_barred(&d)
                {
                    let others: Vec<(f32, f32)> = keep
                        .iter()
                        .chain(waiting.iter())
                        .map(|o: &SwsDispatch| (o.x, o.z))
                        .collect();
                    let reach = self.nav.reach_from_for(tx, tz, SWS_AGENT);
                    if let Some((x, z)) = self.sws_site_near(&d, &others, &reach) {
                        (d.x, d.z) = (x, z);
                        if let Some(sq) = self.squads.get_mut(&d.truck) {
                            sq.waypoints.clear();
                            sq.target_pos = None;
                        }
                        keep.push(d);
                        continue;
                    }
                }
                // Re-send a truck that stopped short (blocked, or the player moved it). One
                // that cannot get there, or has been stopped twice on the way, sets up
                // somewhere else (M85, BUG-595).
                if !moving && self.tick >= d.waits_until {
                    d.stops = d.stops.saturating_add(1);
                    let end = self.send_sws_truck(&d);
                    let short =
                        dist_sq(end.0, end.1, d.x, d.z) > SWS_DEPLOY_REACH_M * SWS_DEPLOY_REACH_M;
                    if short || d.stops > SWS_STOPS {
                        let others: Vec<(f32, f32)> = keep
                            .iter()
                            .chain(waiting.iter())
                            .map(|o: &SwsDispatch| (o.x, o.z))
                            .chain([(d.x, d.z)])
                            .collect();
                        let reach = self.nav.reach_from_for(tx, tz, SWS_AGENT);
                        match self.sws_site_near(&d, &others, &reach) {
                            Some(site) => {
                                (d.x, d.z) = site;
                                d.stops = 0;
                                self.send_sws_truck(&d);
                            }
                            None => d.waits_until = self.tick + SWS_WAIT_TICKS,
                        }
                    }
                }
                keep.push(d);
                continue;
            }
            self.unpack_sws_truck(&d, yaw);
        }
        keep.append(&mut self.m42.sws_dispatches);
        self.m42.sws_dispatches = keep;
    }

    /// Whether something the truck cannot drive over lies on its site.
    fn sws_site_barred(&self, d: &SwsDispatch) -> bool {
        let Some(sq) = self.squads.get(&d.truck) else {
            return false;
        };
        self.nav.is_blocked_world_for(d.x, d.z, sq.nav_agent())
            || self.vehicle_barred_at(sq, d.x, d.z)
    }

    /// The nearest spot to `d`'s site where its truck can unpack instead: within its `reach`,
    /// and clear of the sites in `others`.
    fn sws_site_near(
        &self,
        d: &SwsDispatch,
        others: &[(f32, f32)],
        reach: &NavReach,
    ) -> Option<(f32, f32)> {
        let team = self.players.get(d.owner as usize)?.team;
        let barred = |x: f32, z: f32| {
            let truck = self.squads.get(&d.truck);
            truck.is_some_and(|sq| self.vehicle_barred_at(sq, x, z))
        };
        let gap = crate::MIN_BUILDING_SPACING_M * crate::MIN_BUILDING_SPACING_M;
        (1..=5)
            .flat_map(|ring| {
                (0..12).map(move |k| (ring as f32 * 4.0, k as f32 * std::f32::consts::TAU / 12.0))
            })
            .map(|(r, a)| (d.x + a.cos() * r, d.z + a.sin() * r))
            .find(|&(x, z)| {
                reach.contains(x, z)
                    && self.can_place_building(x, z, d.kind)
                    && self.point_in_team_supply(team, x, z)
                    && !self.nav.is_blocked_world_for(x, z, SWS_AGENT)
                    && !barred(x, z)
                    && others.iter().all(|o| dist_sq(o.0, o.1, x, z) >= gap)
            })
    }

    /// The truck reached its site: it becomes the headquarters, which sets up over its
    /// build time.
    fn unpack_sws_truck(&mut self, d: &SwsDispatch, yaw: f32) {
        if self.has_structure_placed(d.owner, d.kind) {
            return;
        }
        let Some(truck) = self.squads.remove(&d.truck) else {
            return;
        };
        if let Some(p) = self.players.get_mut(d.owner as usize) {
            p.popcap_used = p.popcap_used.saturating_sub(truck.popcap);
        }
        // Not a death: the truck turned into the building.
        self.last_recrewed_donor_ids.push(d.truck);
        let max_hp = crate::building_max_hp_for_faction(Faction::Okw, d.kind);
        let id = self.next_building_id;
        self.next_building_id += 1;
        self.buildings.push(PlacedBuilding {
            id,
            owner: d.owner,
            team: truck.team,
            kind: d.kind,
            x: d.x,
            z: d.z,
            yaw,
            hp: max_hp * 0.20,
            max_hp,
            fire_cooldown: 0.0,
            build_progress: 0.0,
            build_time_secs: building_build_secs_for_faction(Faction::Okw, d.kind),
            rally_point: None,
            production_queue: Vec::new(),
        });
        self.nav
            .set_obstacle_disc(d.x, d.z, building_obstacle_radius(d.kind), true);
        self.note_building_paid(id, (d.paid.0, 0.0, d.paid.1));
        self.sws_setups.push(id);
        self.push_ticker(d.x, d.z, "SETTING UP", TickerKind::Xp);
    }

    // ---- 4. USF vehicle crews ----------------------------------------------------------

    /// Hit points per second a US vehicle crew `crew` repairs at (retail
    /// `aef_repair_ability_vehicle_crew_mp`).
    pub fn vehicle_crew_repair_rate(&self, crew: &Squad) -> f32 {
        let mut per_man = VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC;
        if crew.vet_level >= 2 {
            per_man += VEHICLE_CREW_VET2_REPAIR_BONUS;
        }
        if self.players.get(crew.owner as usize).is_some_and(|p| {
            p.doctrine_unlocks
                .iter()
                .any(|k| k.ends_with("elite_vehicle_crews.rgd"))
        }) {
            per_man += VEHICLE_CREW_ELITE_REPAIR_BONUS;
        }
        per_man * crew.models as f32
    }

    /// `vehicle_crew_auto_repair`: a dismounted crew standing still, out of combat for 8 s,
    /// mends its own parked vehicle (or the nearest damaged friendly vehicle) within 10 m.
    fn m42_step_vehicle_crew_repairs(&mut self) {
        let quiet = (VEHICLE_CREW_OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let crews: Vec<(SquadId, f32, f32, TeamId, Option<SquadId>, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.retail_squad == crate::US_VEHICLE_CREW_SQUAD && s.models > 0 && !s.retreating
            })
            .filter(|s| s.target_pos.is_none() && s.waypoints.is_empty() && s.cur_speed < 0.1)
            .filter(|s| {
                !matches!(
                    s.order,
                    OrderKind::RepairVehicle(_) | OrderKind::RecrewVehicle(_)
                )
            })
            .filter(|s| {
                s.last_combat_tick
                    .is_none_or(|t| tick.saturating_sub(t) >= quiet)
            })
            .map(|s| {
                (
                    s.id,
                    s.x,
                    s.z,
                    s.team,
                    s.crew_of_vehicle,
                    self.vehicle_crew_repair_rate(s),
                )
            })
            .collect();
        let r2 = VEHICLE_CREW_AUTO_REPAIR_RADIUS_M * VEHICLE_CREW_AUTO_REPAIR_RADIUS_M;
        for (cid, cx, cz, team, own, rate) in crews {
            let needs = |v: &Squad| {
                v.team == team
                    && v.role.is_vehicle()
                    && v.models > 0
                    && (v.current_model_hp < v.hp_per_model - 0.1 || v.has_vehicle_critical())
                    && dist_sq(v.x, v.z, cx, cz) <= r2
            };
            let target = own
                .filter(|id| self.squads.get(id).is_some_and(needs))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|v| needs(v))
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, cx, cz).total_cmp(&dist_sq(b.x, b.z, cx, cz))
                        })
                        .map(|v| v.id)
                });
            let Some(tid) = target else {
                continue;
            };
            self.m86_note_work(cid, crate::m86::Work::Repair);
            let mut done = None;
            if let Some(t) = self.squads.get_mut(&tid) {
                t.current_model_hp = (t.current_model_hp + rate * SIM_DT).min(t.hp_per_model);
                if let Some(last) = t.model_hps.last_mut() {
                    *last = t.current_model_hp;
                }
                clear_criticals_if_repaired(t);
                if t.current_model_hp >= t.hp_per_model - 0.1 {
                    done = Some((t.x, t.z));
                }
            }
            let (tx, tz) = self
                .squads
                .get(&tid)
                .map(|t| (t.x, t.z))
                .unwrap_or((cx, cz));
            if let Some(c) = self.squads.get_mut(&cid) {
                c.facing_yaw = (tx - cx).atan2(tz - cz);
            }
            if let Some((x, z)) = done {
                self.push_ticker(x, z, "VEHICLE REPAIRED!", TickerKind::Xp);
            }
        }
    }

    // ---- 5. construction rates ---------------------------------------------------------

    /// Retail construction-rate multiplier of squad `squad_id` (its blueprint and
    /// veterancy; [`retail_construct_rate`]).
    pub fn squad_construct_rate(&self, squad_id: SquadId) -> f32 {
        self.squads.get(&squad_id).map_or(1.0, |s| {
            // Milestone 64: Anvil Heavy Engineers' retail `construction_rate` x2
            // (`sappers_heavy_squad_mp`) on construction and building repair.
            let heavy = if s
                .commander_upgrades
                .contains(&crate::CommanderSquadUpgrade::HeavyEngineers)
            {
                crate::HEAVY_ENGINEER_REPAIR_MULT
            } else {
                1.0
            };
            retail_construct_rate(&s.retail_squad, s.vet_level) * heavy
        })
    }

    // ---- 6. walking medics -------------------------------------------------------------

    fn m42_step_ambulance_runners(&mut self) {
        // Milestone 57 (BUG-125): retail WC54s heal in place and send nobody out.
        if !crate::m57::AMBULANCE_SENDS_RUNNERS {
            self.m42.ambulance_runners.clear();
            return;
        }
        // Healing ambulances keep two runners each; one that stops healing calls them in.
        let ambulances: Vec<(SquadId, PlayerId, TeamId, Faction, f32, f32)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && is_ambulance(s) && ambulance_heals_now(s))
            .map(|s| (s.id, s.owner, s.team, s.origin_faction, s.x, s.z))
            .collect();
        let healing: std::collections::BTreeSet<SquadId> = ambulances.iter().map(|a| a.0).collect();
        self.m42.ambulance_runners.retain(|r| match r.source {
            MedicRunnerSource::Ambulance { squad_id } => healing.contains(&squad_id),
            MedicRunnerSource::Attendant { .. } => false,
        });
        for &(aid, owner, team, faction, ax, az) in &ambulances {
            let have = self
                .m42
                .ambulance_runners
                .iter()
                .filter(|r| r.source == MedicRunnerSource::Ambulance { squad_id: aid })
                .count();
            for slot in have..AMBULANCE_RUNNERS {
                let id = AMBULANCE_RUNNER_ID_BASE + self.m42.next_runner_id;
                self.m42.next_runner_id += 1;
                let side = if slot == 0 { -1.5 } else { 1.5 };
                self.m42.ambulance_runners.push(MedicRunner {
                    id,
                    owner,
                    team,
                    faction,
                    source: MedicRunnerSource::Ambulance { squad_id: aid },
                    x: ax + side,
                    z: az,
                    facing_yaw: 0.0,
                    home_x: ax + side,
                    home_z: az,
                    target_squad: None,
                    state: MedicRunnerState::Idle,
                    cur_speed: 0.0,
                });
            }
        }
        let r2 = AMBULANCE_HEAL_RADIUS_M * AMBULANCE_HEAL_RADIUS_M;
        let reach2 = crate::attendants::MEDIC_WORK_REACH_M.powi(2);
        let n = self.m42.ambulance_runners.len();
        for i in 0..n {
            let r = self.m42.ambulance_runners[i].clone();
            let MedicRunnerSource::Ambulance { squad_id: aid } = r.source else {
                continue;
            };
            let Some((ax, az)) = self.squads.get(&aid).map(|a| (a.x, a.z)) else {
                continue;
            };
            let wounded = |s: &Squad| {
                s.team == r.team
                    && s.models > 0
                    && s.role.is_infantry()
                    && s.boarded_in.is_none()
                    && s.garrisoned_in.is_none()
                    && s.model_hps
                        .iter()
                        .take(s.models as usize)
                        .any(|hp| *hp < s.hp_per_model - 0.5)
                    && dist_sq(s.x, s.z, ax, az) <= r2
            };
            let taken: Vec<SquadId> = self
                .m42
                .ambulance_runners
                .iter()
                .filter(|o| o.id != r.id && o.source == r.source)
                .filter_map(|o| o.target_squad)
                .collect();
            let target = r
                .target_squad
                .filter(|t| self.squads.get(t).is_some_and(wounded))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|s| wounded(s) && !taken.contains(&s.id))
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, r.x, r.z).total_cmp(&dist_sq(b.x, b.z, r.x, r.z))
                        })
                        .map(|s| s.id)
                });
            // Home is beside the ambulance wherever it parked.
            let side = if (r.id - AMBULANCE_RUNNER_ID_BASE).is_multiple_of(2) {
                -1.5
            } else {
                1.5
            };
            let home = (ax + side, az);
            let goal = target.and_then(|t| self.squads.get(&t).map(|s| (s.x, s.z)));
            let run = &mut self.m42.ambulance_runners[i];
            run.home_x = home.0;
            run.home_z = home.1;
            run.target_squad = target;
            let (gx, gz, working_state) = match goal {
                Some((sx, sz)) => (sx, sz, MedicRunnerState::Healing),
                None => (home.0, home.1, MedicRunnerState::Idle),
            };
            let d2 = dist_sq(run.x, run.z, gx, gz);
            let reach = if goal.is_some() { reach2 } else { 0.25 };
            if d2 <= reach {
                run.cur_speed = 0.0;
                run.state = working_state;
                continue;
            }
            let d = d2.sqrt();
            let step = (MEDIC_RUNNER_SPEED * SIM_DT).min(d);
            run.x += (gx - run.x) / d * step;
            run.z += (gz - run.z) / d * step;
            run.facing_yaw = (gx - run.x).atan2(gz - run.z);
            run.cur_speed = MEDIC_RUNNER_SPEED;
            run.state = if goal.is_some() {
                MedicRunnerState::Jogging
            } else {
                MedicRunnerState::Returning
            };
        }
    }

    /// Rebuild [`SimWorld::active_medics`]: every live medic attendant and ambulance runner.
    fn m42_refresh_active_medics(&mut self) {
        use crate::attendants::AttendantKind;
        let mut out: Vec<MedicRunner> = self
            .attendants
            .iter()
            .filter(|a| a.alive && a.kind == AttendantKind::Medic)
            .map(|a| {
                let (px, pz) = a.idle_post();
                let state = if a.working {
                    MedicRunnerState::Healing
                } else if a.target_squad.is_some() {
                    MedicRunnerState::Jogging
                } else if dist_sq(a.x, a.z, px, pz) > 0.5 * 0.5 {
                    MedicRunnerState::Returning
                } else {
                    MedicRunnerState::Idle
                };
                MedicRunner {
                    id: a.id,
                    owner: a.owner,
                    team: a.team,
                    faction: a.faction,
                    source: MedicRunnerSource::Attendant { attendant_id: a.id },
                    x: a.x,
                    z: a.z,
                    facing_yaw: a.facing_yaw,
                    home_x: a.home_x,
                    home_z: a.home_z,
                    target_squad: a.target_squad,
                    state,
                    cur_speed: a.cur_speed,
                }
            })
            .collect();
        out.extend(self.m42.ambulance_runners.iter().cloned());
        self.active_medics = out;
    }

    // ---- 7. aircraft, crash pits -------------------------------------------------------

    /// Hit points left on aircraft `id` ([`AIRCRAFT_HP`] until it takes fire).
    pub fn aircraft_hp(&self, aircraft_id: u32) -> f32 {
        self.m42
            .aircraft_hp
            .get(&aircraft_id)
            .copied()
            .unwrap_or(AIRCRAFT_HP)
    }

    /// Damage aircraft `aircraft_id` (credit to `by`); returns the crash site when the hit
    /// brings it down.
    pub fn damage_aircraft(
        &mut self,
        aircraft_id: u32,
        dmg: f32,
        by: Option<PlayerId>,
    ) -> Option<PlaneCrashSite> {
        if dmg <= 0.0 || !self.active_aircraft.iter().any(|a| a.id == aircraft_id) {
            return None;
        }
        let hp = self.aircraft_hp(aircraft_id) - dmg;
        self.m42.aircraft_hp.insert(aircraft_id, hp);
        if let Some(p) = by {
            self.m42.aircraft_last_hit.insert(aircraft_id, p);
        }
        if hp <= 0.0 {
            self.shoot_down_aircraft(aircraft_id)
        } else {
            None
        }
    }

    /// Bring aircraft `aircraft_id` down: it glides [`PLANE_CRASH_GLIDE_SECS`] along its
    /// track, hits the ground with the retail `stuka_plane_crash_mp` blast, digs a deep
    /// Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].
    pub fn shoot_down_aircraft(&mut self, aircraft_id: u32) -> Option<PlaneCrashSite> {
        let idx = self
            .active_aircraft
            .iter()
            .position(|a| a.id == aircraft_id)?;
        let plane = self.active_aircraft.remove(idx);
        self.m42.aircraft_hp.remove(&aircraft_id);
        let credit = self.m42.aircraft_last_hit.remove(&aircraft_id);
        let glide = plane.speed_mps * PLANE_CRASH_GLIDE_SECS;
        let (hw, hh) = (
            self.playable_width * 0.5 - 4.0,
            self.playable_height * 0.5 - 4.0,
        );
        let x = (plane.x + plane.yaw.sin() * glide).clamp(-hw, hw);
        let z = (plane.z + plane.yaw.cos() * glide).clamp(-hh, hh);
        // The crash blast: full damage at the centre, 0.15 at 3 m, 0.05 at 4.5 m.
        let shooter = credit.unwrap_or_else(|| {
            self.players
                .iter()
                .find(|p| p.team != plane.team)
                .map_or(plane.owner, |p| p.id)
        });
        let source =
            DamageSource::labeled(shooter, "Plane Crash", SquadRole::RocketArtillery, false);
        let aoe = stats::AoeProfile {
            near_frac: 0.0,
            mid_frac: 3.0 / PLANE_CRASH_RADIUS_M,
            far_frac: 4.5 / PLANE_CRASH_RADIUS_M,
            mid_mult: 0.15,
            far_mult: 0.05,
            max_members: -1,
            near_mult: 1.0,
        };
        let r2 = PLANE_CRASH_RADIUS_M * PLANE_CRASH_RADIUS_M;
        let hits: Vec<(SquadId, bool, bool)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.boarded_in.is_none() && dist_sq(s.x, s.z, x, z) <= r2)
            .map(|s| (s.id, s.role.is_vehicle(), s.team == plane.team))
            .collect();
        let mut dead = Vec::new();
        for (sid, vehicle, friendly) in hits {
            let dmg = PLANE_CRASH_DAMAGE
                * if friendly {
                    PLANE_CRASH_FRIENDLY_MULT
                } else {
                    1.0
                };
            let wiped = if vehicle {
                self.hurt_and_record(sid, dmg, &source)
            } else {
                self.blast_and_record(sid, x, z, PLANE_CRASH_RADIUS_M, dmg, &aoe, &source)
            };
            if wiped {
                dead.push(sid);
            }
        }
        self.cleanup_dead_squads(dead);
        self.add_crater(
            x,
            z,
            PLANE_CRASH_PIT_RADIUS_M,
            PLANE_CRASH_PIT_DEPTH_M,
            true,
        );
        let crater_id = self
            .craters
            .iter()
            .filter(|c| c.heavy_cover && dist_sq(c.x, c.z, x, z) <= 4.0)
            .map(|c| c.id)
            .next_back();
        let boom = ExplosionEvent {
            x,
            z,
            radius: PLANE_CRASH_RADIUS_M,
            remaining_secs: 1.2,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        let id = self.m42.next_crash_id;
        self.m42.next_crash_id += 1;
        let site = PlaneCrashSite {
            id,
            x,
            z,
            yaw: plane.yaw,
            remaining_smoke_secs: PLANE_CRASH_SMOKE_SECS,
            name: plane.name.clone(),
            crater_id,
        };
        self.plane_crashes.push(site.clone());
        while self.plane_crashes.len() > MAX_PLANE_CRASHES {
            self.plane_crashes.remove(0);
        }
        self.push_ticker(
            x,
            z,
            format!("{} SHOT DOWN!", plane.name.to_uppercase()),
            TickerKind::Critical,
        );
        Some(site)
    }

    /// Whether `sq` is an anti-aircraft vehicle or team that can shoot at planes.
    pub fn squad_fires_anti_aircraft(sq: &Squad) -> bool {
        if sq.models == 0 || sq.abandoned_vehicle || sq.retreating || sq.boarded_in.is_some() {
            return false;
        }
        if sq.has_quad_fifty {
            return true;
        }
        let rs = sq.retail_squad.as_str();
        [
            "ostwind",
            "251_17",
            "m15a1",
            "m5_halftrack",
            "quad",
            "flak",
            "zsu",
            "m16_",
        ]
        .iter()
        .any(|k| rs.contains(k))
    }

    fn m42_step_anti_aircraft(&mut self) {
        if self.active_aircraft.is_empty() {
            return;
        }
        let r2 = AA_RANGE_M * AA_RANGE_M;
        let mut hits: Vec<(u32, f32, PlayerId)> = Vec::new();
        for a in &self.active_aircraft {
            for d in &self.field_defenses {
                if d.team == a.team || d.destroyed || d.build_progress < 0.999 {
                    continue;
                }
                let flak = self
                    .retail_placed
                    .get(&d.id)
                    .is_some_and(|p| p.runtime == ConstructionRuntime::Flak);
                if flak && dist_sq(d.x, d.z, a.x, a.z) <= r2 {
                    hits.push((a.id, FLAK_EMPLACEMENT_AA_DPS * SIM_DT, d.owner));
                }
            }
            for s in self.squads.values() {
                if s.team != a.team
                    && Self::squad_fires_anti_aircraft(s)
                    && dist_sq(s.x, s.z, a.x, a.z) <= r2
                {
                    hits.push((a.id, AA_VEHICLE_DPS * SIM_DT, s.owner));
                }
            }
        }
        for (id, dmg, by) in hits {
            self.damage_aircraft(id, dmg, Some(by));
        }
    }

    fn m42_step_plane_crashes(&mut self) {
        for c in &mut self.plane_crashes {
            c.remaining_smoke_secs = (c.remaining_smoke_secs - SIM_DT).max(0.0);
        }
    }

    /// A shell blast of `radius`: heavy shells ([`HEAVY_CRATER_BLAST_RADIUS_M`] and up) dig a
    /// deep Heavy-cover crater. Returns `false` for smaller blasts (the caller digs a Light
    /// one).
    pub(crate) fn m42_heavy_shell_crater(&mut self, x: f32, z: f32, radius: f32) -> bool {
        if radius < HEAVY_CRATER_BLAST_RADIUS_M {
            return false;
        }
        self.add_crater(x, z, HEAVY_CRATER_RADIUS_M, HEAVY_CRATER_DEPTH_M, true);
        true
    }

    // ---- hashing -----------------------------------------------------------------------

    pub(crate) fn hash_m42(&self, h: &mut u64) {
        let mut mix = |v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for s in &self.m42.howitzer_sites {
            mix(u64::from(s.x.to_bits()) | u64::from(s.z.to_bits()) << 32);
            mix(u64::from(s.squad.unwrap_or(0)) | u64::from(s.fielded) << 40);
        }
        for (id, b) in &self.m42.braces {
            mix(u64::from(*id) | u64::from(b.remaining_secs.to_bits()) << 32);
            mix(u64::from(b.cooldown_secs.to_bits()));
        }
        for (d, s) in &self.m42.fighting_positions {
            mix(u64::from(*d) | u64::from(*s) << 32);
        }
        for d in &self.m42.sws_dispatches {
            mix(u64::from(d.truck) | (d.kind as u64) << 40);
        }
        for (id, hp) in &self.m42.aircraft_hp {
            mix(u64::from(*id) | u64::from(hp.to_bits()) << 32);
        }
        for c in &self.plane_crashes {
            mix(u64::from(c.id) | u64::from(c.x.to_bits()) << 32);
        }
        for r in &self.m42.ambulance_runners {
            mix(u64::from(r.id) | u64::from(r.x.to_bits()) << 32);
        }
    }
}
