//! Milestone 55: JD's M55 playtest, the simulation side (BUG-096 to BUG-108).
//!
//! Every number below was read from the installed `AttribArchive.sga` (patch 4.0.24336.0);
//! `m55_sim_tests` re-reads the archive and holds each table to it (the live tests return
//! early when the game is not mounted).
//!
//! * **BUG-096 directional air strikes.** [`DIRECTIONAL_AIR_STRIKES`] lists the twelve retail
//!   commander air strikes whose `ui_direction_requirement` is `directional` and whose
//!   `air_strike_action` attacks the ground. [`SimWorld::ability_is_directional_air_strike`]
//!   tells the client which commander slot takes a click-drag; a directional call
//!   ([`crate::SimCommand::CallOffMapDirectional`], or
//!   [`crate::SimCommand::UseDirectionalCommanderAbility`] on such a slot) lays the bursts
//!   along the dragged heading, centred on the click, from `target_lead_in_distance` before
//!   it to `target_lead_out_distance` past it ([`ActiveDirectionalStrike`]).
//! * **BUG-097 ordnance classes.** [`OrdnanceClass`] sorts every blast, shell and shot by its
//!   retail yield so the client picks the matching effect
//!   ([`SimWorld::last_explosion_classes`], [`SimWorld::grenade_ordnance_class`],
//!   [`SimWorld::last_shot_ordnance_classes`]).
//! * **BUG-098** retreating infantry is never run over ([`crush_immune`]).
//! * **BUG-100** one source of truth for fog of war ([`SimWorld::is_point_revealed_to_team`],
//!   [`SimWorld::team_sight_circles`]).
//! * **BUG-101** [`SimWorld::squad_vet_progress`] for the unit card's experience bar.
//! * **BUG-103** retail `area_effect/damage_friendly` bands per explosive
//!   ([`RETAIL_FRIENDLY_FIRE`]); the demolition charge deals its full blast to everyone.
//! * **BUG-104** the playable border is one-way ([`SimWorld::m55_enforce_border`]).
//! * **BUG-105** per-player auto-vault (off by default), explicit vaults and clean detours.
//! * **BUG-106** [`crate::SimCommand::AttackFieldDefense`] shoots a neutral buildable apart.
//! * **BUG-108** minimum range: [`SimWorld::unit_barrage_range_bounds`] and order refusal.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::doctrine::DoctrineAbility;
use crate::protocol::{FieldDefenseKind, SquadRole};
use crate::squad_kits::{AbilityArchetype, AbilityTargetMode, RetailAbilitySpec};
use crate::{
    ActiveGrenade, GrenadePayload, PlayerId, SIM_DT, ShotEvent, SimWorld, Squad, SquadId, TeamId,
    TickerKind, dist_sq,
};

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

    /// Seconds from the call to the first impact: the delay, then the run in from
    /// `target_attack_distance` at the aircraft's speed.
    pub fn first_impact_secs(&self) -> f32 {
        self.delay_secs + self.approach_distance_m / (self.speed / KMH_PER_MPS).max(1.0)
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
        (self.heading_rad.sin(), self.heading_rad.cos())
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

// =======================================================================================
// BUG-097: ordnance classes
// =======================================================================================

/// Retail yield class of a blast, shell or shot (the client's effect tier).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum OrdnanceClass {
    /// Rifles and machine guns: no blast.
    SmallArms,
    /// 81/82 mm mortars, hand and rifle grenades.
    #[default]
    MortarOrGrenade,
    /// Tank and anti-tank guns, AP and HE (ZiS-3, PaK 40, 57 mm, 6-pdr, 17-pdr, T-34,
    /// Sherman, Panzer IV, Panther, Tiger, SU-76, SU-85).
    CannonShell,
    /// Satchels, Gammon bombs and every mine.
    SatchelOrMine,
    /// Rocket artillery and aircraft rockets (Katyusha, Walking Stuka, Panzerwerfer,
    /// Nebelwerfer, Calliope, Land Mattress, IL-2 and P-47 rockets).
    RocketSalvo,
    /// 105 to 152 mm guns and howitzers, the 120 mm mortar, off-map heavy barrages.
    HeavyArtillery,
    /// Demolition charges, the 203 mm B-4, Stuka and He 111 bombs, railway guns, the heavy
    /// satchel.
    Colossal,
}

fn has_any(s: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| s.contains(k))
}

/// The class of a blast from its source name (ability, squad or weapon), payload and size.
pub fn classify_ordnance(
    source_name: &str,
    payload: Option<GrenadePayload>,
    damage: f32,
    radius: f32,
) -> OrdnanceClass {
    let n = source_name.to_ascii_lowercase();
    if has_any(
        &n,
        &[
            "demolition",
            "demoliion",
            "b-4",
            "b4_",
            "203",
            "railway",
            "240mm",
            "stuka dive",
            "dive bomb",
            "heinkel",
            "heavy bombing",
            "strategic_bombing",
            "heavy satchel",
            "gammon_bomb_heavy",
        ],
    ) {
        return OrdnanceClass::Colossal;
    }
    if has_any(
        &n,
        &[
            "satchel", "gammon", " mine", "mine ", "_mine", "mine_", "teller", "s-mine", "smine",
            "tm-35", "pmd",
        ],
    ) {
        return OrdnanceClass::SatchelOrMine;
    }
    if has_any(
        &n,
        &[
            "katyusha",
            "kaytusha",
            "bm-13",
            "walking stuka",
            "wurfrahmen",
            "walking_stuka",
            "panzerwerfer",
            "nebel",
            "calliope",
            "mattress",
            "rocket",
            "sturmtiger",
        ],
    ) {
        return OrdnanceClass::RocketSalvo;
    }
    if has_any(
        &n,
        &[
            "ml-20",
            "ml_20",
            "152",
            "105",
            "lefh",
            "le_fh",
            "howitzer",
            "priest",
            "sexton",
            "25-pounder",
            "25 pounder",
            "25_pounder",
            "25lb",
            "120",
            "hm-38",
            "barrage",
            "artillery",
            "m-30",
            "isu",
            "brummbar",
            "sturmpanzer",
            "bomb",
        ],
    ) {
        return OrdnanceClass::HeavyArtillery;
    }
    match payload {
        Some(GrenadePayload::SatchelCharge) => return OrdnanceClass::SatchelOrMine,
        Some(
            GrenadePayload::Blast
            | GrenadePayload::Molotov
            | GrenadePayload::RifleGrenade
            | GrenadePayload::BundleGrenade
            | GrenadePayload::IncendiaryGrenade,
        ) => {
            return OrdnanceClass::MortarOrGrenade;
        }
        _ => {}
    }
    if has_any(&n, &["mortar", "grenade", "82mm", "81mm", "pm-41", "grw"]) {
        return OrdnanceClass::MortarOrGrenade;
    }
    if has_any(
        &n,
        &[
            "zis",
            "pak",
            "57mm",
            "6-pounder",
            "6_pounder",
            "17-pounder",
            "17_pounder",
            "76mm",
            "75mm",
            "85mm",
            "88mm",
            "kwk",
            "t-34",
            "t34",
            "sherman",
            "panzer",
            "panther",
            "tiger",
            "su-76",
            "su-85",
            "cannon",
            "gun",
        ],
    ) {
        return OrdnanceClass::CannonShell;
    }
    // Unnamed: by yield.
    if damage >= 300.0 || radius >= 10.0 {
        OrdnanceClass::Colossal
    } else if damage >= 150.0 || radius >= 6.5 {
        OrdnanceClass::HeavyArtillery
    } else if radius > 0.0 || damage > 0.0 {
        OrdnanceClass::MortarOrGrenade
    } else {
        OrdnanceClass::SmallArms
    }
}

/// The class of a shot by its retail weapon stem; `None` for an empty stem.
pub fn classify_weapon_stem(stem: &str) -> Option<OrdnanceClass> {
    if stem.is_empty() {
        return None;
    }
    let s = stem.to_ascii_lowercase();
    if has_any(
        &s,
        &[
            "mg",
            "rifle",
            "smg",
            "carbine",
            "pistol",
            "kar98",
            "mosin",
            "ppsh",
            "mp40",
            "mp44",
            "stg",
            "garand",
            "thompson",
            "bren",
            "lee_enfield",
            "dp-28",
            "dshk",
            "maxim",
            "m1919",
            "m2hb",
            "50cal",
            "browning",
            "flame",
            "sniper",
            "ptrs",
            "boys",
            "coax",
            "_bar_",
            "m1_carbine",
        ],
    ) && !has_any(&s, &["grenade", "cannon"])
    {
        return Some(OrdnanceClass::SmallArms);
    }
    if has_any(
        &s,
        &[
            "panzerfaust",
            "panzerschreck",
            "bazooka",
            "piat",
            "faust",
            "schreck",
            "recoilless",
        ],
    ) {
        return Some(OrdnanceClass::CannonShell);
    }
    Some(classify_ordnance(&s, None, 0.0, 0.0))
}

/// One blast this tick, with its class (BUG-097).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassifiedExplosion {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub damage: f32,
    pub class: OrdnanceClass,
    /// Ability, squad or weapon behind it.
    pub source_name: String,
}

// =======================================================================================
// BUG-098: crush immunity
// =======================================================================================

/// Whether no vehicle may crush `sq`: JD's M55 rule, retreating infantry is never run over
/// (retail `squad_retreat_ext` authors no crush modifier: received accuracy x0.4, received
/// suppression x0, speed +2; JD rules the immunity); the garrisoned, the boarded and the
/// dead never stand in a lane.
pub fn crush_immune(sq: &Squad) -> bool {
    sq.retreating || sq.models == 0 || sq.garrisoned_in.is_some() || sq.boarded_in.is_some()
}

// =======================================================================================
// BUG-100: fog of war, one source of truth
// =======================================================================================

/// What lifts the fog in a [`SightCircle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SightSource {
    Squad,
    Headquarters,
    Building,
    Point,
    Defense,
    Recon,
    Linger,
    RadioBeacon,
    Aircraft,
    Flare,
}

/// One circle of a team's sight (what the client's fog shroud clears). Ground circles stop
/// at intact heavy hedgerows and smoke ([`SimWorld::is_point_revealed_to_team`] is exact).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SightCircle {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub source: SightSource,
    /// Ground sight (hedgerows and smoke stop it); aircraft, recon and flares see from above.
    pub ground: bool,
}

// =======================================================================================
// BUG-101: veterancy progress
// =======================================================================================

/// A squad's experience against its current tier, for the unit card's bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VetProgress {
    pub cur_xp: f32,
    /// Experience of the rank held (0 at rank 0) and of the next (`= tier_start` at max).
    pub tier_start_xp: f32,
    pub tier_end_xp: f32,
    /// Share of the way to the next rank, 1 at max.
    pub fraction_0_to_1: f32,
    pub vet_level: u8,
    pub max_vet: u8,
    pub is_max_vet: bool,
}

/// Experience a squad needs for rank `rank` (cumulative): its live `veterancy_rank` table,
/// or the retail defaults when the blueprint authors none.
pub fn vet_threshold(sq: &Squad, rank: u8) -> f32 {
    if rank == 0 {
        return 0.0;
    }
    sq.vet_ranks
        .iter()
        .find(|r| r.rank == rank)
        .map(|r| r.xp_required)
        .unwrap_or(match rank {
            1 => 800.0,
            2 => 1800.0,
            3 => 3600.0,
            4 => 4800.0,
            _ => 6400.0,
        })
}

// =======================================================================================
// BUG-103: retail friendly-fire bands
// =======================================================================================

/// Retail `area_effect/damage_friendly` near / mid / far: the share of a blast the firer's
/// own side takes at each `area_effect/distance` band (the same bands as the damage).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FriendlyFireBands {
    pub near: f32,
    pub mid: f32,
    pub far: f32,
}

impl FriendlyFireBands {
    pub const fn flat(v: f32) -> Self {
        Self {
            near: v,
            mid: v,
            far: v,
        }
    }

    /// Share at `reach` from a `radius` blast shaped by `profile`.
    pub fn at(&self, reach: f32, radius: f32, profile: &crate::stats::AoeProfile) -> f32 {
        let r = radius.max(0.01);
        if reach <= profile.near_frac * r {
            self.near
        } else if reach <= profile.mid_frac * r {
            self.mid
        } else {
            self.far
        }
    }
}

/// JD's M55 rule: a demolition charge's blast hurts everyone in it at full strength, the
/// planter's own men too. Retail `engineer_demoliion_mp` authors `damage_friendly` 0.25 at
/// every band, but JD's playtest rules the charge is the indiscriminate explosive he
/// remembers from the retail game.
pub const DEMOLITION_FRIENDLY_FIRE: FriendlyFireBands = FriendlyFireBands::flat(1.0);

/// Retail `damage_friendly` of the explosives the sim names, matched on the blast's source
/// name (`(keys, weapon stem, bands)`; first match wins). `m55_sim_tests` reads every
/// weapon stem live.
pub const RETAIL_FRIENDLY_FIRE: &[(&[&str], &str, FriendlyFireBands)] = &[
    (&["teller"], "teller_mine_mp", FriendlyFireBands::flat(1.0)),
    (
        &["riegel"],
        "axis_riegel_43_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["s-mine", "smine", "schu"],
        "axis_mine_anti_personnel_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["m6 ", "m6_", "m20"],
        "m20_m6_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &[" mine", "mine ", "_mine", "mine_"],
        "axis_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["heavy gammon"],
        "tommy_gammon_bomb_heavy",
        FriendlyFireBands {
            near: 0.5,
            mid: 0.5,
            far: 0.25,
        },
    ),
    (
        &["gammon"],
        "tommy_gammon_bomb_medium",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["satchel"],
        "penal_troop_satchel_charge_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &[
            "lee-enfield rifle grenade",
            "lee enfield",
            "no. 68",
            "no.68",
        ],
        "lee_enfield_rifle_grenade_mp",
        FriendlyFireBands {
            near: 1.0,
            mid: 0.625,
            far: 0.15,
        },
    ),
    (
        &["rifle grenade"],
        "grenadier_kar_98k_rifle_grenade_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["bundle"],
        "panzer_grenadier_bundled_stielgranate_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["molotov"],
        "molotov_cocktail_weapon_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (&["grenade"], "mk2_mp", FriendlyFireBands::flat(0.25)),
    (
        &["isu-152", "isu152"],
        "isu152_ml-20s_152mm_howitzer_gun_mp",
        FriendlyFireBands {
            near: 0.5,
            mid: 0.075,
            far: 0.025,
        },
    ),
    (
        &["katyusha", "kaytusha", "bm-13"],
        "katyusha_bm_13_16_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["walking stuka", "wurfrahmen"],
        "walking_stuka_rockets_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["panzerwerfer", "nebel"],
        "panzerwerfer_rockets_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["calliope"],
        "t34_calliope_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["mattress"],
        "land_mattress_60lb_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["b-4", "203"],
        "203mm_b-4_barrage_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["ml-20", "ml_20", "m-30", "152"],
        "152mm_m-30_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["lefh", "le_fh", "105mm howitzer", "lefh 18"],
        "howitzer_105mm_gun_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["priest"],
        "m7b1_priest_m2a1_105mm_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["sexton", "25-pounder", "25 pounder"],
        "sexton_spg_25_pounder_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["mortar"],
        "grw34_81mm_mortar_mp",
        FriendlyFireBands::flat(0.025),
    ),
];

/// The retail bands the blast pipeline applies by name, where the sim's role rule
/// ([`crate::m26`]: indirect 0.025, cannon 0.5, other explosives 0.25) is wrong: the
/// demolition charge (JD's full 1.0), mines (1.0), the heavy Gammon bomb (0.5 / 0.5 / 0.25)
/// and the Lee-Enfield rifle grenade (1.0 / 0.625 / 0.15).
pub fn banded_friendly_fire_override(source_name: &str) -> Option<FriendlyFireBands> {
    let n = source_name.to_ascii_lowercase();
    if has_any(&n, &["demolition", "demoliion"]) {
        return Some(DEMOLITION_FRIENDLY_FIRE);
    }
    if has_any(
        &n,
        &[
            " mine",
            "mine ",
            "_mine",
            "mine_",
            "teller",
            "riegel",
            "heavy gammon",
            "lee-enfield",
            "lee enfield",
        ],
    ) {
        return retail_friendly_fire_for(&n);
    }
    None
}

/// The retail friendly-fire bands of a blast named `source_name`, if the sim knows them.
pub fn retail_friendly_fire_for(source_name: &str) -> Option<FriendlyFireBands> {
    let n = source_name.to_ascii_lowercase();
    if has_any(&n, &["demolition", "demoliion"]) {
        return Some(DEMOLITION_FRIENDLY_FIRE);
    }
    RETAIL_FRIENDLY_FIRE
        .iter()
        .find(|(keys, _, _)| has_any(&n, keys))
        .map(|&(_, _, b)| b)
}

// =======================================================================================
// BUG-105: vaulting
// =======================================================================================

/// A man climbs a wall from this far (m) before it to as far behind it: three quarters of a
/// second at a line infantryman's walk.
pub const CLIMB_REACH_M: f32 = 1.1;
/// How far ahead a moving squad looks for a wall in its way (m).
pub const VAULT_LOOKAHEAD_M: f32 = 2.0;
/// A squad that does not vault plans round every sandbag wall within this much (m) of its
/// route (BUG-313).
pub const WALL_ROUTE_LOOK_M: f32 = 30.0;
/// Clearance kept from a wall face when stepping round or landing past it (m).
pub const WALL_CLEARANCE_M: f32 = 1.0;
/// A [`crate::SimCommand::VaultBarrier`] picks the wall within this of the click (m).
pub const VAULT_BARRIER_PICK_M: f32 = 4.0;

/// A squad's vault in progress, for the client's hop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VaultState {
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// Squad centre's share of the hop (0..1).
    pub progress: f32,
}

/// One explicit vault order still walking up to its wall.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PendingVault {
    pub approach: (f32, f32),
    pub land: (f32, f32),
}

/// A wall segment a squad can vault: a finished sandbag wall.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wall {
    id: u32,
    x: f32,
    z: f32,
    /// Unit tangent and normal.
    t: (f32, f32),
    n: (f32, f32),
    half_len: f32,
    half_depth: f32,
}

impl Wall {
    fn local(&self, x: f32, z: f32) -> (f32, f32) {
        let (ox, oz) = (x - self.x, z - self.z);
        (ox * self.t.0 + oz * self.t.1, ox * self.n.0 + oz * self.n.1)
    }

    fn world(&self, along: f32, side: f32) -> (f32, f32) {
        (
            self.x + self.t.0 * along + self.n.0 * side,
            self.z + self.t.1 * along + self.n.1 * side,
        )
    }

    /// Where the segment `a -> b` crosses the wall's centre line, as a fraction of the
    /// segment, when it does within the wall's length.
    fn crossing(&self, a: (f32, f32), b: (f32, f32)) -> Option<f32> {
        let (aa, sa) = self.local(a.0, a.1);
        let (ab, sb) = self.local(b.0, b.1);
        // Starting on the wall (inside its depth) or ending on it is a seat, not a crossing.
        if sa.abs() <= self.half_depth || sb.abs() <= self.half_depth * 0.25 {
            return None;
        }
        if sa.signum() == sb.signum() {
            return None;
        }
        let k = sa / (sa - sb);
        let along = aa + (ab - aa) * k;
        (along.abs() <= self.half_len + 0.3).then_some(k)
    }
}

// =======================================================================================
// Lockstep state
// =======================================================================================

/// The terrain with every standing sandbag wall closed, for a squad that does not vault.
fn walled(nav: &crate::pathing::NavGrid, walls: &[Wall]) -> crate::pathing::NavGrid {
    let mut grid = nav.clone();
    let mut pieces = grid.foot_walls().to_vec();
    pieces.extend(walls.iter().map(|w| crate::pathing::FootWall {
        entity_id: u32::MAX - w.id,
        x: w.x,
        z: w.z,
        tangent_x: w.t.0,
        tangent_z: w.t.1,
        half_len: w.half_len,
        half_depth: w.half_depth,
        vaultable: false,
        breakable: false,
    }));
    grid.set_foot_walls(pieces);
    grid
}

/// A route on `grid` that crosses none of `walls`, when there is one.
fn clean_way(
    grid: &crate::pathing::NavGrid,
    walls: &[Wall],
    p: (f32, f32),
    goal: (f32, f32),
) -> Option<Vec<(f32, f32)>> {
    let path = grid.find_path_for(p.0, p.1, goal.0, goal.1, crate::NavAgent::Infantry);
    let mut from = p;
    let clean = !path.is_empty()
        && path.iter().all(|&to| {
            let ok = walls.iter().all(|w| w.crossing(from, to).is_none());
            from = to;
            ok
        });
    clean.then_some(path)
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
                dx.atan2(dz)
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
        self.m55_lay_rounds(player_id, spec, name, target, heading);
        let first = spec.first_impact_secs();
        let id = self.next_fx_id;
        self.next_fx_id += 1;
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
        let (dx, dz) = (heading.sin(), heading.cos());
        let total = spec.total_rounds();
        let impacts = total.clamp(1, MAX_STRIKE_IMPACTS);
        let per_impact_damage = spec.damage * total as f32 / impacts as f32;
        let per_impact_rounds = total as f32 / impacts as f32;
        let radius = spec.aoe_radius_m.max(1.25);
        let first = spec.first_impact_secs();
        let class = spec.ordnance_class();
        let ff = FriendlyFireBands::flat(spec.friendly_fire);
        let len = spec.corridor_len_m();
        for i in 0..impacts {
            let u = (i as f32 + 0.5) / impacts as f32;
            let t_attack = spec.attack_time_secs * u;
            let along = -spec.lead_in_m + len * u;
            // The aim sways across the line; two wing guns land either side of it.
            let sway = spec.sway_width_m * (std::f32::consts::TAU * spec.sway_hz * t_attack).sin();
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

    // -----------------------------------------------------------------------------------
    // BUG-097
    // -----------------------------------------------------------------------------------

    /// Every blast of this tick with its retail yield class.
    pub fn last_explosion_classes(&self) -> &[ClassifiedExplosion] {
        &self.m55.last_explosions
    }

    /// The class of grenade, shell or bomb `grenade_id` still in the air.
    pub fn grenade_ordnance_class(&self, grenade_id: u32) -> Option<OrdnanceClass> {
        if let Some(c) = self.m55.grenade_classes.get(&grenade_id) {
            return Some(*c);
        }
        let g = self.grenades.iter().find(|g| g.id == grenade_id)?;
        let (radius, damage) = g.payload.blast();
        Some(classify_ordnance(
            &g.source_name,
            Some(g.payload),
            damage,
            radius,
        ))
    }

    /// The class of each shot of [`SimWorld::last_shots`] this tick, in the same order.
    pub fn last_shot_ordnance_classes(&self) -> Vec<Option<OrdnanceClass>> {
        self.last_shots.iter().map(shot_ordnance_class).collect()
    }

    /// Note a blast for [`Self::last_explosion_classes`] (the grenade loop sets its class
    /// first; any other blast is classed by its source name and yield).
    pub(crate) fn m55_note_blast(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        source_name: &str,
    ) {
        let class = self
            .m55
            .blast_class
            .unwrap_or_else(|| classify_ordnance(source_name, None, damage, radius));
        if self.m55.last_explosions.len() < 256 {
            self.m55.last_explosions.push(ClassifiedExplosion {
                x,
                z,
                radius,
                damage,
                class,
                source_name: source_name.to_string(),
            });
        }
    }

    // -----------------------------------------------------------------------------------
    // BUG-100
    // -----------------------------------------------------------------------------------

    /// Whether `team` sees the ground at `(x, z)`: the single test the sim's targeting and
    /// [`SimWorld::is_squad_visible_to_team`] use for any non-camouflaged unit (same as
    /// [`SimWorld::is_point_visible_to_team`]). Drive the fog shroud from this.
    pub fn is_point_revealed_to_team(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.is_point_visible_to_team(team, x, z)
    }

    /// Every sight circle of `team`: squads (their effective sight), HQs, base buildings,
    /// owned points, caches and emplacements, recon, linger bubbles, radio beacons, aircraft
    /// and burning flares. The fog shroud clears these; hedgerows and smoke still cut ground
    /// sight ([`Self::is_point_revealed_to_team`] is exact).
    pub fn team_sight_circles(&self, team: TeamId) -> Vec<SightCircle> {
        let mut out = Vec::new();
        let mut push = |x: f32, z: f32, radius: f32, source: SightSource, ground: bool| {
            if radius > 0.0 {
                out.push(SightCircle {
                    x,
                    z,
                    radius,
                    source,
                    ground,
                });
            }
        };
        for s in self.squads.values() {
            if s.team == team && s.models > 0 && s.boarded_in.is_none() {
                push(
                    s.x,
                    s.z,
                    self.effective_sight_radius(s),
                    SightSource::Squad,
                    true,
                );
            }
        }
        for p in &self.players {
            if p.team == team {
                push(
                    p.hq_x,
                    p.hq_z,
                    crate::HQ_VISION_M,
                    SightSource::Headquarters,
                    true,
                );
            }
        }
        for b in &self.buildings {
            if b.team == team && b.hp > 0.0 {
                push(
                    b.x,
                    b.z,
                    crate::m35::building_vision_m(b.kind),
                    SightSource::Building,
                    true,
                );
            }
        }
        for p in &self.points {
            if p.owner_team == Some(team) {
                push(
                    p.x,
                    p.z,
                    crate::m35::POINT_VISION_M,
                    SightSource::Point,
                    true,
                );
            }
        }
        for d in &self.field_defenses {
            if d.team == team
                && !d.destroyed
                && d.build_progress >= 0.999
                && let Some(r) = crate::m69::defense_vision_m(d)
            {
                push(d.x, d.z, r, SightSource::Defense, true);
            }
        }
        for r in &self.recon_reveals {
            if r.team == team {
                push(r.x, r.z, r.radius, SightSource::Recon, false);
            }
        }
        for l in &self.fow_lingers {
            if l.team == team {
                push(l.x, l.z, l.radius, SightSource::Linger, true);
            }
        }
        for b in &self.radio_beacons {
            if b.team == team && b.is_built() {
                push(
                    b.x,
                    b.z,
                    crate::retail_mechanics::RADIO_BEACON_SIGHT_RADIUS_M,
                    SightSource::RadioBeacon,
                    true,
                );
            }
        }
        for a in &self.active_aircraft {
            if a.team == team {
                let ahead = crate::SMOKE_PLANE_SIGHT_AHEAD_M;
                push(
                    a.x + a.yaw.sin() * ahead,
                    a.z + a.yaw.cos() * ahead,
                    a.sight_radius_m,
                    SightSource::Aircraft,
                    false,
                );
            }
        }
        for f in &self.tripwire_flares {
            if f.team == team && f.burning_secs.is_some_and(|left| left > 0.0) {
                push(
                    f.x,
                    f.z,
                    crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M,
                    SightSource::Flare,
                    false,
                );
            }
        }
        out
    }

    // -----------------------------------------------------------------------------------
    // BUG-101
    // -----------------------------------------------------------------------------------

    /// `squad_id`'s experience on its current tier (the unit card's gold bar).
    pub fn squad_vet_progress(&self, squad_id: SquadId) -> Option<VetProgress> {
        let sq = self.squads.get(&squad_id)?;
        let max_vet = sq.max_veterancy();
        let level = sq.vet_level.min(max_vet);
        let start = vet_threshold(sq, level);
        let is_max = level >= max_vet;
        let end = if is_max {
            start
        } else {
            vet_threshold(sq, level + 1)
        };
        let fraction = if is_max {
            1.0
        } else {
            ((sq.vet_xp - start) / (end - start).max(1.0)).clamp(0.0, 1.0)
        };
        Some(VetProgress {
            cur_xp: sq.vet_xp,
            tier_start_xp: start,
            tier_end_xp: end,
            fraction_0_to_1: fraction,
            vet_level: level,
            max_vet,
            is_max_vet: is_max,
        })
    }

    // -----------------------------------------------------------------------------------
    // BUG-103
    // -----------------------------------------------------------------------------------

    /// Friendly-fire bands of grenade `grenade_id` (an air strike's round), taken off the
    /// table as it goes off.
    pub(crate) fn m55_take_grenade_ff(&mut self, grenade_id: u32) -> Option<FriendlyFireBands> {
        self.m55.grenade_ff.remove(&grenade_id)
    }

    // -----------------------------------------------------------------------------------
    // BUG-104
    // -----------------------------------------------------------------------------------

    /// Half extents of the rect every unit stays inside once it is on the map.
    pub fn playable_half_extents(&self) -> (f32, f32) {
        (
            (self.playable_width * 0.5 - BORDER_INSET_M).max(1.0),
            (self.playable_height * 0.5 - BORDER_INSET_M).max(1.0),
        )
    }

    /// The one-way border: a squad on the map stays on it, and one still outside (a walk-on
    /// call-in) may only come closer. Each axis may never end the tick further out than the
    /// rect or than where the squad began it.
    pub(crate) fn m55_enforce_border(&mut self) {
        let (hw, hh) = self.playable_half_extents();
        let start = std::mem::take(&mut self.m55.tick_start);
        for (id, x0, z0) in start {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if sq.boarded_in.is_some() {
                continue;
            }
            let ax = hw.max(x0.abs());
            let az = hh.max(z0.abs());
            if sq.x.is_finite() && sq.x.abs() > ax {
                sq.x = sq.x.clamp(-ax, ax);
            }
            if sq.z.is_finite() && sq.z.abs() > az {
                sq.z = sq.z.clamp(-az, az);
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // BUG-105
    // -----------------------------------------------------------------------------------

    /// Whether `player_id` lets its infantry vault walls on their own (off by default).
    pub fn auto_vault(&self, player_id: PlayerId) -> bool {
        self.m55
            .auto_vault
            .get(&player_id)
            .copied()
            .unwrap_or(false)
    }

    /// [`crate::SimCommand::SetAutoVault`].
    pub fn set_auto_vault(&mut self, player_id: PlayerId, enabled: bool) {
        if enabled {
            self.m55.auto_vault.insert(player_id, true);
        } else {
            self.m55.auto_vault.remove(&player_id);
        }
        self.m60_sync_hops(player_id);
    }

    /// `squad_id`'s vault in progress.
    pub fn squad_vault_state(&self, squad_id: SquadId) -> Option<VaultState> {
        let (from, to, progress) = self.m21_vault(squad_id)?;
        Some(VaultState { from, to, progress })
    }

    /// How far soldier `model` of a squad that goes over a wall is with climbing it: 0 as he
    /// takes off [`CLIMB_REACH_M`] before it, a half on top, 1 when he is as far past it.
    /// 0 for a man who is at no wall, `None` when his squad goes over none.
    ///
    /// Milestone 85 (BUG-561): his own place says so. Retail sends a squad over in pairs, at
    /// 0, 0.5 and 0.75 s (`squad_vault_ext/timing_list`); ours played that by the clock, and
    /// men climbed thin air metres from the wall. In a marching wedge the pairs come to the
    /// wall about half a second apart by themselves.
    pub fn model_vault_progress(&self, squad_id: SquadId, model: usize) -> Option<f32> {
        if !self.m60.vault_pass.contains_key(&squad_id) && !self.is_vaulting(squad_id) {
            return None;
        }
        let sq = self.squads.get(&squad_id)?;
        let place = sq.slot_offsets.iter().take(sq.models as usize).nth(model);
        let (Some(o), Some(step)) = (place, sq.gait.steps.get(model)) else {
            return Some(0.0);
        };
        let len = step.0.hypot(step.1);
        if len < 0.05 {
            return Some(0.0);
        }
        let (x, z) = (sq.x + o.0, sq.z + o.1);
        let reach = (step.0 / len * CLIMB_REACH_M, step.1 / len * CLIMB_REACH_M);
        let (back, ahead) = ((x - reach.0, z - reach.1), (x + reach.0, z + reach.1));
        let map_wall = self
            .nav
            .vaultable_wall_crossed(back, ahead)
            .map(|(_, hit)| (hit.0 - back.0).hypot(hit.1 - back.1) / (2.0 * CLIMB_REACH_M));
        let bags = || {
            let walls = self.walls();
            let crossed = walls.iter().filter_map(|w| w.crossing(back, ahead));
            crossed.min_by(f32::total_cmp)
        };
        Some(
            map_wall
                .or_else(bags)
                .map_or(0.0, |k| (1.0 - k).clamp(0.0, 1.0)),
        )
    }

    /// Whether `squad_id` is going over a wall right now.
    pub fn is_vaulting(&self, squad_id: SquadId) -> bool {
        self.m21_vault(squad_id).is_some()
    }

    fn walls(&self) -> Vec<Wall> {
        self.field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::Sandbags && !d.destroyed && d.build_progress >= 0.999
            })
            .map(|d| Wall {
                id: d.id,
                x: d.x,
                z: d.z,
                t: crate::protocol::defense_axis(d.yaw),
                n: crate::protocol::defense_normal(d.yaw),
                half_len: self.sandbag_half_len(d.id),
                half_depth: self.sandbag_half_depth(d.id),
            })
            .collect()
    }

    pub(crate) fn squad_can_vault(sq: &Squad) -> bool {
        sq.models > 0
            && sq.role.is_infantry()
            && !sq.role.is_team_weapon()
            && !matches!(
                sq.role,
                SquadRole::Mortar | SquadRole::MachineGun | SquadRole::AtGun
            )
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
    }

    /// [`crate::SimCommand::VaultBarrier`]: walk up to the wall nearest `(x, z)` on the
    /// squad's side and vault it, auto-vault or not.
    pub fn order_vault_barrier(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id
            || !Self::squad_can_vault(sq)
            || sq.retreating
            || self.is_vaulting(squad_id)
        {
            return false;
        }
        let (sx, sz, agent) = (sq.x, sq.z, sq.nav_agent());
        let Some(wall) = self
            .walls()
            .into_iter()
            .filter(|w| {
                let (a, s) = w.local(x, z);
                a.abs() <= w.half_len + VAULT_BARRIER_PICK_M
                    && s.abs() <= w.half_depth + VAULT_BARRIER_PICK_M
            })
            .min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z)))
        else {
            return false;
        };
        let (_, side) = wall.local(sx, sz);
        let side = if side.abs() < 1e-3 {
            1.0
        } else {
            side.signum()
        };
        let (click_along, _) = wall.local(x, z);
        let a = click_along.clamp(-wall.half_len + 0.4, wall.half_len - 0.4);
        let off = wall.half_depth + WALL_CLEARANCE_M;
        let approach = wall.world(a, side * off);
        let land = wall.world(a, -side * off);
        self.release_garrison_for_order(player_id, squad_id);
        self.m55_cancel_for_order(squad_id);
        self.m60.hop_trails.remove(&squad_id);
        let path = self
            .nav
            .find_path_for(sx, sz, approach.0, approach.1, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = crate::OrderKind::None;
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.waypoints = if path.is_empty() {
                vec![approach]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        self.m55
            .pending_vaults
            .insert(squad_id, PendingVault { approach, land });
        true
    }

    fn m55_step_pending_vaults(&mut self) {
        let ids: Vec<(SquadId, PendingVault)> = self
            .m55
            .pending_vaults
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (id, v) in ids {
            let Some(sq) = self.squads.get(&id) else {
                self.m55.pending_vaults.remove(&id);
                continue;
            };
            if sq.retreating || sq.models == 0 {
                self.m55.pending_vaults.remove(&id);
                continue;
            }
            let left = dist_sq(sq.x, sq.z, v.approach.0, v.approach.1).sqrt();
            let near = left <= 1.2;
            let idle = sq.waypoints.is_empty() && sq.target_pos.is_none();
            if left <= crate::m60::CLIMB_LOOK_M {
                // Its point man comes to the wall before its middle does (BUG-561).
                let pass = crate::m60::VAULT_PASS_TICKS;
                self.m60.vault_pass.insert(id, pass);
            }
            if !near && !idle {
                continue;
            }
            self.m55.pending_vaults.remove(&id);
            if dist_sq(sq.x, sq.z, v.approach.0, v.approach.1) > 3.0 * 3.0 {
                // Never got there (blocked): give up quietly.
                continue;
            }
            let from = (sq.x, sq.z);
            // BUG-452 (M79): an ordered vault into barbed wire is refused.
            if self.m79_vault_lands_in_wire(from, v.land) {
                continue;
            }
            self.m21_begin_vault(id, from, v.land, Vec::new());
        }
    }

    /// Moving infantry about to cross a sandbag wall either vaults it (the owner's
    /// auto-vault is on) or steps round its nearer end (off): never hops it by accident.
    fn m55_step_wall_crossings(&mut self) {
        let walls = self.walls();
        if walls.is_empty() {
            self.m55.detours.clear();
            return;
        }
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let movers: Vec<(SquadId, PlayerId, (f32, f32), (f32, f32))> = self
            .squads
            .values()
            .filter(|s| Self::squad_can_vault(s) && !self.m55.pending_vaults.contains_key(&s.id))
            .filter_map(|s| s.target_pos.map(|t| (s.id, s.owner, (s.x, s.z), t)))
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        // Milestone 62 (BUG-184): the nav grid with every sandbag wall added as a wall
        // piece, built the first time a squad needs a way round one this tick.
        let mut walled_grid: Option<crate::pathing::NavGrid> = None;
        for (id, owner, p, t) in movers {
            if self.is_vaulting(id) {
                seen.insert(id);
                continue;
            }
            let (dx, dz) = (t.0 - p.0, t.1 - p.1);
            let d = (dx * dx + dz * dz).sqrt();
            if d < 0.05 {
                continue;
            }
            if self.auto_vault(owner)
                && let Some(sq) = self.squads.get(&id)
                && crate::m85_gait::way_ahead(sq, crate::m60::CLIMB_LOOK_M)
                    .windows(2)
                    .any(|l| walls.iter().any(|w| w.crossing(l[0], l[1]).is_some()))
            {
                self.m60.vault_pass.insert(id, crate::m60::VAULT_PASS_TICKS);
            }
            // A squad on its retreat makes no hop (but BUG-613's): it runs on over the bags.
            let runs = self.squads.get(&id).is_some_and(|s| s.retreating)
                && !self.m60.hops_home.contains(&id);
            if runs && self.auto_vault(owner) {
                continue;
            }
            let look = d.min(VAULT_LOOKAHEAD_M);
            let ahead = (p.0 + dx / d * look, p.1 + dz / d * look);
            let near = walls
                .iter()
                .filter(|w| w.crossing(p, ahead).is_some())
                .min_by(|a, b| dist_sq(a.x, a.z, p.0, p.1).total_cmp(&dist_sq(b.x, b.z, p.0, p.1)))
                .copied();
            let Some(wall) = near else {
                // Milestone 71 (BUG-313): a wall further down the route is planned round
                // now, once a second. Squads used to find it an arm's length away: on
                // Langres Grenadiers crawled 8 s through wire to the sandbags behind it and
                // crawled back out the same way.
                if (self.tick + u64::from(id)).is_multiple_of(u64::from(crate::SIM_TICK_HZ))
                    && !self.auto_vault(owner)
                {
                    let route = self
                        .squads
                        .get(&id)
                        .map(|s| s.waypoints.clone())
                        .unwrap_or_default();
                    let (mut from, mut gone) = (p, 0.0);
                    let hit = route.iter().any(|&to| {
                        let (a, len) = (from, dist_sq(from.0, from.1, to.0, to.1).sqrt());
                        let left = WALL_ROUTE_LOOK_M - gone;
                        (from, gone) = (to, gone + len);
                        let end = if len > left {
                            (
                                a.0 + (to.0 - a.0) * left / len,
                                a.1 + (to.1 - a.1) * left / len,
                            )
                        } else {
                            to
                        };
                        left > 0.0 && walls.iter().any(|w| w.crossing(a, end).is_some())
                    });
                    if hit && let Some(&goal) = route.last() {
                        let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
                        if let Some(path) = clean_way(grid, &walls, p, goal)
                            && let Some(sq) = self.squads.get_mut(&id)
                        {
                            sq.target_pos = path.first().copied();
                            sq.waypoints = path;
                        }
                    }
                }
                continue;
            };
            seen.insert(id);
            let (along, side) = wall.local(p.0, p.1);
            let side = side.signum();
            let off = wall.half_depth + WALL_CLEARANCE_M;
            let a = along.clamp(-wall.half_len + 0.2, wall.half_len - 0.2);
            let land = wall
                .crossing(p, ahead)
                .map(|k| (p.0 + (ahead.0 - p.0) * k, p.1 + (ahead.1 - p.1) * k))
                .and_then(|hit| self.m60_lands_ahead((p, t), hit, wall.t, off))
                .unwrap_or_else(|| wall.world(a, -side * off));
            let mut wps = self
                .squads
                .get(&id)
                .map(|s| s.waypoints.clone())
                .unwrap_or_default();
            if wps.is_empty() {
                wps.push(t);
            }
            let goal = wps.last().copied().unwrap_or(t);
            // BUG-452 (M79): never vault into barbed wire laid behind the bags. BUG-621: nor
            // where it only hops to and fro, nor while it is to walk round, if that gets it
            // where it is going.
            let hops = self.auto_vault(owner) && !self.m79_vault_lands_in_wire(p, land);
            let walks = hops && self.m60.vault_ban.contains_key(&id) && {
                let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
                clean_way(grid, &walls, p, goal)
                    .and_then(|way| way.last().copied())
                    .is_some_and(|end| dist_sq(end.0, end.1, goal.0, goal.1) <= 1.0)
            };
            if hops && !walks && !self.m60_hops_in_circles(id, p, goal) {
                // Milestone 85 (BUG-621): a point of its way that lies between two walls that
                // overlap is behind it once it has landed beyond both. It came back for the
                // point over the one, and set out again over the other.
                let back = (land.0 - t.0) * (t.0 - p.0) + (land.1 - t.1) * (t.1 - p.1) > 0.0
                    && walls.iter().any(|w| w.crossing(land, t).is_some());
                if back
                    && let Some(&next) = wps.get(1)
                    && self
                        .nav
                        .leg_clear_for(land, next, crate::NavAgent::InfantryVaulting)
                {
                    wps.remove(0);
                }
                self.m55.detours.remove(&id);
                self.m21_begin_vault(id, p, land, wps);
                continue;
            }
            if self.m55.detours.get(&id) == Some(&wall.id) {
                continue;
            }
            // Milestone 62 (BUG-184): plan the rest of the walk round every sandbag wall at
            // once. Stepping round one piece's end and then resuming the old route sent a
            // squad at a row of pieces (three bags round a victory point on Red Ball
            // Express) round the first end, back across the next piece, round that one's
            // end and back again, for as long as the order stood.
            let grid = walled_grid.get_or_insert_with(|| walled(&self.nav, &walls));
            if let Some(path) = clean_way(grid, &walls, p, goal) {
                if let Some(sq) = self.squads.get_mut(&id) {
                    sq.target_pos = path.first().copied();
                    sq.waypoints = path;
                }
                self.m55.detours.insert(id, wall.id);
                continue;
            }
            // No clean way round (the goal is fenced in): step round the nearer end, out to
            // the corner on this side, then past it on the far side, then on with the route.
            let end = if along >= 0.0 { 1.0 } else { -1.0 };
            let corner_along = end * (wall.half_len + WALL_CLEARANCE_M);
            let near_corner = wall.world(corner_along, side * off);
            let far_corner = wall.world(corner_along, -side * off);
            if let Some(sq) = self.squads.get_mut(&id) {
                let mut wps = vec![near_corner, far_corner];
                if sq.waypoints.is_empty() {
                    wps.push(t);
                } else {
                    wps.extend(sq.waypoints.iter().copied());
                }
                sq.waypoints = wps;
                sq.target_pos = Some(near_corner);
            }
            self.m55.detours.insert(id, wall.id);
        }
        self.m55.detours.retain(|id, _| seen.contains(id));
        // A detour stays noted while its squad still walks round that wall.
        let walking: Vec<SquadId> = self.m55.detours.keys().copied().collect();
        for id in walking {
            if self.squads.get(&id).is_none_or(|s| s.target_pos.is_none()) {
                self.m55.detours.remove(&id);
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // BUG-106
    // -----------------------------------------------------------------------------------

    /// Whether field defense `defense_id` may be shot at on purpose by `team`: a standing
    /// neutral buildable (sandbags, wire, tank traps, a slit trench) of any side, or any
    /// other enemy defense but a mine, while the team sees it.
    pub fn field_defense_attackable_by(&self, team: TeamId, defense_id: u32) -> bool {
        self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && !d.destroyed
                && !d.kind.is_mine()
                && (d.team != team
                    || matches!(
                        d.kind,
                        FieldDefenseKind::Sandbags
                            | FieldDefenseKind::BarbedWire
                            | FieldDefenseKind::TankTrap
                            | FieldDefenseKind::SlitTrench
                    ))
                && self.is_point_visible_to_team(team, d.x, d.z)
        })
    }

    /// The defense `squad_id` was ordered to destroy.
    pub fn squad_field_defense_target(&self, squad_id: SquadId) -> Option<u32> {
        self.m55.defense_attacks.get(&squad_id).copied()
    }

    fn defense_attack_range(sq: &Squad) -> f32 {
        sq.weapon.range_far.max(6.0)
    }

    /// [`crate::SimCommand::AttackFieldDefense`]: walk into range of the defense and shoot
    /// it until it breaks. Returns whether the order was taken.
    pub fn order_attack_field_defense(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
    ) -> bool {
        let Some((sx, sz, team, agent, range)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.models > 0
                    && !s.retreating
                    && s.weapon_online()
                    && s.weapon.damage > 0.0
                    && s.boarded_in.is_none()
            })
            .map(|s| {
                (
                    s.x,
                    s.z,
                    s.team,
                    s.nav_agent(),
                    Self::defense_attack_range(s),
                )
            })
        else {
            return false;
        };
        if !self.field_defense_attackable_by(team, defense_id) {
            return false;
        }
        let Some((dx, dz)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id)
            .map(|d| (d.x, d.z))
        else {
            return false;
        };
        self.release_garrison_for_order(player_id, squad_id);
        self.m55_cancel_for_order(squad_id);
        self.m23_cancel_for_order(squad_id);
        // A rack in mid-salvo stops: its plan went with that.
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.pending_barrage = None;
            sq.active_barrage = None;
            sq.pending_creep_end = None;
        }
        let in_range = dist_sq(sx, sz, dx, dz) <= range * range;
        let path = if in_range {
            Vec::new()
        } else {
            self.nav.find_path_for(sx, sz, dx, dz, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = crate::OrderKind::None;
            sq.capturing_point = None;
            sq.focus_target = None;
            sq.focus_building = None;
            if in_range {
                sq.waypoints.clear();
                sq.target_pos = None;
            } else {
                sq.waypoints = if path.is_empty() {
                    vec![(dx, dz)]
                } else {
                    path
                };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
        self.m55.defense_attacks.insert(squad_id, defense_id);
        true
    }

    fn m55_step_defense_attacks(&mut self) {
        for cd in self.m55.defense_attack_cd.values_mut() {
            *cd = (*cd - SIM_DT).max(0.0);
        }
        let orders: Vec<(SquadId, u32)> = self
            .m55
            .defense_attacks
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (sid, did) in orders {
            let Some(sq) = self.squads.get(&sid) else {
                self.m55.defense_attacks.remove(&sid);
                continue;
            };
            let (team, sx, sz, range, agent) = (
                sq.team,
                sq.x,
                sq.z,
                Self::defense_attack_range(sq),
                sq.nav_agent(),
            );
            let able =
                sq.models > 0 && !sq.retreating && sq.weapon_online() && sq.boarded_in.is_none();
            let target = self
                .field_defenses
                .iter()
                .find(|d| d.id == did && !d.destroyed)
                .map(|d| (d.x, d.z));
            let Some((dx, dz)) = target.filter(|_| able) else {
                self.m55.defense_attacks.remove(&sid);
                self.m55.defense_attack_cd.remove(&sid);
                continue;
            };
            let d2 = dist_sq(sx, sz, dx, dz);
            if d2 > range * range {
                let idle = sq.waypoints.is_empty() && sq.target_pos.is_none();
                if idle {
                    let path = self.nav.find_path_for(sx, sz, dx, dz, agent);
                    if let Some(sq) = self.squads.get_mut(&sid) {
                        sq.waypoints = if path.is_empty() {
                            vec![(dx, dz)]
                        } else {
                            path
                        };
                        sq.target_pos = sq.waypoints.first().copied();
                    }
                }
                continue;
            }
            let ready = self.m55.defense_attack_cd.get(&sid).copied().unwrap_or(0.0) <= 0.0;
            let Some(sq) = self.squads.get_mut(&sid) else {
                continue;
            };
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
            sq.turret_yaw = (dx - sx).atan2(dz - sz);
            if !ready {
                continue;
            }
            let gunner = sq.clone();
            let w = &gunner.weapon;
            let dist = d2.sqrt();
            let Some(target) = self.defense_target(did) else {
                continue;
            };
            if w.is_mortar {
                self.lob_shell_at(&gunner, sid, target.x, target.z);
                let cycle = self.squads.get(&sid).map_or(2.5, |s| s.shot_cooldown);
                self.m55.defense_attack_cd.insert(sid, cycle);
                continue;
            }
            // The same volley a squad puts into an enemy structure (`step_combat`).
            let volley = self.structure_volley(&gunner, false, &target, dist);
            self.structure_shot_fired(sid, None, dist);
            let cycle = self.squads.get(&sid).map_or(0.5, |s| s.shot_cooldown);
            self.m55.defense_attack_cd.insert(sid, cycle);
            self.last_shots.push(ShotEvent {
                from: (sx, sz),
                to: (dx, dz),
                team,
                is_cannon: w.is_cannon,
                hit: volley.hit,
                penetrated: volley.penetrated,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::m36::shot_stem(w),
            });
            if volley.damage > 0.0 {
                self.damage_field_defense(did, volley.damage);
                let broken = self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == did && d.destroyed);
                if broken {
                    self.push_ticker(dx, dz, "DEFENSE DESTROYED", TickerKind::Critical);
                    self.m55.defense_attacks.remove(&sid);
                    self.m55.defense_attack_cd.remove(&sid);
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // BUG-108
    // -----------------------------------------------------------------------------------

    /// `(min_range, max_range)` of `squad_id`'s barrage `ability_stem` (its main barrage
    /// when `None`): the retail barrage weapon's `range.min` and the ability's reach, for the
    /// client's inner and outer rings. `None` when the squad has no such barrage. Off-map
    /// kit calls (fired from beyond the map) have no minimum.
    pub fn unit_barrage_range_bounds(
        &self,
        squad_id: SquadId,
        ability_stem: Option<&str>,
    ) -> Option<(f32, f32)> {
        let sq = self.squads.get(&squad_id)?;
        if let Some(stem) = ability_stem
            && let Some(min) = rifle_grenade_min_range(stem)
        {
            let max = self
                .squad_kit(sq)
                .and_then(|k| k.ability(stem))
                .map_or(crate::RIFLE_GRENADE_RANGE, |a| {
                    self.effective_ability(sq, a).range_max
                });
            return Some((min, max));
        }
        if let Some(kit) = self.squad_kit(sq) {
            let a = match ability_stem {
                Some(stem) => kit.ability(stem),
                None => kit.abilities.iter().find(|a| is_main_barrage(a)),
            };
            if let Some(a) = a.map(|a| self.effective_ability(sq, a)) {
                let max = if a.range_max > 0.0 {
                    a.range_max
                } else {
                    crate::barrage_spec(sq.origin_faction, sq).map_or(0.0, |s| s.range)
                };
                let min = if self.kit_ability_is_offmap(&a.stem) {
                    0.0
                } else {
                    a.range_min
                };
                return (max > 0.0 || min > 0.0).then_some((min, max));
            }
            if ability_stem.is_some() {
                return None;
            }
        }
        if ability_stem.is_some_and(|s| s.contains("rifle_grenade"))
            || (ability_stem.is_none() && legacy_rifle_grenadier(sq))
                && crate::barrage_spec(sq.origin_faction, sq).is_none()
        {
            return Some((crate::RIFLE_GRENADE_MIN_RANGE, crate::RIFLE_GRENADE_RANGE));
        }
        let spec = crate::barrage_spec(sq.origin_faction, sq)?;
        Some((legacy_barrage_min_range(sq.role), spec.range))
    }

    fn kit_ability_is_offmap(&self, stem: &str) -> bool {
        self.stats
            .retail_kit_barrages
            .get(stem)
            .is_some_and(crate::m48::is_offmap_kit_barrage)
    }

    /// Refuse a barrage at `(x, z)` inside `squad_id`'s minimum range (ticker "TOO CLOSE").
    /// Returns whether it was refused.
    pub(crate) fn m55_refuse_inside_min_range(
        &mut self,
        squad_id: SquadId,
        ability_stem: Option<&str>,
        x: f32,
        z: f32,
    ) -> bool {
        let Some((min, _)) = self.unit_barrage_range_bounds(squad_id, ability_stem) else {
            return false;
        };
        let Some((sx, sz)) = self.squads.get(&squad_id).map(|s| (s.x, s.z)) else {
            return false;
        };
        if min <= 0.0 || dist_sq(sx, sz, x, z) >= min * min {
            return false;
        }
        self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", TickerKind::Bounce);
        true
    }

    /// A kit ability aimed inside its retail minimum range is refused (barrages, rifle
    /// grenades). Unit-aimed and instant abilities and off-map calls are never refused.
    pub(crate) fn m55_refuse_kit_ability(
        &mut self,
        squad_id: SquadId,
        spec: &RetailAbilitySpec,
        aim: (f32, f32),
    ) -> bool {
        let ground = matches!(
            spec.target_mode,
            AbilityTargetMode::GroundPoint
                | AbilityTargetMode::DirectionalLine
                | AbilityTargetMode::BuildingOrGround
        );
        let barrage = spec.archetype.is_barrage() || spec.archetype == AbilityArchetype::Airburst;
        let rifle = rifle_grenade_min_range(&spec.stem).is_some();
        if !ground || !(barrage || rifle) {
            return false;
        }
        self.m55_refuse_inside_min_range(squad_id, Some(&spec.stem), aim.0, aim.1)
    }

    /// A rifle-grenade throw ([`crate::SimCommand::ThrowGrenade`]) refuses targets inside
    /// its retail `range/min` ([`legacy_rifle_grenade_min_range`]).
    pub(crate) fn m55_refuse_rifle_grenade_throw(
        &mut self,
        squad_id: SquadId,
        grenade_name: &str,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (sx, sz) = (sq.x, sq.z);
        let min = legacy_rifle_grenade_min_range(grenade_name);
        if dist_sq(sx, sz, x, z) >= min * min {
            return false;
        }
        self.push_ticker(x, z, "TOO CLOSE: MINIMUM RANGE", TickerKind::Bounce);
        true
    }
}

/// Inset of the one-way border from the playable edge (m).
pub const BORDER_INSET_M: f32 = 0.5;

/// Retail rifle-grenade `weapon_bag/range/min` by kit ability stem (m): the Grenadiers'
/// `grenadier_kar_98k_rifle_grenade_mp` 15-30. (The AT rifle grenades of Riflemen and
/// Panzerfusiliers author `min` 0.)
pub fn rifle_grenade_min_range(stem: &str) -> Option<f32> {
    match stem {
        "grenadier_rifle_grenade_ability_mp" => Some(crate::RIFLE_GRENADE_MIN_RANGE),
        _ => None,
    }
}

/// Retail `range/min` of a legacy (kit-less) rifle grenade by its name: the Urban Assault
/// M9 of the Rear Echelons fires `rear_echelon_m17_rifle_grenade_commander_mp` (20-35), the
/// Grenadiers `grenadier_kar_98k_rifle_grenade_mp` (15-30).
pub fn legacy_rifle_grenade_min_range(name: &str) -> f32 {
    if name.contains("M9") || name.contains("M17") {
        REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE
    } else {
        crate::RIFLE_GRENADE_MIN_RANGE
    }
}

/// Retail `rear_echelon_m17_rifle_grenade_commander_mp` `range/min` (m).
pub const REAR_ECHELON_RIFLE_GRENADE_MIN_RANGE: f32 = 20.0;

fn legacy_rifle_grenadier(sq: &Squad) -> bool {
    crate::squad_grenade(sq.origin_faction, sq.role)
        .is_some_and(|g| g.payload == GrenadePayload::RifleGrenade)
}

fn is_main_barrage(a: &RetailAbilitySpec) -> bool {
    matches!(
        a.archetype,
        AbilityArchetype::BarrageHe
            | AbilityArchetype::BarrageRocket
            | AbilityArchetype::BarrageDelayedFuse
            | AbilityArchetype::Airburst
            | AbilityArchetype::BarrageCreeping
    )
}

/// Minimum range of a squad's legacy (kit-less) barrage (m): retail 82 mm / 81 mm mortars
/// 25, BM-13 rockets 50, the 120 mm mortar 25, ZiS-3 HE 15, howitzers 35.
pub fn legacy_barrage_min_range(role: SquadRole) -> f32 {
    match role {
        SquadRole::Mortar => 25.0,
        SquadRole::RocketArtillery => 50.0,
        SquadRole::AtGun => 15.0,
        _ => 0.0,
    }
}

fn shot_ordnance_class(s: &ShotEvent) -> Option<OrdnanceClass> {
    classify_weapon_stem(s.weapon_stem.as_str()).or(Some(if s.is_cannon {
        OrdnanceClass::CannonShell
    } else {
        OrdnanceClass::SmallArms
    }))
}
