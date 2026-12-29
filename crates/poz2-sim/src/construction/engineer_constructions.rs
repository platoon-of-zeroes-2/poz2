//! Howitzer emplacements, the Airborne Rally Point and the shared step of the late engineer constructions.
//!
//! *  **Howitzer emplacements.** `howitzer_105mm_le_fh18_mp` (Pioneers),
//!    `okw_howitzer_105mm_le_fh18_mp` (Sturmpioneers), `m1937_152mm_ml_20_artillery_mp` and
//!    `m1931_203mm_b-4_howitzer_artillery_commander_mp` (Combat Engineers) are built at their
//!    retail `cost_ext/time_cost` (leFH 160 MP / 50 fuel / 240 s, ML-20 160/50/240, B-4
//!    100/50/240) and, once finished, become their crewed retail squad
//!    ([`HOWITZER_EMPLACEMENTS`]) with the squad's own retail barrages from the kit table
//!    (B-4 `b4_203mm_barrage_commander_mp`: 3 shells of 400, AoE 12 m, 35-332.5 m, 90 s;
//!    ML-20 `ml_20_152mm_barrage_ability_mp`: 9 x 200, 8 m, 35-250 m, 70 s; leFH
//!    `howitzer_105mm_barrage_ability_mp`: 10 x 160, 8 m, 35-250 m, 70 s). The gun stays on
//!    its emplacement; a wiped crew leaves the usual abandoned team weapon that any infantry
//!    can recrew, and a recrewed gun is held on the emplacement again. A built gun waits
//!    for its orders, as in retail; [`crate::SimCommand::ToggleEmplacementCounterBattery`]
//!    has it answer enemy barrages, which spends the barrage its crew would be ordered to fire.
//! *  **Airborne Rally Point** (`soviet_rally_point_airbourne_mp`, 240 hp, 100 MP / 15 fuel,
//!    90 s): `spawner_ext/reinforce_radius` 20 m, `repair_station_ext` medics (`medic_mp`,
//!    30 m) and the `airbourne_retreat_point_mp` retreat point (`initial_delay_time` 10 s):
//!    once standing [`RALLY_POINT_RETREAT_DELAY_SECS`], the owner's infantry retreat to it
//!    when it is nearer than the HQ.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::*;
use crate::construction::emplacement_brace::BraceState;
use crate::construction::okw_supply_trucks::SwsDispatch;
use crate::protocol::BuildingKind;
use crate::squads::medic_runners::MedicRunner;
use crate::vehicles::vehicle_crew_repair::DISMOUNT_MAX_SPEED_MPS;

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

/// Ability stem that marks a built howitzer's counter-battery mode in
/// [`crate::abilities::squad_kit_actions::M23State::counter_battery`].
pub const EMPLACEMENT_COUNTER_BATTERY_STEM: &str = "m42_emplacement_counter_battery";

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
    /// Hit points of aircraft that took fire, by
    /// [`crate::commanders::aircraft_in_flight::AircraftInFlight::id`].
    pub aircraft_hp: BTreeMap<u32, f32>,
    /// Who last hit each aircraft.
    pub aircraft_last_hit: BTreeMap<u32, PlayerId>,
    pub next_crash_id: u32,
    /// The plane each crash site is of, by crash id.
    #[serde(default)]
    pub crash_planes: BTreeMap<u32, u32>,
    /// This tick's fire at aircraft.
    #[serde(skip)]
    pub(crate) aa_shots: Vec<crate::commanders::anti_aircraft::AntiAircraftShot>,
}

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
