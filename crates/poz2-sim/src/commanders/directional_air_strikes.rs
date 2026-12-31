//! Off-map air strikes laid along a dragged heading.
//!
//! * **BUG-096 directional air strikes.** [`DIRECTIONAL_AIR_STRIKES`] lists the twelve retail
//!   commander air strikes whose `ui_direction_requirement` is `directional` and whose
//!   `air_strike_action` attacks the ground. [`SimWorld::ability_is_directional_air_strike`]
//!   tells the client which commander slot takes a click-drag; a directional call
//!   ([`crate::SimCommand::CallOffMapDirectional`], or
//!   [`crate::SimCommand::UseDirectionalCommanderAbility`] on such a slot) lays the bursts
//!   along the dragged heading, centred on the click, from `target_lead_in_distance` before
//!   it to `target_lead_out_distance` past it ([`ActiveDirectionalStrike`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{ActiveGrenade, GrenadePayload, PlayerId, SIM_DT, SimWorld, SquadId, TeamId, TickerKind};
use crate::combat::friendly_fire::FriendlyFireBands;
use crate::combat::ordnance_classes::{ClassifiedExplosion, OrdnanceClass};
use crate::cover::barrier_vaulting::PendingVault;
use crate::doctrine::DoctrineAbility;
use crate::protocol::SquadRole;

// =======================================================================================
// BUG-096: directional off-map air strikes
// =======================================================================================

/// The airframe that flies a strike (the client picks its model and sound by it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AircraftKind {
    /// Soviet Il-2 Sturmovik (`il-2_sturmovik_*`).
    #[default]
    Il2,
    /// Ju 87 Stuka (`stuka_*`).
    Stuka,
    /// US P-47 Thunderbolt (`p47_*`).
    P47,
    /// British Hawker Typhoon (`*_hawker_typhoon_*`).
    Typhoon,
    /// He 111 heavy bomber (`tactical_bomber_heinkel_mp`).
    Heinkel,
}

/// One retail directional air strike: its `air_strike_action/attack_info`, the aircraft entity
/// `flight_ext` and the weapon its hardpoints fire.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectionalCorridorSpec {
    /// `attrib/abilities/**` stem.
    pub ability: &'static str,
    /// `air_strike_action/aircraft_squad_name`.
    pub aircraft_squad: &'static str,
    pub aircraft_kind: AircraftKind,
    /// The weapon every hardpoint fires (`attrib/weapon/**` stem).
    pub weapon: &'static str,
    /// Hardpoints that carry it.
    pub guns: u8,
    /// `ability_bag.cost.munition` and `recharge_time`.
    pub cost_mun: f32,
    pub recharge_secs: f32,
    /// The `delay` action wrapping the `air_strike_action` (s).
    pub delay_secs: f32,
    /// `attack_info/target_attack_distance`: where the run starts (m before the target).
    pub approach_distance_m: f32,
    /// `attack_info/target_attack_time_sec`: how long the guns or bomb bay work.
    pub attack_time_secs: f32,
    /// `attack_info/target_lead_in_distance` / `target_lead_out_distance` (m).
    pub lead_in_m: f32,
    pub lead_out_m: f32,
    /// `attack_info/attack_sway_width` (m) and `attack_sway_frequency` (Hz).
    pub sway_width_m: f32,
    pub sway_hz: f32,
    /// `flight_ext/speed` (km/h) and `preferred_height_dive` (m) of the aircraft entity.
    pub speed: f32,
    pub dive_height_m: f32,
    /// `weapon_bag/damage/max`, `area_effect/area_info/radius`, `burst/rate_of_fire`,
    /// average `burst/duration` (0 for a single drop), `suppression/amount`,
    /// `area_effect/damage_friendly/near`, `penetration/near`.
    pub damage: f32,
    pub aoe_radius_m: f32,
    pub rate_of_fire: f32,
    pub burst_secs: f32,
    pub suppression: f32,
    pub friendly_fire: f32,
    pub penetration: f32,
    /// Rounds (or bombs, or rockets) each hardpoint delivers in one run: `rate_of_fire *
    /// burst` for a burst weapon, one drop for a bomb or single rocket, and the Stuka's
    /// 37 mm cannon its 1 s fire cycle plus 0.25 s cooldown over the 4.25 s run (3).
    pub rounds_per_gun: u8,
}

/// Kilometres an hour in a metre a second: retail writes `flight_ext/speed` in km/h.
pub const KMH_PER_MPS: f32 = 3.6;

impl DirectionalCorridorSpec {
    /// Length of the ground line the run covers (m): lead-in plus lead-out.
    pub fn corridor_len_m(&self) -> f32 {
        self.lead_in_m + self.lead_out_m
    }

    /// Half width of the ground line (m): the aim sway plus the weapon's blast, never
    /// under 1.25 m (a machine gun's rounds still land a little either side).
    pub fn corridor_half_width_m(&self) -> f32 {
        (self.sway_width_m + self.aoe_radius_m).max(1.25)
    }

    /// Every round of one run.
    pub fn total_rounds(&self) -> u32 {
        u32::from(self.guns.max(1)) * u32::from(self.rounds_per_gun.max(1))
    }

    /// Whether the run drops bombs, which fall under the aircraft once it is over the
    /// target, rather than firing guns or rockets ahead of it.
    pub fn drops_bombs(&self) -> bool {
        self.weapon.contains("bomb") || self.damage >= 300.0
    }

    /// Seconds from the call to the first impact. Guns and rockets open up at
    /// `target_attack_distance`, as soon as the `delay` ends: `target_attack_time_sec` is
    /// the flight from there to the target (225 m at 185 km/h is 4.4 s, against 4.25 s
    /// written), so the run in is the attack itself and never waited out before it. Bombs
    /// fall only after that flight.
    pub fn first_impact_secs(&self) -> f32 {
        if self.drops_bombs() {
            self.delay_secs + self.approach_distance_m / (self.speed / KMH_PER_MPS).max(1.0)
        } else {
            self.delay_secs
        }
    }

    /// The class of what this strike drops.
    pub fn ordnance_class(&self) -> OrdnanceClass {
        if self.damage >= 300.0 || self.aircraft_kind == AircraftKind::Heinkel {
            OrdnanceClass::Colossal
        } else if self.weapon.contains("rocket") {
            OrdnanceClass::RocketSalvo
        } else if self.weapon.contains("bomb") {
            OrdnanceClass::HeavyArtillery
        } else if self.aoe_radius_m > 0.0 {
            OrdnanceClass::CannonShell
        } else {
            OrdnanceClass::SmallArms
        }
    }
}

#[allow(clippy::too_many_arguments)]
const fn strike(
    ability: &'static str,
    aircraft_squad: &'static str,
    aircraft_kind: AircraftKind,
    weapon: &'static str,
    guns: u8,
    cost_mun: f32,
    recharge_secs: f32,
    delay_secs: f32,
    attack: [f32; 6],
    flight: [f32; 2],
    weapon_stats: [f32; 7],
    rounds_per_gun: u8,
) -> DirectionalCorridorSpec {
    DirectionalCorridorSpec {
        ability,
        aircraft_squad,
        aircraft_kind,
        weapon,
        guns,
        cost_mun,
        recharge_secs,
        delay_secs,
        approach_distance_m: attack[0],
        attack_time_secs: attack[1],
        lead_in_m: attack[2],
        lead_out_m: attack[3],
        sway_width_m: attack[4],
        sway_hz: attack[5],
        speed: flight[0],
        dive_height_m: flight[1],
        damage: weapon_stats[0],
        aoe_radius_m: weapon_stats[1],
        rate_of_fire: weapon_stats[2],
        burst_secs: weapon_stats[3],
        suppression: weapon_stats[4],
        friendly_fire: weapon_stats[5],
        penetration: weapon_stats[6],
        rounds_per_gun,
    }
}

/// The twelve retail directional ground-attack air strikes (`ui_direction_requirement`
/// `directional`; the Stuka smoke runs are [`crate::SimWorld::launch_smoke_run`], the recon
/// sweeps attack nothing). `attack`: distance, time, lead-in, lead-out, sway width, sway Hz.
/// `flight`: speed, dive height. `weapon_stats`: damage, blast radius, rate of fire, burst
/// seconds, suppression, friendly fire, penetration.
pub const DIRECTIONAL_AIR_STRIKES: &[DirectionalCorridorSpec] = &[
    // IL-2 Strafe (the Shock Rifle / Partisan vet ability): 2 x VYa-23, 2 dmg, 12 rps.
    strike(
        "il-2_supression_strafe",
        "il-2_stumovik_strafing_run_mp",
        AircraftKind::Il2,
        "il2_vya-23_autocannon_strafing_mp",
        2,
        45.0,
        80.0,
        2.0,
        [200.0, 3.0, 8.0, 10.0, 2.0, 1.0],
        [160.0, 15.0],
        [2.0, 5.0, 12.0, 4.5, 0.000_135, 0.025, 20.0],
        54,
    ),
    // IL-2 Sturmovik Strafing Run (`il-2_sturmovik_attack_advanced`).
    strike(
        "il-2_sturmovik_attack_advanced",
        "il-2_stumovik_squad_advanced_mp",
        AircraftKind::Il2,
        "il2_vya-23_autocannon_advanced_mp",
        2,
        100.0,
        140.0,
        4.0,
        [225.0, 4.25, 15.0, 15.0, 0.0, 0.0],
        [160.0, 15.0],
        [5.0, 4.0, 12.0, 4.5, 0.0135, 0.025, 20.0],
        54,
    ),
    // IL-2 Anti-Tank Rocket Run.
    strike(
        "il-2_anti_tank_rockets",
        "il-2_stumovik_squad_rocket_strafe_mp",
        AircraftKind::Il2,
        "il2_at_rockets",
        2,
        125.0,
        140.0,
        2.0,
        [225.0, 4.25, 15.0, 15.0, 0.0, 0.0],
        [160.0, 15.0],
        [20.0, 6.0, 1.0, 3.0, 0.0, 0.025, 80.0],
        3,
    ),
    // IL-2 Precision Bombing Strike: one 320 HP bomb.
    strike(
        "il-2_precision_bomb_strike",
        "il-2_sturmovik_rocket_squad_mp",
        AircraftKind::Il2,
        "il2_rockets_mp",
        1,
        200.0,
        60.0,
        1.0,
        [100.0, 2.125, 15.0, 15.0, 0.0, 0.0],
        [145.0, 50.0],
        [320.0, 10.0, 0.0, 0.0, 0.0, 0.025, 1000.0],
        1,
    ),
    // IL-2 PTAB Anti-Tank Bombing Run: a 6 s stick of 80 HP bomblets at 20 rps.
    strike(
        "il-2_anti_tank_bomb_strike",
        "il-2_sturmovik_anti_tank_bomb_squad_mp",
        AircraftKind::Il2,
        "il2_anti_tank_bombs",
        1,
        180.0,
        60.0,
        2.0,
        [100.0, 2.125, 20.0, 20.0, 1.0, 1.0],
        [175.0, 10.0],
        [80.0, 4.0, 20.0, 6.0, 0.0, 0.025, 1000.0],
        120,
    ),
    // Stuka JU-87D Anti-Infantry Strafe: 2 x MG 17, 2.5 dmg, 16 rps, no friendly fire.
    strike(
        "stuka_aerial_superiority_strafing_run",
        "stuka_ground_attack_squad",
        AircraftKind::Stuka,
        "stuka_mg_17",
        2,
        60.0,
        93.0,
        3.5,
        [225.0, 4.25, 15.0, 15.0, 0.0, 0.0],
        [185.0, 18.0],
        [2.5, 0.0, 16.0, 4.25, 0.25, 0.0, 2.0],
        68,
    ),
    // The Luftwaffe officer's strafe.
    strike(
        "stuka_aerial_superiority_strafing_run_officer_mp",
        "stuka_ground_attack_squad_officer_mp",
        AircraftKind::Stuka,
        "stuka_mg_17_strafe_mp",
        2,
        50.0,
        120.0,
        3.5,
        [225.0, 2.0, 15.0, 15.0, 0.0, 0.0],
        [185.0, 18.0],
        [2.5, 0.0, 16.0, 4.25, 0.02, 0.0, 2.0],
        68,
    ),
    // Stuka JU-87 Anti-Tank Strafe: 2 x 37 mm.
    strike(
        "stuka_aerial_superiority_close_air_support",
        "stuka_ground_anti_tank_squad_superiority",
        AircraftKind::Stuka,
        "stuka_37mm_cannon_left_superiority_mp",
        2,
        110.0,
        140.0,
        3.5,
        [225.0, 4.25, 15.0, 15.0, 0.0, 0.0],
        [150.0, 18.0],
        [20.0, 3.0, 1.0, 0.0, 0.2, 0.25, 180.0],
        3,
    ),
    // Fragmentation Bomb: a 6 s stick of 100 HP bombs at 4 rps.
    strike(
        "stuka_fragmentation_bomb",
        "stuka_ground_fragmentation_squad",
        AircraftKind::Stuka,
        "stuka_ab23_fragmentation_bomb",
        1,
        180.0,
        60.0,
        3.0,
        [150.0, 2.125, 15.0, 15.0, 1.0, 1.0],
        [275.0, 18.0],
        [100.0, 10.0, 4.0, 6.0, 0.0, 0.25, 70.0],
        24,
    ),
    // Incendiary Bombing Run.
    strike(
        "stuka_incendiary_bombs",
        "stuka_incendiary_bomb_squad",
        AircraftKind::Stuka,
        "stuka_incendiary_bombs",
        1,
        120.0,
        60.0,
        2.0,
        [100.0, 2.125, 20.0, 20.0, 0.0, 0.0],
        [175.0, 18.0],
        [40.0, 4.0, 1.5, 6.0, 0.0, 0.25, 1.0],
        9,
    ),
    // Heavy Bombing Run (He 111): an 8 s stick of 120 HP bombs at 6 rps.
    strike(
        "strategic_bombing_mp",
        "tactical_bomber_heinkel_mp",
        AircraftKind::Heinkel,
        "tactical_bomber_bombs_mp",
        1,
        250.0,
        180.0,
        5.0,
        [200.0, 5.0, 30.0, 10.0, 1.0, 1.0],
        [175.0, 80.0],
        [120.0, 5.0, 6.0, 8.0, 0.0, 0.5, 1000.0],
        48,
    ),
    // P-47 Strafing Run: 2 x .50 cal banks, 3 dmg, 16 rps for 8 s.
    strike(
        "usf_strafing_run",
        "p47_strafes",
        AircraftKind::P47,
        "p47_50cal_machineguns",
        2,
        90.0,
        93.0,
        3.5,
        [250.0, 8.0, 15.0, 50.0, 1.0, 1.0],
        [200.0, 15.0],
        [3.0, 4.0, 16.0, 8.0, 0.025, 1.0, 42.5],
        128,
    ),
];

/// The directional air strike `stem` fires, if it is one.
pub fn directional_air_strike(stem: &str) -> Option<&'static DirectionalCorridorSpec> {
    DIRECTIONAL_AIR_STRIKES.iter().find(|s| s.ability == stem)
}

/// The directional air strike a commander row casts (any of its ability stems).
pub fn doctrine_directional_air_strike(
    row: &DoctrineAbility,
) -> Option<&'static DirectionalCorridorSpec> {
    row.abilities.iter().find_map(|a| directional_air_strike(a))
}

/// Most impacts one run lays down; heavier rounds share the total damage.
pub const MAX_STRIKE_IMPACTS: u32 = 32;

/// One directional strike in the air or over the target, for the client's corridor
/// preview and aircraft pass. Gone a second after its last impact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveDirectionalStrike {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    /// `attrib/abilities/**` stem.
    pub ability: String,
    pub aircraft_kind: AircraftKind,
    /// The clicked target: the corridor's centre.
    pub x: f32,
    pub z: f32,
    /// Flight heading, the squad facing convention (`atan2(dx, dz)`).
    pub heading_rad: f32,
    pub corridor_len_m: f32,
    pub corridor_half_width_m: f32,
    pub lead_in_m: f32,
    pub lead_out_m: f32,
    pub dive_height_m: f32,
    pub speed: f32,
    pub elapsed_secs: f32,
    pub first_impact_secs: f32,
    pub last_impact_secs: f32,
}

impl ActiveDirectionalStrike {
    fn dir(&self) -> (f32, f32) {
        (self.heading_rad.psin(), self.heading_rad.pcos())
    }

    /// Where the guns open up (`lead_in` before the target along the heading).
    pub fn corridor_start(&self) -> (f32, f32) {
        let (dx, dz) = self.dir();
        (self.x - dx * self.lead_in_m, self.z - dz * self.lead_in_m)
    }

    /// Where they stop (`lead_out` past it).
    pub fn corridor_end(&self) -> (f32, f32) {
        let (dx, dz) = self.dir();
        (self.x + dx * self.lead_out_m, self.z + dz * self.lead_out_m)
    }

    /// Whether `(x, z)` lies in the corridor.
    pub fn corridor_contains(&self, x: f32, z: f32) -> bool {
        let (dx, dz) = self.dir();
        let (ox, oz) = (x - self.x, z - self.z);
        let along = ox * dx + oz * dz;
        let side = ox * dz - oz * dx;
        (-self.lead_in_m..=self.lead_out_m).contains(&along)
            && side.abs() <= self.corridor_half_width_m
    }

    /// 0 before the guns open, 1 once the last round is down.
    pub fn attack_progress(&self) -> f32 {
        let span = (self.last_impact_secs - self.first_impact_secs).max(SIM_DT);
        ((self.elapsed_secs - self.first_impact_secs) / span).clamp(0.0, 1.0)
    }
}

/// Milestone 55 lockstep state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M55State {
    /// Directional strikes in the air (BUG-096).
    #[serde(default)]
    pub strikes: Vec<ActiveDirectionalStrike>,
    /// Class of each shell, bomb or grenade still in the air that the sim knows better than
    /// its payload, by grenade id (BUG-097).
    #[serde(default)]
    pub grenade_classes: BTreeMap<u32, OrdnanceClass>,
    /// Retail friendly-fire bands of an air strike's rounds, by grenade id (BUG-103).
    #[serde(default)]
    pub grenade_ff: BTreeMap<u32, FriendlyFireBands>,
    /// The plane that carries each round it has yet to release, and the seconds the round is on
    /// its way once it has, by grenade id.
    #[serde(default)]
    pub plane_rounds: BTreeMap<u32, (u32, f32)>,
    /// Players who switched auto-vault on (BUG-105; off when absent).
    #[serde(default)]
    pub auto_vault: BTreeMap<PlayerId, bool>,
    /// Explicit vault orders still walking up to their wall.
    #[serde(default)]
    pub pending_vaults: BTreeMap<SquadId, PendingVault>,
    /// The wall a squad is stepping round (one detour per wall).
    #[serde(default)]
    pub detours: BTreeMap<SquadId, u32>,
    /// Explicit attacks on a field defense, by squad (BUG-106).
    #[serde(default)]
    pub defense_attacks: BTreeMap<SquadId, u32>,
    /// Seconds until each such squad fires at its defense again.
    #[serde(default)]
    pub defense_attack_cd: BTreeMap<SquadId, f32>,
    /// Heading of the directional commander call being cast right now (never stored
    /// between commands).
    #[serde(skip)]
    pub next_heading: Option<f32>,
    /// Friendly-fire bands of the blast being resolved right now.
    #[serde(skip)]
    pub blast_ff: Option<FriendlyFireBands>,
    /// Ordnance class of the blast being resolved right now.
    #[serde(skip)]
    pub blast_class: Option<OrdnanceClass>,
    /// Blasts this tick with their classes. Cleared each tick.
    #[serde(skip)]
    pub last_explosions: Vec<ClassifiedExplosion>,
    /// Squad positions at the start of this tick (the one-way border, BUG-104).
    #[serde(skip)]
    pub tick_start: Vec<(SquadId, f32, f32)>,
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // Per tick and hash
    // -----------------------------------------------------------------------------------

    /// Start of the tick: forget last tick's blasts and note where everyone stands.
    pub(crate) fn m55_begin_tick(&mut self) {
        self.m55.last_explosions.clear();
        self.m55.tick_start = self.squads.values().map(|s| (s.id, s.x, s.z)).collect();
    }

    /// Before movement (after the M21 vaults ran): explicit and automatic vaults, detours
    /// round walls, and attacks on field defenses.
    pub(crate) fn m55_step_before_movement(&mut self) {
        self.m55_step_pending_vaults();
        self.m55_step_wall_crossings();
        self.m55_step_defense_attacks();
    }

    /// End of the tick: directional strikes age, the border holds.
    pub(crate) fn step_m55(&mut self) {
        for s in &mut self.m55.strikes {
            s.elapsed_secs += SIM_DT;
        }
        self.m55
            .strikes
            .retain(|s| s.elapsed_secs <= s.last_impact_secs + 1.0);
        let live: std::collections::BTreeSet<u32> = self.grenades.iter().map(|g| g.id).collect();
        self.m55.grenade_classes.retain(|id, _| live.contains(id));
        self.m55.grenade_ff.retain(|id, _| live.contains(id));
        self.m55.plane_rounds.retain(|id, _| live.contains(id));
        let alive = |w: &SimWorld, id: &SquadId| w.squads.get(id).is_some_and(|s| s.models > 0);
        let ids: Vec<SquadId> = self.m55.pending_vaults.keys().copied().collect();
        for id in ids {
            if !alive(self, &id) {
                self.m55.pending_vaults.remove(&id);
            }
        }
        let ids: Vec<SquadId> = self.m55.defense_attacks.keys().copied().collect();
        for id in ids {
            if !alive(self, &id) {
                self.m55.defense_attacks.remove(&id);
                self.m55.defense_attack_cd.remove(&id);
            }
        }
        self.m55_enforce_border();
    }

    pub(crate) fn m55_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for s in &self.m55.strikes {
            out.extend([
                u64::from(s.id),
                u64::from(s.heading_rad.to_bits()),
                u64::from(s.elapsed_secs.to_bits()),
            ]);
        }
        for (p, on) in &self.m55.auto_vault {
            out.push(0x55a0_0000 | (u64::from(*p) << 1) | u64::from(*on));
        }
        for (id, v) in &self.m55.pending_vaults {
            out.extend([
                u64::from(*id) | 0x55b0_0000_0000,
                u64::from(v.land.0.to_bits()),
                u64::from(v.land.1.to_bits()),
            ]);
        }
        for (id, wall) in &self.m55.detours {
            out.push(u64::from(*id) | (u64::from(*wall) << 32) | 0x55d0_0000_0000_0000);
        }
        for (id, def) in &self.m55.defense_attacks {
            out.push(u64::from(*id) | (u64::from(*def) << 32) | 0x55e0_0000_0000_0000);
        }
        out
    }

    /// Route the M55 commands.
    pub(crate) fn m55_apply_command(&mut self, player_id: PlayerId, cmd: &crate::SimCommand) {
        use crate::SimCommand as C;
        match cmd {
            C::CallOffMapDirectional {
                slot,
                x,
                z,
                heading_rad,
            } => {
                self.m55_call_directional(player_id, *slot, (*x, *z), *heading_rad);
            }
            C::SetAutoVault { enabled } => {
                self.set_auto_vault(player_id, *enabled);
            }
            C::VaultBarrier { squad_ids, x, z } => {
                for &id in squad_ids {
                    self.order_vault_barrier(player_id, id, *x, *z);
                }
            }
            C::AttackFieldDefense {
                squad_ids,
                defense_id,
            } => {
                for &id in squad_ids {
                    self.order_attack_field_defense(player_id, id, *defense_id);
                }
            }
            _ => {}
        }
    }

    /// A new plain order for `squad_id` ends its M55 vault walk, detour and defense attack.
    pub(crate) fn m55_cancel_for_order(&mut self, squad_id: SquadId) {
        self.m55.pending_vaults.remove(&squad_id);
        self.m55.detours.remove(&squad_id);
        self.m55.defense_attacks.remove(&squad_id);
        self.m55.defense_attack_cd.remove(&squad_id);
    }

    // -----------------------------------------------------------------------------------
    // BUG-096
    // -----------------------------------------------------------------------------------

    /// The directional air strike commander slot `slot` of `player_id`'s locked-in
    /// commander casts, if it is one: the client then takes a click-drag and draws the
    /// corridor ([`DirectionalCorridorSpec::corridor_len_m`] by
    /// [`DirectionalCorridorSpec::corridor_half_width_m`] along the drag).
    pub fn ability_is_directional_air_strike(
        &self,
        player_id: PlayerId,
        slot: u8,
    ) -> Option<DirectionalCorridorSpec> {
        let commander = self.active_retail_commander(player_id)?;
        let row = commander.doctrine().get(slot as usize).copied()?;
        doctrine_directional_air_strike(row).copied()
    }

    /// Strikes in the air or over their targets.
    pub fn active_directional_strikes(&self) -> &[ActiveDirectionalStrike] {
        &self.m55.strikes
    }

    /// [`crate::SimCommand::CallOffMapDirectional`]: cast slot `slot` at `target`, flown along
    /// `heading_rad`. Any other ability of the slot casts as a plain click.
    pub(crate) fn m55_call_directional(
        &mut self,
        player_id: PlayerId,
        slot: u8,
        target: (f32, f32),
        heading_rad: f32,
    ) {
        if !heading_rad.is_finite() {
            return;
        }
        self.m55.next_heading = Some(heading_rad);
        self.use_retail_commander_ability(player_id, slot, target.0, target.1);
        self.m55.next_heading = None;
    }

    /// Called by `execute_doctrine` first: a directional air strike flies its corridor.
    /// Returns whether it handled the row.
    pub(crate) fn m55_try_directional_strike(
        &mut self,
        player_id: PlayerId,
        row: &DoctrineAbility,
        name: &str,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(spec) = doctrine_directional_air_strike(row).copied() else {
            return false;
        };
        let heading = self.m55.next_heading.take().unwrap_or_else(|| {
            // A plain click (or the AI): the aircraft comes in from the caster's base.
            let (hx, hz) = self
                .players
                .get(player_id as usize)
                .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
            let (dx, dz) = (x - hx, z - hz);
            if dx * dx + dz * dz < 1.0 {
                0.0
            } else {
                dx.patan2(dz)
            }
        });
        self.launch_directional_strike(player_id, &spec, name, (x, z), heading);
        true
    }

    /// Lay `spec`'s run on the corridor centred on `target` along `heading`. Returns the
    /// strike's id.
    pub fn launch_directional_strike(
        &mut self,
        player_id: PlayerId,
        spec: &DirectionalCorridorSpec,
        name: &str,
        target: (f32, f32),
        heading: f32,
    ) -> u32 {
        let team = self.players.get(player_id as usize).map_or(0, |p| p.team);
        let first_round = self.grenades.len();
        self.m55_lay_rounds(player_id, spec, name, target, heading);
        let first = spec.first_impact_secs();
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.load_plane_rounds(
            id,
            first_round,
            crate::commanders::aircraft_in_flight::STRIKE_ROUND_FLIGHT_SECS,
        );
        self.m55.strikes.push(ActiveDirectionalStrike {
            id,
            owner: player_id,
            team,
            ability: spec.ability.to_string(),
            aircraft_kind: spec.aircraft_kind,
            x: target.0,
            z: target.1,
            heading_rad: heading,
            corridor_len_m: spec.corridor_len_m(),
            corridor_half_width_m: spec.corridor_half_width_m(),
            lead_in_m: spec.lead_in_m,
            lead_out_m: spec.lead_out_m,
            dive_height_m: spec.dive_height_m,
            speed: spec.speed,
            elapsed_secs: 0.0,
            first_impact_secs: first,
            last_impact_secs: first + spec.attack_time_secs,
        });
        self.push_ticker(
            target.0,
            target.1,
            name.to_uppercase(),
            TickerKind::Critical,
        );
        id
    }

    /// The rounds of one run of `spec`, without the aircraft the client draws for it.
    pub(crate) fn m55_lay_rounds(
        &mut self,
        player_id: PlayerId,
        spec: &DirectionalCorridorSpec,
        name: &str,
        target: (f32, f32),
        heading: f32,
    ) {
        let team = self.players.get(player_id as usize).map_or(0, |p| p.team);
        let (dx, dz) = (heading.psin(), heading.pcos());
        let total = spec.total_rounds();
        let impacts = total.clamp(1, MAX_STRIKE_IMPACTS);
        let per_impact_damage = spec.damage * total as f32 / impacts as f32;
        let per_impact_rounds = total as f32 / impacts as f32;
        let radius = spec.aoe_radius_m.max(1.25);
        let first = spec.first_impact_secs();
        let class = spec.ordnance_class();
        let ff = self
            .stats
            .thrown_weapons
            .get(spec.weapon)
            .map_or_else(
                || FriendlyFireBands::falling_off(spec.friendly_fire, &crate::stats::AoeProfile::default()),
                |w| w.friendly.into(),
            );
        let len = spec.corridor_len_m();
        for i in 0..impacts {
            let u = (i as f32 + 0.5) / impacts as f32;
            let t_attack = spec.attack_time_secs * u;
            let along = -spec.lead_in_m + len * u;
            // The aim sways across the line; two wing guns land either side of it.
            let sway = spec.sway_width_m * (std::f32::consts::TAU * spec.sway_hz * t_attack).psin();
            let gun = if spec.guns >= 2 {
                if i % 2 == 0 { -0.6 } else { 0.6 }
            } else {
                0.0
            };
            let side = sway + gun;
            let (tx, tz) = (
                target.0 + dx * along + dz * side,
                target.1 + dz * along - dx * side,
            );
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            let fuse = (first + t_attack).max(SIM_DT);
            let supp = (spec.suppression * per_impact_rounds).min(1.0);
            if supp > 0.0 {
                self.m49.shell_suppression.insert(id, supp);
            }
            self.m55.grenade_classes.insert(id, class);
            self.m55.grenade_ff.insert(id, ff);
            self.m72.shell_pen.insert(id, spec.penetration);
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: team,
                start_x: tx - dx * 20.0,
                start_z: tz - dz * 20.0,
                target_x: tx,
                target_z: tz,
                fuse_total: fuse,
                fuse_remaining: fuse,
                payload: GrenadePayload::Shell {
                    radius_dm: (radius * 10.0).round() as u16,
                    damage: per_impact_damage.round().clamp(1.0, f32::from(u16::MAX)) as u16,
                },
                source_player: player_id,
                source_name: name.to_string(),
                source_role: SquadRole::LineInfantry,
                source_mortar: true,
                source_squad: None,
            });
        }
    }
}
