//! The tactical micro lab: short, deterministic skirmishes that start in the middle of a match.
//!
//! A full match spends most of its thirty minutes on the infantry opening, so it is a slow
//! and noisy way to judge how the AI drives a tank. A [`LabScenario`] puts both armies on the
//! field at once, with their bases, tech, banks and match clock where the [`LabStage`] says
//! they would be, lets the real AI play both sides for two to five minutes, and measures how
//! side 0 (the *subject*) handled it.
//!
//! - [`catalog`] holds the stage presets: early game (infantry, machine guns, houses, light
//!   vehicles), mid game (light armor, first medium tanks, tank destroyers held in reserve,
//!   damaged tanks, the British build), late game (heavy armor, artillery, a last push for
//!   the victory points).
//!   [`trick_scenarios`] asks after each trick of [`crate::ai_unorthodox`]: smoke before
//!   shells, points held from the smoke, doomed walls, wire, ambushes, stormed emplacements.
//! - [`ReplayCheckpoint`] turns any tick of a saved `.pz2rec` / `.oc2rec` match into a
//!   starting position, and [`run_world`] plays on from any [`SimWorld`].
//! - [`run`] and [`sweep`] return [`LabReport`]s; [`Summary`] pools them over seeds.
//!
//! The lab only watches: [`LabProbe`] reads the world after each step and never writes to it.
//! A share is kept as its two sums ([`Share`]), so pooling runs weighs every shot, tick and
//! tank alike, and a share nothing happened for reads as "none", not as zero.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use poz2_map::{
    CoverGrid, CoverObject, CrushTier, Heightfield, MapPoint, PlacedEntity, ScenarioInfo,
    ScenarioMap,
};
use serde::{Deserialize, Serialize};

use crate::match_play::match_metrics::{ai_with_terrain, BattleCounts, BattleProbe};
use crate::{
    ArmyStatsDb, BuildingKind, BuildingTech, BunkerUpgrade, Faction, FactionTech, FieldDefense,
    FieldDefenseKind, MatchRules, MatchSetup,
    OrderKind, PlacedBuilding, PlayerController, PlayerId, PointKind, Resources, SIM_TICK_HZ,
    SimCommand, SimWorld, Squad, SquadId, SquadRole, TacticalAiController, TeamId, TechUpgrade,
    UnitBlueprintStats, building_max_hp, building_obstacle_radius, dist_sq, is_rear_armor_hit,
};

const HZ: u64 = SIM_TICK_HZ as u64;
/// The team whose play is measured in a [`LabScenario`]: side 0.
pub const SUBJECT: TeamId = 0;

/// A tank under this share of its health needs repairs ...
pub const REPAIR_BELOW: f32 = 0.55;
/// ... and is mended above this.
pub const REPAIRED_ABOVE: f32 = 0.80;
/// Seconds without a shot fired or taken after which a damaged tank has broken contact.
const DISENGAGED_SECS: u64 = 5;
/// A mended tank this near an enemy (m) is back in the fight.
const BACK_IN_FIGHT_M: f32 = 60.0;
/// A tank destroyer with an enemy this near (m) is in the field, not parked at home.
const CONTACT_M: f32 = 70.0;
/// Friendly infantry this near (m) can screen a vehicle.
const SCREEN_REACH_M: f32 = 45.0;
/// Penetration from which a weapon counts as anti-tank.
const AT_PENETRATION: f32 = 60.0;
/// Movement per tick (m) from which a tank is repositioning (0.4 m/s).
const REPOSITION_STEP_M: f32 = 0.05;
/// Universal Carriers bought from this match time on count as wasted.
pub const MIDGAME_SECS: u64 = 6 * 60;
/// Command points that play the last card of every commander.
const LAST_CARD_CP: u32 = 15;
/// Worth of one fuel in manpower, as in the army-value graph ([`Squad::cost_fuel`]).
const FUEL_WORTH: f32 = 2.5;

// ---- scenarios ---------------------------------------------------------------------------

/// The part of a match a scenario stands in: its clock, tech and bases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum LabStage {
    /// Minute 4: the first two buildings, no tank.
    Early,
    /// Minute 11: every building, first armor.
    Mid,
    /// Minute 24: all research, heavy armor and artillery.
    Late,
    /// Wherever a saved match stood.
    Replay,
}

impl LabStage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Early => "early",
            Self::Mid => "mid",
            Self::Late => "late",
            Self::Replay => "replay",
        }
    }

    /// Match time at which a scenario of this stage begins (s).
    pub fn clock_secs(self) -> u64 {
        match self {
            Self::Early => 4 * 60,
            Self::Mid => 11 * 60,
            Self::Late | Self::Replay => 24 * 60,
        }
    }

    /// Command points a player has by then.
    fn command_points(self) -> u32 {
        match self {
            Self::Early => 0,
            Self::Mid => 4,
            Self::Late | Self::Replay => 11,
        }
    }

    /// What is left in the bank: enough to reinforce, repair and throw things, not enough to
    /// drown the fight in new tanks.
    fn bank(self) -> Resources {
        let (manpower, munitions, fuel) = match self {
            Self::Early => (220.0, 45.0, 20.0),
            Self::Mid => (250.0, 110.0, 25.0),
            Self::Late | Self::Replay => (300.0, 200.0, 40.0),
        };
        Resources {
            manpower,
            munitions,
            fuel,
        }
    }
}

/// One squad or vehicle on the field when the clock starts.
///
/// The place is seen from its own army: `back` metres from the middle of the map toward its
/// own headquarters (below zero: past the middle), `side` metres across.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabUnit {
    /// Retail squad blueprint stem (`t_34_76_squad_mp`).
    pub sbps: String,
    pub back: f32,
    pub side: f32,
    /// Share of its full health.
    pub health: f32,
    pub veterancy: u8,
}

impl LabUnit {
    pub fn new(sbps: &str, back: f32, side: f32) -> Self {
        Self {
            sbps: sbps.to_string(),
            back,
            side,
            health: 1.0,
            veterancy: 0,
        }
    }

    #[must_use]
    pub fn hurt(mut self, health: f32) -> Self {
        self.health = health;
        self
    }

    #[must_use]
    pub fn vet(mut self, veterancy: u8) -> Self {
        self.veterancy = veterancy;
        self
    }
}

/// Something an army built before the clock starts, finished. Its place is given like a
/// [`LabUnit`]'s; it looks at the enemy.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LabWork {
    /// A bunker is one with a machine gun.
    pub kind: FieldDefenseKind,
    pub back: f32,
    pub side: f32,
}

/// One army of a scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabSide {
    pub faction: Faction,
    pub units: Vec<LabUnit>,
    #[serde(default)]
    pub works: Vec<LabWork>,
    /// The retail commander it brought, with the points for every card.
    #[serde(default)]
    pub commander: Option<u32>,
    pub bank: Resources,
    /// AI level, 1 to 20.
    pub level: u8,
}

/// A skirmish: two armies in place, and how long they fight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabScenario {
    /// The question it asks (`td_reserve_discipline`); variants share it.
    pub key: String,
    /// The pairing (`su76_v_ostheer`).
    pub variant: String,
    pub stage: LabStage,
    pub about: String,
    /// Length (s).
    pub secs: u32,
    /// Side 0 is the subject.
    pub sides: [LabSide; 2],
    /// Victory-point tickets of the two sides.
    pub tickets: [i32; 2],
    /// The team that holds every victory point; `None` splits the ground down the middle.
    pub vp_holder: Option<TeamId>,
}

/// Why the lab could not set up a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabError {
    UnknownUnit(String),
    /// The unit exists, but there was no population room for it.
    NoRoom(String),
    Replay(String),
}

impl std::fmt::Display for LabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownUnit(s) => write!(f, "no squad blueprint {s}"),
            Self::NoRoom(s) => write!(f, "no population room for {s}"),
            Self::Replay(why) => write!(f, "replay: {why}"),
        }
    }
}

impl std::error::Error for LabError {}

impl LabScenario {
    /// A scenario with the bank, clock and tickets of its stage.
    pub fn new(
        stage: LabStage,
        key: &str,
        variant: &str,
        secs: u32,
        subject: (Faction, Vec<LabUnit>),
        enemy: (Faction, Vec<LabUnit>),
    ) -> Self {
        let side = |(faction, units): (Faction, Vec<LabUnit>)| LabSide {
            faction,
            units,
            works: Vec::new(),
            commander: None,
            bank: stage.bank(),
            level: 20,
        };
        Self {
            key: key.to_string(),
            variant: variant.to_string(),
            stage,
            about: String::new(),
            secs,
            sides: [side(subject), side(enemy)],
            tickets: match stage {
                LabStage::Early => [495; 2],
                LabStage::Mid => [400; 2],
                LabStage::Late | LabStage::Replay => [250; 2],
            },
            vp_holder: None,
        }
    }

    /// `key/variant`.
    pub fn name(&self) -> String {
        format!("{}/{}", self.key, self.variant)
    }

    fn about(mut self, about: &str) -> Self {
        self.about = about.to_string();
        self
    }

    /// Emplacements and wire of the enemy.
    fn dug_in(mut self, works: &[(FieldDefenseKind, f32, f32)]) -> Self {
        let work = |&(kind, back, side): &_| LabWork { kind, back, side };
        self.sides[1].works = works.iter().map(work).collect();
        self
    }

    /// The starting position on the lab's own ground ([`arena`]).
    pub fn open(&self, stats: &ArmyStatsDb, seed: u64) -> Result<SimWorld, LabError> {
        self.open_on(arena(), stats, seed)
    }

    /// The starting position on any map. Units stand on the line between the two headquarters;
    /// one that would stand in a wall or a house takes the nearest free ground.
    pub fn open_on(
        &self,
        map: ScenarioMap,
        stats: &ArmyStatsDb,
        seed: u64,
    ) -> Result<SimWorld, LabError> {
        let setup = MatchSetup {
            seed,
            players: vec![(0, self.sides[0].faction), (1, self.sides[1].faction)],
        };
        let mut world = SimWorld::from_map_with_setup(map, stats.clone(), &setup);
        world.bake_house_nav();
        world.continue_after_victory = true;
        world.set_computer_players([0, 1]);
        world.tick = self.stage.clock_secs() * HZ;
        world.team_vp = self.tickets;
        for pid in 0..2 {
            raise_base(&mut world, pid, self.stage);
            grant_tech(&mut world, pid, self.stage);
        }
        // Only the listed units: not the engineers a match opens with, nor the officers that
        // come with the US Forces posts.
        world.squads.clear();
        for p in &mut world.players {
            p.popcap_used = 0;
            p.squads_produced = 0;
            p.command_points = self.stage.command_points();
        }
        self.deal_out_points(&mut world);
        let mut jitter = Jitter(seed ^ 0x6c61_625f_7365_6564);
        for (pid, side) in (0u8..).zip(&self.sides) {
            for work in &side.works {
                place_work(&mut world, pid, work);
            }
            for unit in &side.units {
                place_unit(&mut world, pid, unit, &mut jitter)?;
            }
            world.players[usize::from(pid)].resources = side.bank.clone();
            if side.commander.is_some() {
                world.set_player_retail_commanders(pid, [side.commander, None, None]);
                world.players[usize::from(pid)].command_points = LAST_CARD_CP;
            }
        }
        Ok(world)
    }

    fn deal_out_points(&self, world: &mut SimWorld) {
        let hq: Vec<(f32, f32)> = world.players.iter().map(|p| (p.hq_x, p.hq_z)).collect();
        for p in &mut world.points {
            let d = |i: usize| (p.x - hq[i].0).phypot(p.z - hq[i].1);
            let nearer = d(1) - d(0);
            p.owner_team = match self.vp_holder {
                Some(team) if p.kind == PointKind::Victory => Some(team),
                _ if nearer > 20.0 => Some(0),
                _ if nearer < -20.0 => Some(1),
                _ => None,
            };
            p.capture_progress = if p.owner_team.is_some() { 1.0 } else { 0.0 };
        }
        world.recompute_supply();
    }
}

/// Small shifts of the starting places, so that two seeds are two fights.
struct Jitter(u64);

impl Jitter {
    /// Between -1 and 1.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

/// The blueprint of a retail squad stem, wherever the stats keep it.
fn blueprint(stats: &ArmyStatsDb, sbps: &str) -> Option<UnitBlueprintStats> {
    stats.retail_unit_blueprint(sbps).cloned().or_else(|| {
        let row = crate::protocol::roster_unit(sbps)?;
        Some(stats.roster_blueprint(row))
    })
}

/// Where `back` and `side` are for player `pid`, and the way toward its headquarters.
fn ground(world: &SimWorld, pid: PlayerId, back: f32, side: f32) -> ((f32, f32), (f32, f32)) {
    let own = &world.players[usize::from(pid)];
    let foe = &world.players[usize::from(1 - pid)];
    let mid = ((own.hq_x + foe.hq_x) / 2.0, (own.hq_z + foe.hq_z) / 2.0);
    let (dx, dz) = (own.hq_x - mid.0, own.hq_z - mid.1);
    let len = dx.phypot(dz).max(1.0);
    let (dx, dz) = (dx / len, dz / len);
    let at = (mid.0 + dx * back - dz * side, mid.1 + dz * back + dx * side);
    (at, (dx, dz))
}

fn place_work(world: &mut SimWorld, pid: PlayerId, work: &LabWork) {
    let ((x, z), (dx, dz)) = ground(world, pid, work.back, work.side);
    let (team, faction) = {
        let p = &world.players[usize::from(pid)];
        (p.team, p.faction)
    };
    let id = world.next_defense_id;
    world.next_defense_id += 1;
    let hp = work.kind.max_hp();
    world.field_defenses.push(FieldDefense {
        id,
        owner: pid,
        team,
        faction,
        kind: work.kind,
        x,
        z,
        yaw: (-dx).patan2(-dz),
        hp,
        max_hp: hp,
        build_progress: 1.0,
        build_time_secs: work.kind.build_secs(),
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: if work.kind == FieldDefenseKind::Bunker {
            BunkerUpgrade::Mg
        } else {
            BunkerUpgrade::None
        },
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
}

fn place_unit(
    world: &mut SimWorld,
    pid: PlayerId,
    unit: &LabUnit,
    jitter: &mut Jitter,
) -> Result<SquadId, LabError> {
    let bp = blueprint(&world.stats, &unit.sbps)
        .ok_or_else(|| LabError::UnknownUnit(unit.sbps.clone()))?;
    let id = world
        .spawn_blueprint(pid, bp)
        .ok_or_else(|| LabError::NoRoom(unit.sbps.clone()))?;
    let own = &world.players[usize::from(pid)];
    let home = (own.hq_x, own.hq_z);
    let back = unit.back + 2.5 * jitter.next();
    let side = unit.side + 2.5 * jitter.next();
    let (want, (dx, dz)) = ground(world, pid, back, side);
    let agent = world.squads[&id].nav_agent();
    let yard = (home.0 - dx * 22.0, home.1 - dz * 22.0);
    let at = if world.nav.is_blocked_world_for(want.0, want.1, agent) {
        world
            .nav
            .nearest_reachable_world(want, yard, agent, 30)
            .unwrap_or(want)
    } else {
        want
    };
    let yaw = (-dx).patan2(-dz);
    let sq = world.squads.get_mut(&id).expect("just spawned");
    (sq.x, sq.z) = at;
    sq.facing_yaw = yaw;
    sq.turret_yaw = yaw;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.vet_level = unit.veterancy.min(sq.max_veterancy());
    let health = unit.health.clamp(0.05, 1.0);
    for hp in &mut sq.model_hps {
        *hp *= health;
    }
    sq.current_model_hp *= health;
    Ok(id)
}

/// The buildings an army has at `stage`, finished.
fn raise_base(world: &mut SimWorld, pid: PlayerId, stage: LabStage) {
    use BuildingKind as B;
    let early = stage == LabStage::Early;
    let (faction, team) = {
        let p = &world.players[usize::from(pid)];
        (p.faction, p.team)
    };
    match faction {
        Faction::UsForces => {
            let posts = [
                BuildingTech::UsfActivatePlatoon,
                BuildingTech::UsfActivateCompany,
                BuildingTech::UsfActivateBattalion,
            ];
            for tech in posts.into_iter().take(if early { 1 } else { 3 }) {
                world.raise_usf_post(pid, tech);
            }
        }
        Faction::British => {
            world.raise_british_post(pid, TechUpgrade::BritishPlatoonPost);
            world.players[usize::from(pid)].unlocked_platoon_post = true;
            if !early {
                world.raise_british_post(pid, TechUpgrade::BritishCompanyPost);
                world.players[usize::from(pid)].unlocked_company_post = true;
            }
        }
        Faction::Soviet | Faction::Wehrmacht | Faction::Okw => {
            let kinds = [B::Barracks, B::SupportDepot, B::MotorPool, B::TankDepot];
            for kind in kinds.into_iter().take(if early { 2 } else { 4 }) {
                // The Oberkommando West has three truck headquarters and no fourth building.
                if faction == Faction::Okw && kind == B::TankDepot {
                    continue;
                }
                let Some((x, z)) = world.base_structure_site(pid, kind) else {
                    continue;
                };
                let hp = building_max_hp(kind);
                let id = world.next_building_id;
                world.next_building_id += 1;
                world.buildings.push(PlacedBuilding {
                    id,
                    owner: pid,
                    team,
                    kind,
                    x,
                    z,
                    yaw: world.base_front(pid),
                    hp,
                    max_hp: hp,
                    fire_cooldown: 0.0,
                    build_progress: 1.0,
                    build_time_secs: 0.0,
                    rally_point: None,
                    production_queue: Vec::new(),
                });
                world
                    .nav
                    .set_obstacle_disc(x, z, building_obstacle_radius(kind), true);
            }
        }
    }
}

/// The research an army has finished at `stage`.
fn grant_tech(world: &mut SimWorld, pid: PlayerId, stage: LabStage) {
    use BuildingTech as T;
    let p = &mut world.players[usize::from(pid)];
    let mut phases = vec![FactionTech::BattlePhase1];
    let mut techs = Vec::new();
    if stage != LabStage::Early {
        p.unlocked_molotov = true;
        p.unlocked_at_grenade = true;
        p.unlocked_weapon_racks = p.faction == Faction::British;
        phases.extend([
            FactionTech::BattlePhase2,
            FactionTech::UsfWeaponRacks,
            FactionTech::UsfGrenades,
        ]);
        techs.extend([
            T::UsfMechanizedPlatoon,
            T::UsfMechanizedCompany,
            T::OkwBattlegroupMechanized,
            T::OkwBattlegroupMedics,
            T::BritishAecRequisition,
            T::BritishMillsBomb,
        ]);
    }
    if stage >= LabStage::Late {
        p.unlocked_medics = true;
        phases.push(FactionTech::BattlePhase3);
        techs.extend([
            T::SovietMobilizeReserves,
            T::OkwPanzerAuthorization,
            T::BritishBolsterSquads,
            T::BritishAnvilSpec,
        ]);
    }
    let army = p.faction;
    p.faction_techs
        .extend(phases.into_iter().filter(|t| t.faction() == army));
    p.building_techs
        .extend(techs.into_iter().filter(|t| t.faction() == army));
}

// ---- the ground --------------------------------------------------------------------------

/// Width and depth of the lab's ground (m).
pub const ARENA_M: (f32, f32) = (320.0, 256.0);

/// The lab's own map, so that a scenario needs no game files: flat ground between two bases
/// 250 m apart, three victory points across the middle, four houses, low walls and hedges.
/// Turned by half a circle it is the same map, so neither side has the better ground.
pub fn arena() -> ScenarioMap {
    const CELLS: (usize, usize) = (160, 128);
    let mut cells = vec![0u8; CELLS.0 * CELLS.1];
    let mut objects = Vec::new();
    let mut placed = Vec::new();
    let mut points = Vec::new();
    // Low walls (heavy cover) and hedges (light): `(x, z, runs along x, level)`.
    let lines: [(f32, f32, bool, u8); 12] = [
        (-10.0, 0.0, false, 2),
        (-24.0, -14.0, false, 1),
        (-24.0, 16.0, false, 2),
        (-38.0, -30.0, false, 1),
        (-38.0, 34.0, false, 1),
        (-12.0, -34.0, true, 2),
        (-8.0, 52.0, false, 2),
        (-14.0, 70.0, false, 1),
        (-10.0, -62.0, false, 2),
        (-30.0, -76.0, false, 1),
        (-52.0, 4.0, false, 1),
        (-60.0, -50.0, true, 1),
    ];
    for (i, (x, z, along_x, level)) in lines.into_iter().enumerate() {
        for (turn, sign) in [1.0f32, -1.0].into_iter().enumerate() {
            let (x, z) = (x * sign, z * sign);
            let (tangent, normal) = if along_x {
                ((1.0, 0.0), (0.0, 1.0))
            } else {
                ((0.0, 1.0), (1.0, 0.0))
            };
            let half_len = 4.5;
            objects.push(CoverObject {
                entity_id: 9000 + (i * 2 + turn) as u32,
                destructible: true,
                x,
                z,
                tangent_x: tangent.0,
                tangent_z: tangent.1,
                normal_x: normal.0,
                normal_z: normal.1,
                half_len,
                half_depth: 0.4,
                level,
                crush_tier: CrushTier::Light,
                hp: 200.0,
                max_hp: 200.0,
                blocks_infantry: false,
                // To the far edge of the cells laid below.
                halo_m: 2.2,
                ..Default::default()
            });
            // The ground that shelters: one cell on both sides along the whole line.
            for step in -2..=2 {
                for lee in [-1.2f32, 1.2] {
                    let along = step as f32 * 2.0;
                    let wx = x + tangent.0 * along + normal.0 * lee;
                    let wz = z + tangent.1 * along + normal.1 * lee;
                    let cx = ((wx / ARENA_M.0 + 0.5) * CELLS.0 as f32) as usize;
                    let cz = ((wz / ARENA_M.1 + 0.5) * CELLS.1 as f32) as usize;
                    let cell = &mut cells[cz.min(CELLS.1 - 1) * CELLS.0 + cx.min(CELLS.0 - 1)];
                    *cell = (*cell).max(level);
                }
            }
        }
    }
    for (i, (x, z)) in [
        (-20.0f32, 40.0f32),
        (20.0, -40.0),
        (-22.0, -56.0),
        (22.0, 56.0),
    ]
    .into_iter()
    .enumerate()
    {
        placed.push(PlacedEntity {
            id: 9100 + i as u32,
            ebp_name: "environment/art_ambient/buildings/eastern_rural/log_wooden_2x2x1_cottage_01"
                .into(),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [x, 0.0, z],
        });
    }
    let mut point = |x: f32, y: f32, owner_id: i32, name: &str| {
        points.push(MapPoint {
            x,
            y,
            owner_id,
            ebp_name: name.into(),
        });
    };
    point(-125.0, 0.0, 0, "starting_position");
    point(125.0, 0.0, 1, "starting_position");
    for z in [-70.0, 0.0, 70.0] {
        point(0.0, z, -1, "victory_point");
    }
    for s in [1.0f32, -1.0] {
        point(-64.0 * s, -78.0 * s, -1, "territory_fuel_point_mp");
        point(-64.0 * s, 78.0 * s, -1, "territory_munition_point_mp");
        point(-58.0 * s, 20.0 * s, -1, "territory_point_mp");
    }
    ScenarioMap {
        vfs_base: "tactical_lab".into(),
        info: ScenarioInfo {
            scenario_name: "Tactical lab".into(),
            max_players: 2,
            playable_width: ARENA_M.0,
            playable_height: ARENA_M.1,
            points,
        },
        heightfield: Heightfield {
            width: 2,
            height: 2,
            cell_size: ARENA_M.0,
            heights: vec![0.0; 4],
            min_height: 0.0,
            max_height: 0.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid {
            width: CELLS.0,
            height: CELLS.1,
            cells,
            objects,
        },
        placed_entities: placed,
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

// ---- the catalog -------------------------------------------------------------------------

/// Every stage preset. The first army of a pairing is the one measured.
pub fn catalog() -> Vec<LabScenario> {
    let mut all = early_scenarios();
    all.extend(mid_scenarios());
    all.extend(late_scenarios());
    all.extend(trick_scenarios());
    all
}

/// The presets of one part of the match.
pub fn stage_scenarios(stage: LabStage) -> Vec<LabScenario> {
    catalog().into_iter().filter(|s| s.stage == stage).collect()
}

/// The presets asking one question ([`LabScenario::key`]).
pub fn scenarios_named(key: &str) -> Vec<LabScenario> {
    catalog().into_iter().filter(|s| s.key == key).collect()
}

fn u(sbps: &str, back: f32, side: f32) -> LabUnit {
    LabUnit::new(sbps, back, side)
}

/// The squads an army brings to every fight.
struct Line {
    faction: Faction,
    engineer: &'static str,
    rifle: &'static str,
    mg: &'static str,
    at_gun: &'static str,
    mortar: &'static str,
    medium: &'static str,
}

fn line(faction: Faction) -> Line {
    let (engineer, rifle, mg, at_gun, mortar, medium) = match faction {
        Faction::Soviet => (
            "combat_engineer_squad_mp",
            "conscript_squad_mp",
            "m1910_maxim_heavy_machine_gun_squad_mp",
            "m1942_zis-3_76mm_at_gun_squad_mp",
            "pm-82_41_mortar_squad_mp",
            "t_34_76_squad_mp",
        ),
        Faction::Wehrmacht => (
            "pioneer_squad_mp",
            "grenadier_squad_mp",
            "mg42_heavy_machine_gun_squad_mp",
            "pak40_75mm_at_gun_squad_mp",
            "mortar_team_81mm_mp",
            "panzer_iv_squad_mp",
        ),
        Faction::UsForces => (
            "rear_echelon_squad_mp",
            "riflemen_squad_mp",
            "m2hb_50cal_hmg_squad_mp",
            "m1_57mm_at_gun_squad_mp",
            "m1_81mm_mortar_squad_mp",
            "m4a3_sherman_squad_mp",
        ),
        Faction::Okw => (
            "assault_pioneer_squad_mp",
            "volksgrenadier_squad_mp",
            "mg34_heavy_machine_gun_squad_mp",
            "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
            "le_ig_18_inf_support_gun_squad_mp",
            "panzer_iv_ausf_j_battle_group_mp",
        ),
        Faction::British => (
            "sapper_squad_mp",
            "tommy_squad_mp",
            "british_machine_gun_squad_mp",
            "brit_6_pounder_at_gun_squad_mp",
            "brit_3_inch_mortar_team_mp",
            "cromwell_mk4_75mm_squad_mp",
        ),
    };
    Line {
        faction,
        engineer,
        rifle,
        mg,
        at_gun,
        mortar,
        medium,
    }
}

impl Line {
    /// `rifles` line squads abreast 34 m short of the middle, engineers behind them.
    fn infantry(&self, rifles: usize) -> Vec<LabUnit> {
        let mut units: Vec<LabUnit> = (0..rifles)
            .map(|i| {
                let across = (i as f32 - (rifles as f32 - 1.0) / 2.0) * 16.0;
                u(self.rifle, 34.0, across)
            })
            .collect();
        units.push(u(self.engineer, 62.0, 6.0));
        units
    }

    /// Infantry with an anti-tank gun behind it.
    fn gun_line(&self, rifles: usize) -> Vec<LabUnit> {
        let mut units = self.infantry(rifles);
        units.push(u(self.at_gun, 50.0, -10.0));
        units
    }
}

fn with(mut units: Vec<LabUnit>, more: Vec<LabUnit>) -> Vec<LabUnit> {
    units.extend(more);
    units
}

fn early_scenarios() -> Vec<LabScenario> {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    let mut out = Vec::new();
    for (variant, a, b) in [
        ("soviet_v_ostheer", Soviet, Wehrmacht),
        ("usf_v_okw", UsForces, Okw),
        ("ukf_v_ostheer", British, Wehrmacht),
    ] {
        let (a, b) = (line(a), line(b));
        out.push(
            LabScenario::new(
                LabStage::Early,
                "early_infantry_fight",
                variant,
                150,
                (a.faction, with(a.infantry(3), vec![u(a.mg, 46.0, -14.0)])),
                (b.faction, with(b.infantry(3), vec![u(b.mg, 46.0, -14.0)])),
            )
            .about("Three line squads and a machine gun each: cover, focus, who holds the middle."),
        );
    }
    for (variant, a, b) in [
        ("soviet_v_ostheer", Soviet, Wehrmacht),
        ("usf_v_ostheer", UsForces, Wehrmacht),
        ("okw_v_ukf", Okw, British),
    ] {
        let (a, b) = (line(a), line(b));
        out.push(
            LabScenario::new(
                LabStage::Early,
                "early_mg_garrison",
                variant,
                180,
                (
                    a.faction,
                    with(a.infantry(4), vec![u(a.mortar, 66.0, -6.0)]),
                ),
                (
                    b.faction,
                    vec![
                        // Beside the two houses of its own half.
                        u(b.mg, 27.0, -40.0),
                        u(b.mg, 29.0, 56.0),
                        u(b.rifle, 24.0, 6.0),
                        u(b.rifle, 30.0, -20.0),
                        u(b.mortar, 60.0, 0.0),
                    ],
                ),
            )
            .about("Four squads and a mortar against two machine guns next to houses: flank and shell, or walk into the arc."),
        );
    }
    let light = [
        (
            "kubel_v_usf",
            Okw,
            vec![u("kubelwagen_squad_mp", 24.0, 14.0)],
            UsForces,
            vec![],
        ),
        (
            "uc_v_222",
            British,
            vec![u("universal_carrier_squad_mp", 24.0, 14.0)],
            Wehrmacht,
            vec![u("scoutcar_sdkfz222_mp", 30.0, 10.0)],
        ),
        (
            "m3a1_v_ostheer",
            Soviet,
            vec![
                u("m3a1_scout_car_squad_mp", 24.0, 14.0),
                u("penal_battalion_mp", 32.0, 26.0),
            ],
            Wehrmacht,
            vec![],
        ),
        (
            "222_v_soviet",
            Wehrmacht,
            vec![u("scoutcar_sdkfz222_mp", 24.0, 14.0)],
            Soviet,
            vec![u("m3a1_scout_car_squad_mp", 30.0, 10.0)],
        ),
    ];
    for (variant, a, more_a, b, more_b) in light {
        let (a, b) = (line(a), line(b));
        out.push(
            LabScenario::new(
                LabStage::Early,
                "early_light_vehicle",
                variant,
                150,
                (a.faction, with(a.infantry(2), more_a)),
                (b.faction, with(b.infantry(3), more_b)),
            )
            .about("A light vehicle among rifles: does it harass and live, or drive into them?"),
        );
    }
    out
}

fn mid_scenarios() -> Vec<LabScenario> {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    use LabStage::Mid;
    let mut out = Vec::new();

    let (ukf, okw, ost, usf, sov) = (
        line(British),
        line(Okw),
        line(Wehrmacht),
        line(UsForces),
        line(Soviet),
    );
    let luchs = || u("panzer_ii_luchs_squad_mp", 26.0, 12.0);
    let aec = || u("aec_armoured_car_squad_mp", 26.0, 12.0);
    out.push(
        LabScenario::new(
            Mid,
            "aec_vs_luchs",
            "ukf_v_okw",
            180,
            (British, with(ukf.infantry(3), vec![aec()])),
            (Okw, with(okw.gun_line(3), vec![luchs()])),
        )
        .about("The AEC is there to kill the Luchs: does it shoot at it, or at Volksgrenadiers?"),
    );
    out.push(
        LabScenario::new(
            Mid,
            "aec_vs_luchs",
            "okw_v_ukf",
            180,
            (Okw, with(okw.gun_line(3), vec![luchs()])),
            (British, with(ukf.infantry(3), vec![aec()])),
        )
        .about("The same fight from the other side: the Luchs should avoid the AEC."),
    );

    for (variant, a, b) in [
        ("t34_76_v_panzer4", &sov, &ost),
        ("m4a3_v_panzer4", &usf, &ost),
        ("cromwell_v_panzer4j", &ukf, &okw),
        ("panzer4_v_t34_76", &ost, &sov),
        ("panzer4j_v_m4a3", &okw, &usf),
    ] {
        out.push(
            LabScenario::new(
                Mid,
                "first_medium_duel",
                variant,
                210,
                (
                    a.faction,
                    with(a.gun_line(3), vec![u(a.medium, 42.0, 10.0)]),
                ),
                (
                    b.faction,
                    with(b.gun_line(3), vec![u(b.medium, 42.0, 10.0)]),
                ),
            )
            .about("Each side's first medium tank with three squads, one anti-tank gun and one repair squad."),
        );
    }

    for (variant, a, td, b) in [
        ("su76_v_panzer4", &sov, "su-76m_mp", &ost),
        ("m10_v_panzer4", &usf, "m10_tank_destroyer_squad_mp", &ost),
        ("m36_v_panzer4j", &usf, "m36_tank_destroyer_squad_mp", &okw),
        ("firefly_v_panzer4", &ukf, "sherman_firefly_squad_mp", &ost),
        ("stug_v_t34_76", &ost, "stug_iii_squad_mp", &sov),
        (
            "jagdpanzer4_v_m4a3",
            &okw,
            "jagdpanzer_tank_destroyer_squad_mp",
            &usf,
        ),
    ] {
        out.push(
            LabScenario::new(
                Mid,
                "td_reserve_discipline",
                variant,
                210,
                (a.faction, with(a.infantry(3), vec![u(td, 48.0, 8.0)])),
                (
                    b.faction,
                    with(b.gun_line(3), vec![u(b.medium, 42.0, 10.0)]),
                ),
            )
            .about("A tank destroyer behind three squads, against infantry, an anti-tank gun and a medium tank: does it wait behind the line for the tank?"),
        );
    }

    for (variant, a, b) in [
        ("t34_76", &sov, &ost),
        ("m4a3", &usf, &okw),
        ("cromwell", &ukf, &ost),
        ("panzer4", &ost, &usf),
        ("panzer4j", &okw, &sov),
    ] {
        out.push(
            LabScenario::new(
                Mid,
                "wounded_tank_escape",
                variant,
                240,
                (
                    a.faction,
                    vec![
                        u(a.medium, 10.0, 0.0).hurt(0.42),
                        u(a.rifle, 30.0, 14.0),
                        u(a.rifle, 32.0, -14.0),
                        u(a.engineer, 80.0, 0.0),
                    ],
                ),
                (
                    b.faction,
                    vec![
                        u(b.medium, 20.0, 0.0),
                        u(b.at_gun, 36.0, 10.0),
                        u(b.rifle, 14.0, 16.0),
                        u(b.rifle, 16.0, -16.0),
                        u(b.engineer, 62.0, 0.0),
                    ],
                ),
            )
            .about("A medium tank at 42% health in front of a tank, a gun and two squads with snares: reverse out, get mended, come back."),
        );
    }

    for (variant, b) in [("v_ostheer", &ost), ("v_okw", &okw)] {
        let mut s = LabScenario::new(
            Mid,
            "ukf_no_midgame_uc",
            variant,
            300,
            (British, ukf.gun_line(3)),
            (
                b.faction,
                with(b.gun_line(3), vec![u(b.medium, 42.0, 10.0)]),
            ),
        )
        .about("Money for a tank, facing one: is a Universal Carrier still on the shopping list?");
        s.sides[0].bank = Resources {
            manpower: 650.0,
            munitions: 120.0,
            fuel: 130.0,
        };
        out.push(s);
    }
    out
}

fn late_scenarios() -> Vec<LabScenario> {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    use LabStage::Late;
    let (ukf, okw, ost, usf, sov) = (
        line(British),
        line(Okw),
        line(Wehrmacht),
        line(UsForces),
        line(Soviet),
    );
    let mut out = Vec::new();
    // The army on the defence, its armor, and the heavy tank it must stop.
    let heavy = [
        (
            "usf_v_king_tiger",
            &usf,
            vec![
                u("m36_tank_destroyer_squad_mp", 52.0, 14.0),
                u("m4a3_sherman_squad_mp", 46.0, -20.0),
            ],
            &okw,
            vec![u("king_tiger_squad_mp", 40.0, 8.0)],
        ),
        (
            "soviet_v_tiger",
            &sov,
            vec![
                u("su-85_mp", 52.0, 14.0),
                u("t_34_76_squad_mp", 46.0, -20.0),
            ],
            &ost,
            vec![u("tiger_squad_mp", 40.0, 8.0)],
        ),
        (
            "ostheer_v_is2",
            &ost,
            vec![
                u("panther_squad_mp", 50.0, 14.0),
                u("stug_iii_squad_mp", 46.0, -20.0),
            ],
            &sov,
            vec![u("is-2_mp", 40.0, 8.0), u("t_34_76_squad_mp", 44.0, -12.0)],
        ),
        (
            "ukf_v_panther",
            &ukf,
            vec![
                u("sherman_firefly_squad_mp", 52.0, 14.0),
                u("cromwell_mk4_75mm_squad_mp", 46.0, -20.0),
            ],
            &okw,
            vec![
                u("panther_ausf_g_squad_mp", 40.0, 8.0),
                u("panzer_iv_ausf_j_battle_group_mp", 44.0, -12.0),
            ],
        ),
    ];
    for (variant, a, armor_a, b, armor_b) in heavy {
        out.push(
            LabScenario::new(
                Late,
                "late_heavy_armor",
                variant,
                240,
                (a.faction, with(a.gun_line(3), armor_a)),
                (b.faction, with(b.gun_line(3), armor_b)),
            )
            .about("Tank destroyer, tank and gun against heavy armor."),
        );
    }
    for (variant, a, rockets_a, b, rockets_b) in [
        (
            "katyusha_v_panzerwerfer",
            &sov,
            "katyusha_bm-13n_squad_mp",
            &ost,
            "panzerwerfer_squad_mp",
        ),
        (
            "stuka_v_calliope",
            &okw,
            "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
            &usf,
            "t34_calliope_squad_mp",
        ),
    ] {
        out.push(
            LabScenario::new(
                Late,
                "late_artillery_duel",
                variant,
                240,
                (
                    a.faction,
                    with(
                        a.gun_line(3),
                        vec![
                            u(rockets_a, 84.0, 14.0),
                            u(a.mortar, 66.0, -16.0),
                            u(a.mg, 40.0, 24.0),
                        ],
                    ),
                ),
                (
                    b.faction,
                    with(
                        b.gun_line(3),
                        vec![
                            u(rockets_b, 84.0, 14.0),
                            u(b.mortar, 66.0, -16.0),
                            u(b.mg, 40.0, 24.0),
                        ],
                    ),
                ),
            )
            .about("Rockets, mortars and team weapons on both sides: shell the guns, dodge the answer."),
        );
    }
    for (variant, a, b) in [
        ("soviet_v_ostheer", &sov, &ost),
        ("ostheer_v_usf", &ost, &usf),
        ("ukf_v_okw", &ukf, &okw),
    ] {
        let mut s = LabScenario::new(
            Late,
            "late_vp_push",
            variant,
            240,
            (
                a.faction,
                with(
                    a.gun_line(4),
                    vec![u(a.medium, 46.0, 10.0), u(a.medium, 46.0, -24.0)],
                ),
            ),
            (
                b.faction,
                with(
                    b.gun_line(3),
                    vec![u(b.medium, 42.0, 10.0), u(b.mg, 26.0, -8.0)],
                ),
            ),
        )
        .about(
            "Forty tickets left and the enemy on every victory point: is a point retaken in time?",
        );
        s.tickets = [40, 250];
        s.vp_holder = Some(1);
        out.push(s);
    }
    out
}

/// One preset for every trick of [`crate::ai_unorthodox`] that units alone can set up. The key
/// names the trick; what the rule is worth there is the preset with and without it.
pub fn trick_scenarios() -> Vec<LabScenario> {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    use FieldDefenseKind as Work;
    use LabStage::{Late, Mid};
    let mut out = Vec::new();
    let pairs = [
        ("soviet_v_ostheer", Soviet, Wehrmacht),
        ("ostheer_v_usf", Wehrmacht, UsForces),
        ("ukf_v_okw", British, Okw),
    ];
    for (variant, a, b) in pairs {
        let (a, b) = (line(a), line(b));
        let mut add = |key: &str, secs, ours: Vec<LabUnit>, theirs: Vec<LabUnit>, about: &str| {
            let s = LabScenario::new(Mid, key, variant, secs, (a.faction, ours), (b.faction, theirs));
            out.push(s.about(about));
        };
        add(
            "mortar_smoke_swap",
            180,
            with(
                a.infantry(3),
                vec![u(a.mortar, 60.0, 0.0), u(a.medium, 46.0, 14.0)],
            ),
            vec![
                u(b.mg, 14.0, 4.0),
                u(b.mg, 22.0, -18.0),
                u(b.at_gun, 28.0, 10.0),
                u(b.rifle, 20.0, 12.0),
                u(b.rifle, 34.0, 26.0),
            ],
            "Squads before machine guns, a tank before a gun: one shell of smoke, then explosives on a blind crew.",
        );
        add(
            "mortar_volley",
            150,
            with(
                a.infantry(2),
                vec![u(a.mortar, 58.0, -8.0), u(a.mortar, 58.0, 10.0)],
            ),
            vec![
                u(b.mg, 20.0, 0.0),
                u(b.at_gun, 28.0, 14.0),
                u(b.rifle, 26.0, -14.0),
                u(b.rifle, 30.0, 24.0),
            ],
            "Crews that stand still under two tubes: the barrage falls with the shell in the air.",
        );
        add(
            "smoke_on_the_point",
            180,
            vec![
                u(a.rifle, 20.0, -6.0),
                u(a.rifle, 24.0, 12.0),
                u(a.engineer, 62.0, 6.0),
                u(a.mortar, 58.0, 0.0),
            ],
            vec![
                u(b.rifle, 4.0, -5.0),
                u(b.rifle, 6.0, 5.0),
                u(b.rifle, 14.0, 18.0),
                u(b.mg, 26.0, 0.0),
            ],
            "Too many enemies for a fight in the open on the middle point: is it held from the smoke?",
        );
        add(
            "doomed_wall",
            180,
            with(
                a.infantry(2),
                vec![u(a.at_gun, 40.0, 4.0), u(a.medium, 52.0, -12.0)],
            ),
            vec![
                u(b.rifle, 11.5, 0.0),
                u(b.rifle, 25.5, -16.0),
                u(b.mg, 30.0, 8.0),
            ],
            "Squads behind the walls of the middle point, and guns that can take the walls down.",
        );
        add(
            "two_gun_volley",
            150,
            vec![
                u(a.at_gun, 24.0, -4.0),
                u(a.at_gun, 44.0, 4.0),
                u(a.rifle, 40.0, 66.0),
                u(a.engineer, 66.0, 0.0),
            ],
            vec![
                u(b.medium, 36.0, 0.0),
                u(b.medium, 48.0, 10.0),
                u(b.rifle, 60.0, -10.0),
                u(b.engineer, 66.0, 6.0),
            ],
            "Two tanks come at two anti-tank guns, one behind the other: do both shoot at once?",
        );
        add(
            "army_in_one_lane",
            240,
            with(
                a.infantry(4),
                vec![
                    u(a.mg, 44.0, 0.0),
                    u(a.medium, 50.0, 8.0),
                    u(a.rifle, 40.0, -52.0),
                    u(a.rifle, 40.0, 52.0),
                ],
            ),
            with(
                b.infantry(4),
                vec![u(b.mg, 40.0, 4.0), u(b.medium, 48.0, 0.0), u(b.mortar, 62.0, -6.0)],
            ),
            "All of the enemy comes down the middle: who takes what lies left and right of him?",
        );
    }
    for (variant, a, b) in pairs {
        let (a, b) = (line(a), line(b));
        let mut s = LabScenario::new(
            Mid,
            "wire_on_the_point",
            variant,
            240,
            (
                a.faction,
                with(
                    a.infantry(3),
                    vec![u(a.engineer, 14.0, 4.0), u(a.engineer, 14.0, -66.0)],
                ),
            ),
            (b.faction, b.infantry(4)),
        );
        s.vp_holder = Some(0);
        out.push(s.about(
            "Engineers on points their side holds, before the enemy is there: walls, doors, wire.",
        ));
    }
    for (variant, a, hidden, b) in [
        ("commandos_v_okw", British, "commando_squad_mp", Okw),
        ("partisans_v_ostheer", Soviet, "partisans_smg_mp", Wehrmacht),
        ("sniper_v_soviet", Wehrmacht, "sniper_squad_mp", Soviet),
    ] {
        let (a, b) = (line(a), line(b));
        let theirs = if hidden.contains("sniper") {
            with(b.infantry(3), vec![u("sniper_team_mp", 40.0, 10.0)])
        } else {
            b.infantry(3)
        };
        let mut s = LabScenario::new(
            Mid,
            "hidden_squads",
            variant,
            150,
            (
                a.faction,
                vec![
                    u(hidden, 11.5, 0.0),
                    u(hidden, 11.5, 62.0),
                    u(a.rifle, 60.0, 0.0),
                    u(a.mortar, 40.0, 4.0),
                    u(a.engineer, 62.0, 6.0),
                ],
            ),
            (b.faction, theirs),
        );
        s.vp_holder = Some(0);
        out.push(s.about(
            "Squads nobody sees behind the walls of the points: how near do they let him come?",
        ));
    }
    for (variant, a, b, nests) in [
        (
            "ostheer_v_bofors",
            Wehrmacht,
            British,
            [(Work::Bofors, 26.0, 0.0), (Work::MortarPit, 46.0, 12.0)],
        ),
        (
            "okw_v_17_pounder",
            Okw,
            British,
            [(Work::SeventeenPounder, 30.0, 0.0), (Work::Bofors, 34.0, 26.0)],
        ),
        (
            "soviet_v_bunkers",
            Soviet,
            Wehrmacht,
            [(Work::Bunker, 24.0, 0.0), (Work::Bunker, 28.0, -26.0)],
        ),
    ] {
        let (a, b) = (line(a), line(b));
        out.push(
            LabScenario::new(
                Late,
                "nest_storm",
                variant,
                240,
                (
                    a.faction,
                    with(
                        a.gun_line(3),
                        vec![
                            u(a.engineer, 46.0, 14.0),
                            u(a.mortar, 62.0, 0.0),
                            u(a.mortar, 62.0, -14.0),
                        ],
                    ),
                ),
                (b.faction, b.infantry(2)),
            )
            .dug_in(&nests)
            .about("Emplacements in the way: smoke, then guns, satchels and flames while they are blind."),
        );
    }
    for (variant, a) in [("ostheer_v_soviet", Wehrmacht), ("okw_v_soviet", Okw)] {
        let (a, b) = (line(a), line(Soviet));
        let mut s = LabScenario::new(
            Late,
            "overwatch_eyes",
            variant,
            180,
            (
                a.faction,
                with(
                    a.infantry(3),
                    vec![
                        u(a.medium, 34.0, -6.0),
                        u(a.medium, 36.0, 10.0),
                        u(a.mortar, 58.0, 0.0),
                    ],
                ),
            ),
            (b.faction, with(b.infantry(4), vec![u(b.mg, 40.0, 6.0)])),
        );
        s.sides[1].commander = Some(DEFENSIVE_TACTICS);
        s.sides[1].bank.munitions = 600.0;
        out.push(s.about(
            "Anti-Tank Overwatch over two tanks: how long do the squads that spot for it live?",
        ));
    }
    out
}

/// The Soviet commander with Anti-Tank Overwatch.
const DEFENSIVE_TACTICS: u32 = 7546;

// ---- what is measured --------------------------------------------------------------------

/// A share or an average, kept as its two sums so that runs can be pooled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub part: f64,
    pub whole: f64,
}

impl Share {
    /// `None` when there was nothing to take a share of.
    pub fn value(self) -> Option<f64> {
        if self.whole > 0.0 {
            Some(self.part / self.whole)
        } else {
            None
        }
    }

    fn add(&mut self, part: f64, whole: f64) {
        self.part += part;
        self.whole += whole;
    }

    fn count(&mut self, yes: bool) {
        self.add(f64::from(u8::from(yes)), 1.0);
    }

    fn pool(&mut self, o: Share) {
        self.add(o.part, o.whole);
    }
}

/// How the subject handled its vehicles in one run, or in several pooled ones.
///
/// "Armor" is every combat vehicle the subject started with, light ones too; rocket
/// artillery, ambulances and supply trucks do not count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ArmoredMicroReport {
    /// Armor still the subject's, and crewed, at the end.
    pub armor_survival_rate: Share,
    /// Seconds a vehicle lived; one that survives counts the whole run.
    pub mean_armor_lifespan_secs: Share,
    /// Main-gun shots of tank destroyers and the AEC that went at vehicles, among those
    /// fired while the subject could see an enemy vehicle.
    pub anti_armor_target_share: Share,
    /// The same, only while a visible enemy vehicle was within that gun's range.
    pub anti_armor_share_in_reach: Share,
    /// Time tank destroyers stood no further forward than the foremost infantry near them,
    /// while an enemy was near. Without infantry near it a tank destroyer is not behind it.
    pub td_behind_infantry_ratio: Share,
    /// Anti-tank hits that struck the rear armor of armor on the move.
    pub rear_exposure_rate: Share,
    /// Time armor drove away from the nearest enemy vehicle or gun with its front to it.
    pub front_toward_threat: Share,
    /// Vehicles that fell under [`REPAIR_BELOW`] and broke contact, were mended above
    /// [`REPAIRED_ABOVE`], and went back to the fight. One still at it when the run ends
    /// has not completed the cycle.
    pub repair_cycle_completion: Share,
    /// The first two steps of that cycle, of the same vehicles.
    pub repair_disengaged: Share,
    pub repair_mended: Share,
    /// Universal Carriers bought or in production after [`MIDGAME_SECS`].
    pub midgame_uc_buys: u32,
    /// Enemy value destroyed (manpower + 2.5 x fuel, by health taken) per value of own
    /// vehicles lost. `None`: no vehicle was lost.
    pub damage_efficiency: Share,
    /// Enemy value destroyed per own value destroyed, all arms.
    pub value_trade: Share,
    /// Enemy and own vehicles destroyed or captured.
    pub vehicles_killed: u32,
    pub vehicles_lost: u32,
    /// Squads on foot the subject started with that were alive at the end.
    pub foot_survival: Share,
    /// Fighting time of squads on foot spent in cover or a house.
    pub cover_share: Share,
    /// Tickets gained on the enemy, per run.
    pub ticket_swing: Share,
    /// Runs in this report.
    pub runs: u32,
    /// Digest of the whole run (the sim's state once a second, every order count, and the
    /// figures above): two runs of one build that differ here did not play the same.
    pub determinism_hash: u64,
}

impl ArmoredMicroReport {
    /// Pool another run into this one. Shares weigh by what they count.
    pub fn pool(&mut self, o: &Self) {
        self.armor_survival_rate.pool(o.armor_survival_rate);
        self.mean_armor_lifespan_secs
            .pool(o.mean_armor_lifespan_secs);
        self.anti_armor_target_share.pool(o.anti_armor_target_share);
        self.anti_armor_share_in_reach
            .pool(o.anti_armor_share_in_reach);
        self.td_behind_infantry_ratio
            .pool(o.td_behind_infantry_ratio);
        self.rear_exposure_rate.pool(o.rear_exposure_rate);
        self.front_toward_threat.pool(o.front_toward_threat);
        self.repair_cycle_completion.pool(o.repair_cycle_completion);
        self.repair_disengaged.pool(o.repair_disengaged);
        self.repair_mended.pool(o.repair_mended);
        self.midgame_uc_buys += o.midgame_uc_buys;
        self.damage_efficiency.pool(o.damage_efficiency);
        self.value_trade.pool(o.value_trade);
        self.vehicles_killed += o.vehicles_killed;
        self.vehicles_lost += o.vehicles_lost;
        self.foot_survival.pool(o.foot_survival);
        self.cover_share.pool(o.cover_share);
        self.ticket_swing.pool(o.ticket_swing);
        self.runs += o.runs;
        self.determinism_hash = fold(self.determinism_hash, o.determinism_hash);
    }

    /// Column heads for [`Self::row`].
    pub fn header() -> String {
        format!(
            "{:<44} {:>4} {:>6} {:>6} {:>7} {:>7} {:>6} {:>8} {:>6} {:>6} {:>6} {:>7} {:>4} {:>7} {:>6} {:>5} {:>5} {:>6} {:>6} {:>7}  {}",
            "scenario",
            "runs",
            "surv%",
            "life_s",
            "AT_veh%",
            "inrch%",
            "TDbeh%",
            "rear",
            "front%",
            "disen%",
            "mend%",
            "cycle",
            "UC",
            "dmg_eff",
            "trade",
            "kill",
            "lost",
            "foot%",
            "cover%",
            "tickets",
            "hash",
        )
    }

    /// One table line; `-` where nothing happened to measure.
    pub fn row(&self, name: &str) -> String {
        let pct = |s: Share| {
            s.value()
                .map_or("-".into(), |v| format!("{:.0}", v * 100.0))
        };
        // The rare events with their number: 1 of 2 and 50 of 100 are not the same finding.
        let of = |s: Share| {
            s.value()
                .map_or("-".into(), |_| format!("{}/{}", s.part, s.whole))
        };
        let num =
            |s: Share, places: usize| s.value().map_or("-".into(), |v| format!("{v:.places$}"));
        format!(
            "{:<44} {:>4} {:>6} {:>6} {:>7} {:>7} {:>6} {:>8} {:>6} {:>6} {:>6} {:>7} {:>4} {:>7} {:>6} {:>5} {:>5} {:>6} {:>6} {:>7}  {:016x}",
            name,
            self.runs,
            pct(self.armor_survival_rate),
            num(self.mean_armor_lifespan_secs, 0),
            pct(self.anti_armor_target_share),
            pct(self.anti_armor_share_in_reach),
            pct(self.td_behind_infantry_ratio),
            of(self.rear_exposure_rate),
            pct(self.front_toward_threat),
            pct(self.repair_disengaged),
            pct(self.repair_mended),
            of(self.repair_cycle_completion),
            self.midgame_uc_buys,
            num(self.damage_efficiency, 2),
            num(self.value_trade, 2),
            self.vehicles_killed,
            self.vehicles_lost,
            pct(self.foot_survival),
            pct(self.cover_share),
            num(self.ticket_swing, 1),
            self.determinism_hash,
        )
    }
}

fn fold(h: u64, word: u64) -> u64 {
    word.to_le_bytes()
        .iter()
        .fold(if h == 0 { 0xcbf2_9ce4_8422_2325 } else { h }, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

// ---- the probe ---------------------------------------------------------------------------

/// A squad as it stood after the last tick.
#[derive(Debug, Clone, Copy)]
struct Seen {
    team: TeamId,
    vehicle: bool,
    x: f32,
    z: f32,
    hp: f32,
    /// Manpower + 2.5 x fuel, and the health it stands for.
    value: f32,
    max_hp: f32,
    merging: bool,
}

/// Where a damaged vehicle is in its repair cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    Fit,
    Damaged,
    Disengaged,
    Mended,
}

#[derive(Debug, Clone, Copy)]
struct ArmorTrack {
    repair: Repair,
    /// Fielded at the start, so that its life is counted.
    first: bool,
    lost_at: Option<u64>,
}

/// Follows one team through a run. Call [`LabProbe::on_tick`] after each [`SimWorld::step`],
/// then [`LabProbe::finish`].
pub struct LabProbe {
    subject: TeamId,
    start_tick: u64,
    start_tickets: [i32; 2],
    seen: BTreeMap<SquadId, Seen>,
    armor: BTreeMap<SquadId, ArmorTrack>,
    first_foot: BTreeSet<SquadId>,
    carriers: BTreeSet<SquadId>,
    battle: BattleProbe,
    enemy_vehicle_seen: bool,
    /// Value destroyed, by the team that lost it, and value of the subject's lost vehicles.
    value_lost: [f64; 2],
    vehicle_value_lost: f64,
    out: ArmoredMicroReport,
}

fn is_carrier(sq: &Squad) -> bool {
    sq.retail_squad.contains("universal_carrier")
}

fn is_supply_vehicle(sq: &Squad) -> bool {
    sq.retail_squad.contains("sws_") || sq.retail_squad.contains("ambulance")
}

/// A vehicle that fights with direct fire.
fn is_armor(sq: &Squad) -> bool {
    sq.role.is_vehicle() && sq.role != SquadRole::RocketArtillery && !is_supply_vehicle(sq)
}

/// Built to kill vehicles: tank destroyers, casemate guns and the AEC, but not the
/// Brummbär and the M8 howitzer, which share the role.
fn hunts_armor(sq: &Squad) -> bool {
    matches!(sq.role, SquadRole::AssaultGun | SquadRole::TankDestroyer)
        && !["brummbar", "m8a1_hmc"]
            .iter()
            .any(|n| sq.retail_squad.contains(n))
}

fn screens(sq: &Squad) -> bool {
    matches!(
        sq.role,
        SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
    ) && !sq.retreating
        && sq.crew_of_vehicle.is_none()
}

fn worth(sq: &Squad) -> f32 {
    sq.cost_mp + FUEL_WORTH * sq.cost_fuel
}

impl LabProbe {
    pub fn new(world: &SimWorld, subject: TeamId) -> Self {
        let mut probe = Self {
            subject,
            start_tick: world.tick,
            start_tickets: world.team_vp,
            seen: BTreeMap::new(),
            armor: BTreeMap::new(),
            first_foot: BTreeSet::new(),
            carriers: BTreeSet::new(),
            battle: BattleProbe::new(world),
            enemy_vehicle_seen: false,
            value_lost: [0.0; 2],
            vehicle_value_lost: 0.0,
            out: ArmoredMicroReport::default(),
        };
        for sq in world.squads.values().filter(|s| s.team == subject) {
            if is_carrier(sq) {
                probe.carriers.insert(sq.id);
            }
            if !sq.role.is_vehicle() {
                probe.first_foot.insert(sq.id);
            }
        }
        probe.track_armor(world, true);
        probe.remember(world);
        probe
    }

    fn remember(&mut self, world: &SimWorld) {
        self.enemy_vehicle_seen = world
            .squads
            .values()
            .any(|s| self.is_visible_enemy_vehicle(world, s));
        self.seen = world
            .squads
            .values()
            .map(|sq| {
                let seen = Seen {
                    team: sq.team,
                    vehicle: sq.role.is_vehicle(),
                    x: sq.x,
                    z: sq.z,
                    hp: sq.total_hp(),
                    value: worth(sq),
                    max_hp: sq.max_hp().max(1.0),
                    merging: matches!(sq.order, OrderKind::Merge(_))
                        || sq.crew_of_vehicle.is_some()
                        || is_supply_vehicle(sq),
                };
                (sq.id, seen)
            })
            .collect();
    }

    fn is_visible_enemy_vehicle(&self, world: &SimWorld, sq: &Squad) -> bool {
        sq.team != self.subject
            && sq.role.is_vehicle()
            && !sq.abandoned_vehicle
            && world.is_squad_visible_to_team(sq.id, self.subject)
    }

    pub fn on_tick(&mut self, world: &SimWorld) {
        self.battle.on_tick(world);
        self.count_losses(world);
        self.count_shots(world);
        self.count_postures(world);
        self.track_armor(world, false);
        if world.tick >= MIDGAME_SECS * HZ {
            for sq in world.squads.values().filter(|s| s.team == self.subject) {
                if is_carrier(sq) && self.carriers.insert(sq.id) {
                    self.out.midgame_uc_buys += 1;
                }
            }
        }
        self.remember(world);
    }

    /// Health lost since the last tick, as value; a squad that is gone lost all it had left,
    /// unless it joined another one or climbed into a vehicle.
    fn count_losses(&mut self, world: &SimWorld) {
        for (id, was) in &self.seen {
            let now = world.squads.get(id);
            let left = match now {
                Some(sq) => sq.total_hp(),
                None if was.merging || world.last_recrewed_donor_ids.contains(id) => continue,
                None => 0.0,
            };
            let lost = f64::from((was.hp - left).max(0.0) / was.max_hp * was.value);
            self.value_lost[usize::from(was.team & 1)] += lost;
            if was.vehicle && now.is_none_or(|sq| sq.team != was.team) {
                if was.team == self.subject {
                    self.out.vehicles_lost += 1;
                    self.vehicle_value_lost += f64::from(was.value);
                } else {
                    self.out.vehicles_killed += 1;
                }
            }
        }
    }

    /// The squad of `team` a shot at `to` was meant for. A shot goes to the middle of its
    /// target; one that died of it is looked up where it stood.
    fn target_of(&self, world: &SimWorld, to: (f32, f32), team: TeamId) -> Option<(SquadId, bool)> {
        let live = world
            .squads
            .values()
            .filter(|s| s.team == team && s.boarded_in.is_none())
            .map(|s| (s.id, s.role.is_vehicle(), s.x, s.z));
        let dead = self
            .seen
            .iter()
            .filter(|(id, s)| s.team == team && !world.squads.contains_key(id))
            .map(|(id, s)| (*id, s.vehicle, s.x, s.z));
        live.chain(dead)
            .map(|(id, vehicle, x, z)| (dist_sq(x, z, to.0, to.1), id, vehicle))
            .filter(|(d, ..)| *d <= 9.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, id, vehicle)| (id, vehicle))
    }

    fn count_shots(&mut self, world: &SimWorld) {
        let follow_ups: BTreeSet<usize> = world
            .last_burst_rounds
            .iter()
            .filter(|b| b.follow_up)
            .map(|b| b.shot_index)
            .collect();
        let spotted = self.enemy_vehicle_seen
            || world
                .squads
                .values()
                .any(|s| self.is_visible_enemy_vehicle(world, s));
        for (i, shot) in world.last_shots.iter().enumerate() {
            if follow_ups.contains(&i) {
                continue;
            }
            if shot.team == self.subject {
                if !spotted {
                    continue;
                }
                let Some(gun) = world.squads.values().find(|s| {
                    s.team == self.subject
                        && hunts_armor(s)
                        && (s.x, s.z) == shot.from
                        && s.weapon.is_cannon == shot.is_cannon
                        && crate::combat::weapon_stem::shot_stem(&s.weapon) == shot.weapon_stem
                }) else {
                    continue;
                };
                let Some((_, at_vehicle)) = self.target_of(world, shot.to, 1 - self.subject) else {
                    continue;
                };
                self.out.anti_armor_target_share.count(at_vehicle);
                let reach = gun.weapon.range_far * gun.weapon.range_far;
                let in_reach = at_vehicle
                    || world.squads.values().any(|s| {
                        self.is_visible_enemy_vehicle(world, s)
                            && dist_sq(s.x, s.z, gun.x, gun.z) <= reach
                    });
                if in_reach {
                    self.out.anti_armor_share_in_reach.count(at_vehicle);
                }
            } else if shot.hit && self.is_anti_tank(world, i) {
                let Some(sq) = self
                    .target_of(world, shot.to, self.subject)
                    .and_then(|(id, _)| world.squads.get(&id))
                    .filter(|s| is_armor(s))
                else {
                    continue;
                };
                if self.step_of(sq).is_some() {
                    let rear =
                        is_rear_armor_hit(shot.from.0, shot.from.1, sq.x, sq.z, sq.facing_yaw);
                    self.out.rear_exposure_rate.count(rear);
                }
            }
        }
    }

    /// Whether shot `i` of this tick came from a gun or a hand-held weapon that can hurt tanks.
    fn is_anti_tank(&self, world: &SimWorld, i: usize) -> bool {
        if world.last_shots[i].is_cannon {
            return true;
        }
        let Some(by) = world.last_shot_shooters.iter().find(|s| s.shot_index == i) else {
            return false;
        };
        world.squads.get(&by.squad_id).is_some_and(|sq| {
            let weapon = by
                .slot
                .and_then(|slot| sq.slot_weapons.get(usize::from(slot)))
                .map_or(&sq.weapon, |s| &s.weapon);
            weapon.pen_mid >= AT_PENETRATION
        })
    }

    /// How a vehicle moved since the last tick, if it did.
    fn step_of(&self, sq: &Squad) -> Option<(f32, f32)> {
        let was = self.seen.get(&sq.id)?;
        let step = (sq.x - was.x, sq.z - was.z);
        (step.0.phypot(step.1) >= REPOSITION_STEP_M).then_some(step)
    }

    fn count_postures(&mut self, world: &SimWorld) {
        for sq in world.squads.values() {
            if sq.team != self.subject || !is_armor(sq) || sq.abandoned_vehicle {
                continue;
            }
            let near = |reach: f32, wanted: &dyn Fn(&Squad) -> bool| {
                world
                    .squads
                    .values()
                    .filter(|e| e.team != sq.team && !e.abandoned_vehicle && wanted(e))
                    .map(|e| (dist_sq(e.x, e.z, sq.x, sq.z), e))
                    .filter(|(d, _)| *d <= reach * reach)
                    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))
                    .map(|(_, e)| e)
            };
            if let Some(step) = self.step_of(sq)
                && let Some(threat) = near(BACK_IN_FIGHT_M, &|e| {
                    e.role == SquadRole::AtGun || is_armor(e)
                })
            {
                let away = (sq.x - threat.x, sq.z - threat.z);
                let len = away.0.phypot(away.1).max(0.1);
                let speed_away = (step.0 * away.0 + step.1 * away.1) / len;
                // Mostly away, not across.
                if speed_away > 0.5 * step.0.phypot(step.1) {
                    let rear = is_rear_armor_hit(threat.x, threat.z, sq.x, sq.z, sq.facing_yaw);
                    self.out.front_toward_threat.count(!rear);
                }
            }
            if hunts_armor(sq) && near(CONTACT_M, &|_| true).is_some() {
                let behind = self.is_behind_infantry(world, sq);
                self.out.td_behind_infantry_ratio.count(behind);
            }
        }
    }

    /// Whether some infantry near `tank` stands at least as far forward, seen from its own
    /// headquarters toward the enemy's.
    fn is_behind_infantry(&self, world: &SimWorld, tank: &Squad) -> bool {
        let centre = |team: TeamId| {
            let hqs: Vec<_> = world.players.iter().filter(|p| p.team == team).collect();
            let n = hqs.len().max(1) as f32;
            (
                hqs.iter().map(|p| p.hq_x).sum::<f32>() / n,
                hqs.iter().map(|p| p.hq_z).sum::<f32>() / n,
            )
        };
        let (own, foe) = (centre(tank.team), centre(1 - tank.team));
        let forward = |s: &Squad| (s.x - own.0) * (foe.0 - own.0) + (s.z - own.1) * (foe.1 - own.1);
        let mine = forward(tank);
        world.squads.values().any(|s| {
            s.team == tank.team
                && screens(s)
                && dist_sq(s.x, s.z, tank.x, tank.z) <= SCREEN_REACH_M * SCREEN_REACH_M
                && forward(s) >= mine
        })
    }

    /// Follow every vehicle of the subject: whether it is still its own, and how far its
    /// repairs have come.
    fn track_armor(&mut self, world: &SimWorld, first: bool) {
        let subject = self.subject;
        for sq in world
            .squads
            .values()
            .filter(|s| s.team == subject && is_armor(s))
        {
            self.armor.entry(sq.id).or_insert(ArmorTrack {
                repair: Repair::Fit,
                first,
                lost_at: None,
            });
        }
        // A US Forces crew beside its tank has not lost it.
        let crewed: BTreeSet<SquadId> = world
            .squads
            .values()
            .filter(|s| s.team == subject)
            .filter_map(|s| s.crew_of_vehicle)
            .collect();
        for (id, t) in &mut self.armor {
            let Some(sq) = world
                .squads
                .get(id)
                .filter(|s| s.team == subject && (!s.abandoned_vehicle || crewed.contains(id)))
            else {
                t.lost_at.get_or_insert(world.tick);
                continue;
            };
            t.lost_at = None;
            let health = sq.hp_ratio();
            if t.repair == Repair::Fit && health < REPAIR_BELOW {
                t.repair = Repair::Damaged;
                self.out.repair_cycle_completion.add(0.0, 1.0);
                self.out.repair_disengaged.add(0.0, 1.0);
                self.out.repair_mended.add(0.0, 1.0);
            }
            let quiet_since = sq
                .last_combat_tick
                .max(sq.last_damaged_tick)
                .unwrap_or(0)
                .max(self.start_tick);
            let quiet = world.tick >= quiet_since + DISENGAGED_SECS * HZ;
            if t.repair == Repair::Damaged && quiet {
                t.repair = Repair::Disengaged;
                self.out.repair_disengaged.part += 1.0;
            }
            // Mended under fire is mended, but it never broke contact.
            if t.repair == Repair::Damaged && health > REPAIRED_ABOVE {
                t.repair = Repair::Fit;
                self.out.repair_mended.part += 1.0;
            }
            if t.repair == Repair::Disengaged && health > REPAIRED_ABOVE {
                t.repair = Repair::Mended;
                self.out.repair_mended.part += 1.0;
            }
            if t.repair == Repair::Mended {
                let back = world.squads.values().any(|e| {
                    e.team != subject
                        && dist_sq(e.x, e.z, sq.x, sq.z) <= BACK_IN_FIGHT_M * BACK_IN_FIGHT_M
                });
                if back {
                    t.repair = Repair::Fit;
                    self.out.repair_cycle_completion.part += 1.0;
                }
            }
        }
    }

    /// Close the books.
    pub fn finish(mut self, world: &SimWorld) -> ArmoredMicroReport {
        let secs = |from: u64, to: u64| to.saturating_sub(from) as f64 / HZ as f64;
        for t in self.armor.values().filter(|t| t.first) {
            self.out.armor_survival_rate.count(t.lost_at.is_none());
            let life = secs(self.start_tick, t.lost_at.unwrap_or(world.tick));
            self.out.mean_armor_lifespan_secs.add(life, 1.0);
        }
        for id in &self.first_foot {
            self.out.foot_survival.count(world.squads.contains_key(id));
        }
        // Carriers paid for but not yet out of the factory.
        if world.tick >= MIDGAME_SECS * HZ {
            let queued = world
                .buildings
                .iter()
                .filter(|b| b.team == self.subject)
                .flat_map(|b| &b.production_queue)
                .filter(|q| match &q.retail_sbps {
                    Some(sbps) => sbps.contains("universal_carrier"),
                    None => q.role == SquadRole::ScoutVehicle,
                });
            let british = world
                .players
                .iter()
                .any(|p| p.team == self.subject && p.faction == Faction::British);
            if british {
                self.out.midgame_uc_buys += queued.count() as u32;
            }
        }
        let (us, foe) = (usize::from(self.subject), usize::from(1 - self.subject));
        self.out
            .damage_efficiency
            .add(self.value_lost[foe], self.vehicle_value_lost);
        self.out
            .value_trade
            .add(self.value_lost[foe], self.value_lost[us]);
        for (p, counts) in world.players.iter().zip(&self.battle.players) {
            if p.team == self.subject {
                let c: &BattleCounts = counts;
                self.out
                    .cover_share
                    .add(c.covered_ticks as f64, c.fight_ticks as f64);
            }
        }
        let gained = |team: usize| f64::from(world.team_vp[team] - self.start_tickets[team]);
        self.out.ticket_swing.add(gained(us) - gained(foe), 1.0);
        self.out.runs = 1;
        self.out
    }
}

// ---- running -----------------------------------------------------------------------------

/// One run of a scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabReport {
    pub key: String,
    pub variant: String,
    pub stage: LabStage,
    pub seed: u64,
    pub micro: ArmoredMicroReport,
}

/// Changes an AI before the run: to compare rules, set `ai.m86.rules` or the like here.
pub type Tune<'a> = &'a (dyn Fn(PlayerId, &mut TacticalAiController) + Sync);

/// Leave the AIs as a match starts them.
pub fn as_shipped(_: PlayerId, _: &mut TacticalAiController) {}

/// Play `world` on for `secs` with a level-20 AI in every seat, and report on `subject`.
/// The world may come from [`LabScenario::open`], a [`ReplayCheckpoint`] or anywhere else.
pub fn run_world(
    world: &mut SimWorld,
    secs: u32,
    subject: TeamId,
    tune: Tune<'_>,
) -> ArmoredMicroReport {
    world.continue_after_victory = true;
    let mut ais: Vec<TacticalAiController> = world
        .players
        .iter()
        .map(|p| {
            let mut ai = ai_with_terrain(TacticalAiController::new_with_level(p.id, 20u8), world);
            tune(p.id, &mut ai);
            ai
        })
        .collect();
    let mut probe = LabProbe::new(world, subject);
    let mut digest = fold(0, world.state_hash());
    let mut orders = 0u64;
    for t in 1..=u64::from(secs) * HZ {
        // Every AI decides on the same state, as in a match.
        let given: Vec<(PlayerId, Vec<SimCommand>)> = (0u8..)
            .zip(&mut ais)
            .filter(|(_, ai)| ai.thinks_at(world.tick))
            .map(|(pid, ai)| (pid, ai.decide(&world.observe(pid))))
            .collect();
        for (pid, commands) in given {
            orders += commands.len() as u64;
            world.apply_commands(pid, &commands);
        }
        world.step();
        probe.on_tick(world);
        if t % HZ == 0 {
            digest = fold(digest, world.state_hash());
        }
    }
    let mut report = probe.finish(world);
    digest = fold(digest, orders);
    for s in [
        report.armor_survival_rate,
        report.mean_armor_lifespan_secs,
        report.anti_armor_target_share,
        report.td_behind_infantry_ratio,
        report.rear_exposure_rate,
        report.repair_cycle_completion,
        report.damage_efficiency,
        report.value_trade,
    ] {
        digest = fold(fold(digest, s.part.to_bits()), s.whole.to_bits());
    }
    report.determinism_hash = digest;
    report
}

/// Play one scenario on the lab's ground.
pub fn run(
    scenario: &LabScenario,
    stats: &ArmyStatsDb,
    seed: u64,
    tune: Tune<'_>,
) -> Result<LabReport, LabError> {
    let mut world = scenario.open(stats, seed)?;
    let levels = [scenario.sides[0].level, scenario.sides[1].level];
    let micro = run_world(&mut world, scenario.secs, SUBJECT, &|pid, ai| {
        ai.set_level(levels[usize::from(pid & 1)]);
        tune(pid, ai);
    });
    Ok(LabReport {
        key: scenario.key.clone(),
        variant: scenario.variant.clone(),
        stage: scenario.stage,
        seed,
        micro,
    })
}

/// Play every scenario with every seed on `workers` threads. The reports come back in
/// scenario order, then seed order, whatever finished first.
pub fn sweep(
    scenarios: &[LabScenario],
    stats: &ArmyStatsDb,
    seeds: &[u64],
    workers: usize,
    tune: Tune<'_>,
) -> Result<Vec<LabReport>, LabError> {
    let jobs: Vec<(&LabScenario, u64)> = scenarios
        .iter()
        .flat_map(|s| seeds.iter().map(move |seed| (s, *seed)))
        .collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(jobs.len()));
    std::thread::scope(|threads| {
        for _ in 0..workers.clamp(1, jobs.len().max(1)) {
            threads.spawn(|| {
                while let Some((i, (scenario, seed))) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    jobs.get(i).map(|job| (i, *job))
                } {
                    let report = run(scenario, stats, seed, tune);
                    done.lock().expect("no worker panicked").push((i, report));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panicked");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, report)| report).collect()
}

/// A table of a sweep: a line per scenario, per question, per stage, and one for everything.
pub fn table(reports: &[LabReport]) -> String {
    let mut lines = vec![ArmoredMicroReport::header()];
    let mut group = |title: &str, name: &dyn Fn(&LabReport) -> String| {
        lines.push(format!("-- {title}"));
        let mut order: Vec<String> = Vec::new();
        let mut pooled: BTreeMap<String, ArmoredMicroReport> = BTreeMap::new();
        for r in reports {
            let name = name(r);
            if !pooled.contains_key(&name) {
                order.push(name.clone());
            }
            pooled.entry(name).or_default().pool(&r.micro);
        }
        lines.extend(order.iter().map(|name| pooled[name].row(name)));
    };
    group("by scenario", &|r| format!("{}/{}", r.key, r.variant));
    group("by question", &|r| r.key.clone());
    group("by stage", &|r| r.stage.name().to_string());
    group("all", &|_| "all".to_string());
    lines.join("\n")
}

// ---- saved matches -----------------------------------------------------------------------

/// Largest replay file read.
const MAX_REPLAY_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize)]
struct SavedSetup {
    seed: u64,
    players: Vec<(TeamId, Faction)>,
}

/// A seat's retail commanders and bulletins.
type SavedLoadout = (PlayerId, [Option<u32>; 3], [Option<u32>; 3]);

/// A saved match (`.pz2rec` / `.oc2rec`) to take starting positions from.
///
/// `poz2-replay` reads the same file for the client, but it builds on this crate, so the lab
/// reads the few fields it needs by itself. A replay of another build plays the same orders
/// on today's rules: the position is a real one, but not the one the players saw.
#[derive(Debug, Clone, Deserialize)]
pub struct ReplayCheckpoint {
    version: u32,
    /// The map, as [`ScenarioMap::load_from_vfs`] looks it up.
    pub map_path: String,
    pub map_name: String,
    setup: SavedSetup,
    pub local_player_id: PlayerId,
    pub total_ticks: u64,
    /// The build that recorded it, empty when unknown.
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    player_loadouts: Vec<SavedLoadout>,
    #[serde(default)]
    rules: MatchRules,
    #[serde(default)]
    computer_players: Vec<PlayerId>,
    commands: Vec<(u64, PlayerId, SimCommand)>,
}

impl ReplayCheckpoint {
    pub fn read(path: &Path) -> Result<Self, LabError> {
        let fail = |e: std::io::Error| LabError::Replay(e.to_string());
        if std::fs::metadata(path).map_err(fail)?.len() > MAX_REPLAY_BYTES {
            return Err(LabError::Replay("the file is too large".into()));
        }
        Self::from_bytes(&std::fs::read(path).map_err(fail)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LabError> {
        let replay: Self =
            serde_json::from_slice(bytes).map_err(|e| LabError::Replay(e.to_string()))?;
        let seats = replay.setup.players.len();
        let bad = |why: &str| Err(LabError::Replay(why.into()));
        if replay.version > 1 {
            return bad("written by a newer build");
        }
        if !(1..=8).contains(&seats) || replay.setup.players.iter().any(|(team, _)| *team > 1) {
            return bad("not a valid player list");
        }
        if replay.commands.iter().any(|c| usize::from(c.1) >= seats) {
            return bad("an order from a player who is not in the match");
        }
        if replay.commands.windows(2).any(|c| c[0].0 > c[1].0) {
            return bad("orders out of time order");
        }
        Ok(replay)
    }

    /// Match length in whole seconds.
    pub fn secs(&self) -> u64 {
        self.total_ticks / HZ
    }

    /// The army and team of each seat.
    pub fn players(&self) -> &[(TeamId, Faction)] {
        &self.setup.players
    }

    /// The match as it stood at `tick`, before that tick's orders. Give the game's files as
    /// `vfs` where they are installed: the client reads its houses from them. A match won
    /// earlier stops at its last tick.
    pub fn world_at(
        &self,
        tick: u64,
        map: ScenarioMap,
        stats: ArmyStatsDb,
        vfs: Option<&poz2_vfs::Vfs>,
    ) -> SimWorld {
        let setup = MatchSetup {
            seed: self.setup.seed,
            players: self.setup.players.clone(),
        };
        let mut world = SimWorld::from_map_with_rules(map, stats, &setup, &self.rules);
        if let Some(vfs) = vfs {
            world.enrich_world_buildings_from_vfs(vfs);
        }
        world.bake_house_nav();
        world.set_computer_players(self.computer_players.iter().copied());
        for &(pid, commanders, bulletins) in &self.player_loadouts {
            let Some(p) = world.players.get(usize::from(pid)) else {
                continue;
            };
            let (faction, same) = (p.faction, p.retail_commanders == commanders);
            // The recording seat's lobby choice replaced the army's standard commanders.
            if pid == self.local_player_id {
                world.set_player_loadout(pid, faction.default_commanders(), [None; 3]);
            }
            if pid == self.local_player_id || !same {
                world.set_player_retail_commanders(pid, commanders);
            }
            world.set_player_retail_bulletins(pid, bulletins);
        }
        let mut orders = self.commands.as_slice();
        while world.tick < tick.min(self.total_ticks) {
            let now = world.tick;
            let due = orders.partition_point(|c| c.0 <= now);
            for batch in orders[..due].chunk_by(|a, b| a.1 == b.1) {
                let commands: Vec<SimCommand> = batch.iter().map(|c| c.2.clone()).collect();
                world.apply_commands(batch[0].1, &commands);
            }
            orders = &orders[due..];
            world.step();
            if world.tick == now {
                break;
            }
        }
        world
    }
}
