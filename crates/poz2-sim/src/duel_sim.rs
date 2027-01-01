//! One unit against another, fought out in the real simulation (issue #69).
//!
//! [`simulate`] stages the two units of a [`DuelSetup`] in a [`SimWorld`] on empty, flat
//! ground and lets the match rules play: every shot, burst, shell, suppression step and
//! critical is the one a match has. Nothing is estimated and nothing is scripted but what a
//! player does first: the units are fitted out as the setup says, stand the asked distance
//! apart (or close in on each other) and open fire.
//!
//! The same setup gives the same [`DuelReport`] on every machine. Each seed is a fight of its
//! own, and every other one is staged with the two sides changed over, so that neither gains
//! from being moved first: `simulate(a, b)` and `simulate(b, a)` are mirror images.
//!
//! [`buffs`] is the list of abilities, orders and auras a unit can be given.

use poz2_map::portable_math::PortableMath;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use poz2_map::{CoverGrid, Heightfield, MapPoint, PlacedEntity, ScenarioInfo, ScenarioMap};
use serde::{Deserialize, Serialize};

use crate::abilities::ability_effects::part_of_key;
use crate::abilities::upgrade_effects::add_soldiers;
use crate::combat::attack_stance::AttackStance;
use crate::combat::captured_weapons;
use crate::combat::live_slot_weapons::LiveSlotWeaponScope;
use crate::combat::weapon_profile::fights_close_up;
use crate::combat::weapon_pickups;
use crate::commanders::commander_cards::is_army_key;
use crate::commanders::commander_weapon_packages::commander_upgrade_for_kit_stem;
use crate::garrison::firing_positions::is_firing_positions_key;
use crate::sandbox::{heal_fully, set_veterancy, stand_still};
use crate::squads::retail_roster_tables::{fire_rule, primary_holds_auto_fire};
use crate::squads::squad_merge::ModelOrigin;
use crate::stats::{ArmyStatsDb, UnitBlueprintStats};
use crate::vehicles::{quad_halftrack, universal_carrier};
use crate::{
    CoverLevel, Faction, MatchSetup, PlayerId, ReconReveal, SIM_DT, SIM_TICK_HZ, SimCommand, SimWorld, Squad, SquadId,
    SquadUpgrade, SuppressionStatus, dist_sq, retail_slot_loadout, rng_state_for_seed,
};

pub mod buffs;

use buffs::{BuffOption, outside_buffs, own_buffs};

/// Seeds of a duel unless it asks for another number.
pub const DEFAULT_SEEDS: u32 = 20;
/// Longest a fight goes on (s); then it is a draw.
pub const MAX_SECS: f32 = 180.0;
/// With nobody hurt for this long (s) nobody will be: no gun reloads for longer.
const STALEMATE_SECS: f32 = 45.0;
/// Where the two start when they close in on each other (m).
pub const CLOSING_FROM_M: f32 = 35.0;
/// A gun reaches exactly its range, and metres round: the units stand this much nearer.
const INSIDE_M: f32 = 0.05;
/// A squad that has come this far from where it took cover has left it (m).
const COVER_REACH_M: f32 = 3.0;
/// How far to either side a unit on the move goes before it turns back (m).
const STRIDE_M: f32 = 6.0;
/// The house of a garrison: a small cottage that holds two squads.
const HOUSE: &str = "environment/art_ambient/buildings/eastern_rural/log_wooden_2x2x1_cottage_01";
/// Open ground kept between the wall of that house and the enemy (m).
const HOUSE_GAP_M: f32 = 1.5;
/// Width and depth of the ground (m), and where the two headquarters would be: too far off
/// to see the fight.
const GROUND_M: f32 = 256.0;
const HOME_M: f32 = 110.0;

/// What a unit fights from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DuelCover {
    #[default]
    Open,
    Light,
    Heavy,
    /// Inside a house.
    Building,
}

impl DuelCover {
    pub(crate) fn level(self) -> CoverLevel {
        match self {
            Self::Open => CoverLevel::Open,
            Self::Light => CoverLevel::Light,
            Self::Heavy | Self::Building => CoverLevel::Heavy,
        }
    }
}

/// One unit as it goes into the fight.
#[derive(Debug, Clone)]
pub struct DuelSide {
    pub army: Faction,
    pub squad: UnitBlueprintStats,
    pub vet: u8,
    /// Stems of the upgrades it is fitted with, in the order they were bought. Besides those
    /// of its command card: `rack_<weapon>` from a weapon rack, and Bolster Squads.
    pub upgrades: Vec<String>,
    /// Weapon stems it picked up, one for every gun.
    pub pickups: Vec<String>,
    /// Soldiers missing at the start.
    pub fallen: u32,
    /// Conscripts among those who stand.
    pub merged: u32,
    /// The squad that mans the weapon instead of its own crew.
    pub crew: Option<UnitBlueprintStats>,
    pub cover: DuelCover,
    /// Keys of the [`BuffOption`]s in force.
    pub buffs: Vec<String>,
    /// It keeps moving, and fires on the move if it can.
    pub moving: bool,
}

impl DuelSide {
    /// The unit as it is fielded: no veterancy, nothing bought, in the open.
    pub fn stock(army: Faction, squad: UnitBlueprintStats) -> Self {
        Self {
            army,
            squad,
            vet: 0,
            upgrades: Vec::new(),
            pickups: Vec::new(),
            fallen: 0,
            merged: 0,
            crew: None,
            cover: DuelCover::Open,
            buffs: Vec::new(),
            moving: false,
        }
    }
}

/// Whether the unit can go into a house: nobody drives in, and of the guns on wheels only the
/// Raketenwerfer is carried through a door.
pub fn goes_indoors(unit: &UnitBlueprintStats) -> bool {
    !unit.role.is_vehicle() && !captured_weapons::gun_kept_out_of_buildings(unit.role, &unit.retail_squad)
}

/// How far apart they fight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum DuelRange {
    /// They keep this distance (m).
    Fixed(f32),
    /// From [`CLOSING_FROM_M`] on each closes to where it fights best: squads with
    /// close-quarters weapons walk up to the enemy, others stop as soon as they can shoot, and
    /// a gun that has to be set up stays where it is.
    ClosingIn,
}

impl DuelRange {
    /// The distances the Encyclopedia offers.
    pub const PRESETS: [Self; 6] =
        [Self::Fixed(5.0), Self::Fixed(15.0), Self::Fixed(25.0), Self::Fixed(35.0), Self::Fixed(50.0), Self::ClosingIn];

    fn start_m(self) -> f32 {
        match self {
            Self::Fixed(m) => (m - INSIDE_M).max(1.0),
            Self::ClosingIn => CLOSING_FROM_M - INSIDE_M,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DuelSetup {
    /// Side A and side B.
    pub sides: [DuelSide; 2],
    pub range: DuelRange,
    /// Fights, each with its own dice.
    pub seeds: u32,
    /// Longest one goes on (s).
    pub max_secs: f32,
}

impl DuelSetup {
    pub fn new(a: DuelSide, b: DuelSide, range: DuelRange) -> Self {
        Self { sides: [a, b], range, seeds: DEFAULT_SEEDS, max_secs: MAX_SECS }
    }
}

/// How a fight ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    A,
    B,
    Draw,
}

/// What one side did and suffered in one fight.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct RoundSide {
    /// Soldiers standing at the end (1 for a vehicle that still fights).
    pub models: u32,
    /// Share of its health at the start that is left.
    pub health: f32,
    /// Health it took off the enemy.
    pub damage: f32,
    /// Shots and bursts that hit, and those of them that went through the armor.
    pub hits: u32,
    pub penetrations: u32,
    pub shots: u32,
    /// The most suppression it was under, as a share of what pins it.
    pub peak_suppression: f32,
    pub suppressed: bool,
    pub pinned: bool,
}

/// One fight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuelRound {
    pub seed: u64,
    pub outcome: Outcome,
    pub secs: f32,
    pub sides: [RoundSide; 2],
}

/// The fights of one side, taken together.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SideReport {
    pub wins: u32,
    /// Soldiers it goes into the fight with.
    pub models: u32,
    /// What it has left in the fights it wins: soldiers, and share of its health.
    pub models_left: f32,
    pub health_left: f32,
    /// Means over every fight.
    pub damage: f32,
    pub shots: f32,
    pub hits: f32,
    pub penetrations: f32,
    /// The most suppression it was under in any fight, as a share of what pins it.
    pub peak_suppression: f32,
    /// Fights in which it was suppressed, and pinned.
    pub suppressed: u32,
    pub pinned: u32,
    /// Its weapon fires only when it is told where: a mortar's or a rocket launcher's barrage.
    pub barrage_only: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuelReport {
    pub rounds: Vec<DuelRound>,
    pub draws: u32,
    pub sides: [SideReport; 2],
    /// Mean length of a fight (s).
    pub secs: f32,
}

impl DuelReport {
    /// Share of the fights side `at` won.
    pub fn win_share(&self, at: usize) -> f32 {
        self.sides[at].wins as f32 / (self.rounds.len() as f32).max(1.0)
    }

    /// The side that won more often.
    pub fn winner(&self) -> Option<usize> {
        let [a, b] = [self.sides[0].wins, self.sides[1].wins];
        (a != b).then_some(usize::from(b > a))
    }

    /// The shortest and the longest fight that had a winner.
    pub fn extremes(&self) -> Option<(&DuelRound, &DuelRound)> {
        let decided = || self.rounds.iter().filter(|r| r.outcome != Outcome::Draw);
        let by = |a: &&DuelRound, b: &&DuelRound| a.secs.total_cmp(&b.secs);
        Some((decided().min_by(by)?, decided().max_by(by)?))
    }

    fn of(rounds: Vec<DuelRound>, models: [u32; 2], barrage_only: [bool; 2]) -> Self {
        let side = |at: usize| {
            let won = if at == 0 { Outcome::A } else { Outcome::B };
            let each = || rounds.iter().map(|r| r.sides[at]);
            let wins = || rounds.iter().filter(|r| r.outcome == won).map(|r| r.sides[at]);
            SideReport {
                wins: wins().count() as u32,
                models: models[at],
                models_left: mean(wins().map(|s| s.models as f32)),
                health_left: mean(wins().map(|s| s.health)),
                damage: mean(each().map(|s| s.damage)),
                shots: mean(each().map(|s| s.shots as f32)),
                hits: mean(each().map(|s| s.hits as f32)),
                penetrations: mean(each().map(|s| s.penetrations as f32)),
                peak_suppression: each().map(|s| s.peak_suppression).fold(0.0, f32::max),
                suppressed: each().filter(|s| s.suppressed).count() as u32,
                pinned: each().filter(|s| s.pinned).count() as u32,
                barrage_only: barrage_only[at],
            }
        };
        Self {
            draws: rounds.iter().filter(|r| r.outcome == Outcome::Draw).count() as u32,
            sides: [side(0), side(1)],
            secs: mean(rounds.iter().map(|r| r.secs)),
            rounds,
        }
    }
}

/// The average, which is the same in whatever order the fights come; 0 of none.
fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (sum, n) = values.fold((0.0f64, 0u32), |(sum, n), v| (sum + f64::from(v), n + 1));
    (sum / f64::from(n.max(1))) as f32
}

/// Why two units cannot be matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuelError {
    /// The blueprint of side `0` or `1` fields nobody.
    NoUnit(usize),
    /// Side `0` or `1` does not go into a house.
    NoRoom(usize),
    /// The caller gave up.
    Cancelled,
}

impl std::fmt::Display for DuelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let side = |at: &usize| if *at == 0 { 'A' } else { 'B' };
        match self {
            Self::NoUnit(at) => write!(f, "unit {} cannot be fielded", side(at)),
            Self::NoRoom(at) => write!(f, "unit {} does not go into a building", side(at)),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for DuelError {}

/// Cover that the duel gives a squad where no ground has any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StagedCover {
    pub(crate) squad: SquadId,
    level: CoverLevel,
    /// Where it holds; a squad on the move takes it along.
    at: Option<(f32, f32)>,
}

impl SimWorld {
    /// The cover a duel staged for `sq`, while the squad is behind it.
    pub(crate) fn staged_cover(&self, sq: &Squad) -> Option<CoverLevel> {
        let staged = self.staged_covers.iter().find(|c| c.squad == sq.id)?;
        let there = staged.at.is_none_or(|(x, z)| dist_sq(x, z, sq.x, sq.z) <= COVER_REACH_M * COVER_REACH_M);
        there.then_some(staged.level)
    }
}

/// Fight the duel out.
pub fn simulate(stats: &ArmyStatsDb, setup: &DuelSetup) -> Result<DuelReport, DuelError> {
    simulate_until(stats, setup, &AtomicBool::new(false))
}

/// [`simulate`], given up as soon as `stop` is set. The fights are shared out among a few
/// threads; the report does not depend on how many.
pub fn simulate_until(stats: &ArmyStatsDb, setup: &DuelSetup, stop: &AtomicBool) -> Result<DuelReport, DuelError> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get() / 4).clamp(1, 4);
    simulate_with(stats, setup, stop, workers)
}

fn simulate_with(stats: &ArmyStatsDb, setup: &DuelSetup, stop: &AtomicBool, workers: usize) -> Result<DuelReport, DuelError> {
    let stages = [Stage::build(stats, setup, false)?, Stage::build(stats, setup, true)?];
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let work = || {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            if at >= setup.seeds as usize || stop.load(Ordering::Relaxed) {
                break;
            }
            let round = stages[at % 2].fight(at as u64, setup.max_secs, stop);
            done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((at, round));
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers.min(setup.seeds as usize) {
            scope.spawn(work);
        }
        work();
    });
    if stop.load(Ordering::Relaxed) {
        return Err(DuelError::Cancelled);
    }
    let mut rounds = done.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    rounds.sort_by_key(|(at, _)| *at);
    let [stage, _] = &stages;
    let models = stage.ids.map(|id| stage.world.squads[&id].models);
    let barrage = stage.ids.map(|id| {
        let sq = &stage.world.squads[&id];
        primary_holds_auto_fire(sq.role, fire_rule(&sq.retail_squad, &sq.weapon))
    });
    Ok(DuelReport::of(rounds.into_iter().map(|(_, round)| round).collect(), models, barrage))
}

/// The squad `side` goes into the fight with: what its upgrades, veterancy, pickups and buffs
/// leave of its blueprint. The Encyclopedia's figures are checked against it.
pub fn muster(stats: &ArmyStatsDb, side: &DuelSide) -> Result<Squad, DuelError> {
    let foe = DuelSide { buffs: Vec::new(), ..side.clone() };
    let setup = DuelSetup::new(side.clone(), foe, DuelRange::Fixed(CLOSING_FROM_M));
    let stage = Stage::build(stats, &setup, false)?;
    stage.world.squads.get(&stage.ids[0]).cloned().ok_or(DuelError::NoUnit(0))
}

/// Two units in place, before the first shot.
struct Stage {
    world: SimWorld,
    /// Side A and side B, whichever of them was fielded first.
    ids: [SquadId; 2],
    plans: [Plan; 2],
    range: DuelRange,
}

/// What a side does in the fight besides shooting.
#[derive(Debug, Clone)]
struct Plan {
    owner: PlayerId,
    /// It walks toward the enemy.
    advances: bool,
    moving: bool,
    /// Keys of the parts of orders that hold only until it fights.
    calm: Vec<String>,
    /// Orders that end by themselves, and when (s).
    ends: Vec<(String, f32)>,
}

/// Empty, flat ground, with a house where one stands.
fn ground(houses: &[(f32, f32)]) -> ScenarioMap {
    let cells = (GROUND_M / 2.0) as usize;
    let home = |x: f32, owner_id: i32| MapPoint { x, y: 0.0, owner_id, ebp_name: "starting_position".into() };
    let house = |(i, (x, z)): (usize, &(f32, f32))| PlacedEntity {
        id: 9100 + i as u32,
        ebp_name: HOUSE.into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [*x, 0.0, *z],
    };
    ScenarioMap {
        vfs_base: "duel".into(),
        info: ScenarioInfo {
            scenario_name: "Duel".into(),
            max_players: 2,
            playable_width: GROUND_M,
            playable_height: GROUND_M,
            points: vec![home(-HOME_M, 0), home(HOME_M, 1)],
        },
        heightfield: Heightfield { width: 2, height: 2, cell_size: GROUND_M, heights: vec![0.0; 4], min_height: 0.0, max_height: 0.0 },
        impass: None,
        territory: None,
        cover: CoverGrid { width: cells, height: cells, cells: vec![0; cells * cells], objects: Vec::new() },
        placed_entities: houses.iter().enumerate().map(house).collect(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

impl Stage {
    /// `turned`: side B is fielded first and stands on the left.
    fn build(stats: &ArmyStatsDb, setup: &DuelSetup, turned: bool) -> Result<Self, DuelError> {
        let order = if turned { [1usize, 0] } else { [0, 1] };
        let inside = |at: usize| setup.sides[at].cover == DuelCover::Building;
        let apart = setup.range.start_m();
        let mut places = [(-apart * 0.5, 0.0f32), (apart * 0.5, 0.0)];
        let houses: Vec<(f32, f32)> = (0..2).filter(|i| inside(order[*i])).map(|i| places[i]).collect();
        let match_setup = MatchSetup { seed: 0, players: vec![(0, setup.sides[order[0]].army), (1, setup.sides[order[1]].army)] };
        let mut world = SimWorld::from_map_with_setup(ground(&houses), stats.clone(), &match_setup);
        world.continue_after_victory = true;
        world.squads.clear();
        world.buildings.clear();
        world.base_modules.clear();
        world.field_defenses.clear();
        world.points.clear();
        for p in &mut world.players {
            p.popcap_used = 0;
            p.popcap_max = u32::MAX / 2;
        }
        // Everything is in sight: what a unit can hit is a matter of its guns here.
        for team in 0..2 {
            world.recon_reveals.push(ReconReveal { team, x: 0.0, z: 0.0, radius: GROUND_M, remaining_secs: f32::MAX });
        }
        let _live = LiveSlotWeaponScope::enter(world.stats.live_slot_weapons.clone());

        // A house is wider than the nearest distance: the other side stands off its wall.
        if let Some(wall) = world.world_buildings.iter().map(|b| b.half_w.max(b.half_d)).max_by(f32::total_cmp) {
            let least = wall * houses.len() as f32 + HOUSE_GAP_M;
            if apart < least {
                let wider = least - apart;
                places[0].0 -= wider * 0.5;
                places[1].0 += wider * 0.5;
                for b in &mut world.world_buildings {
                    b.x += wider * 0.5 * b.x.signum();
                }
            }
        }
        let mut ids = [0; 2];
        for (owner, side) in order.into_iter().enumerate() {
            let yaw = (if owner == 0 { 1.0f32 } else { -1.0 }).patan2(0.0);
            let id = world.field_duellist(owner as PlayerId, &setup.sides[side], places[owner], yaw).ok_or(DuelError::NoUnit(side))?;
            ids[side] = id;
        }
        world.bake_house_nav();
        let on_foot = |w: &SimWorld, at: usize| w.squads.get(&ids[at]).is_some_and(|s| !s.role.is_vehicle());
        for (owner, side) in order.into_iter().enumerate() {
            let foe_on_foot = on_foot(&world, 1 - side);
            let config = &setup.sides[side];
            if config.cover == DuelCover::Building {
                let (x, z) = places[owner];
                let house = world.world_buildings.iter().min_by(|a, b| dist_sq(a.x, a.z, x, z).total_cmp(&dist_sq(b.x, b.z, x, z))).map(|b| b.id);
                if !house.is_some_and(|house| world.enter_garrison(ids[side], house)) {
                    return Err(DuelError::NoRoom(side));
                }
            }
            if let Some(sq) = world.squads.get_mut(&ids[side]) {
                // An anti-tank gun holds its fire for a tank unless it is told otherwise.
                sq.prioritize_vehicles &= !foe_on_foot;
            }
        }
        let mut plans = [0usize, 1].map(|side| Plan {
            owner: if turned { 1 - side as PlayerId } else { side as PlayerId },
            advances: false,
            moving: setup.sides[side].moving && setup.sides[side].cover != DuelCover::Building,
            calm: Vec::new(),
            ends: Vec::new(),
        });
        for side in 0..2 {
            let config = &setup.sides[side];
            let offered: Vec<BuffOption> =
                own_buffs(stats, &config.squad).into_iter().chain(outside_buffs(stats, config.army, &config.squad)).collect();
            let mut still = false;
            for buff in offered.iter().filter(|b| config.buffs.contains(&b.key)) {
                still |= buff.still;
                world.switch_on(ids[side], ids[1 - side], buff, &mut plans[side]);
            }
            let Some(sq) = world.squads.get_mut(&ids[side]) else { continue };
            plans[side].moving &= !still;
            let closes = setup.range == DuelRange::ClosingIn && config.cover != DuelCover::Building;
            plans[side].advances = closes && !still && !plans[side].moving && buffs::advances(sq.role);
            let close_up = !sq.role.is_vehicle() && fights_close_up(sq);
            sq.attack_stance = Some(match plans[side].advances {
                true if close_up => AttackStance::SmartCloseIn,
                true => AttackStance::Classic,
                false => AttackStance::StandGround,
            });
            let (x, z) = (sq.x, sq.z);
            if config.cover != DuelCover::Building && config.cover != DuelCover::Open && !sq.role.is_vehicle() {
                let at = (!plans[side].moving).then_some((x, z));
                world.staged_covers.push(StagedCover { squad: ids[side], level: config.cover.level(), at });
            }
        }
        Ok(Self { world, ids, plans, range: setup.range })
    }

    /// One fight with the dice of `seed`.
    fn fight(&self, seed: u64, max_secs: f32, stop: &AtomicBool) -> DuelRound {
        let mut w = self.world.clone();
        // Seeds 0 and 1 are one pair of dice, for the two ways round.
        let dice = seed / 2 + 1;
        w.seed = dice;
        w.rng_state = rng_state_for_seed(dice);
        // Rolls that hang on the tick (an abandoned tank, a dropped gun) differ as well.
        w.tick = dice * 7_919;
        let start = w.tick;
        let full = self.ids.map(|id| w.squads.get(&id).map_or(0.0, Squad::total_hp));
        let mut sides = [RoundSide::default(); 2];
        let mut health = full;
        let mut last_hurt = start;
        let hz = SIM_TICK_HZ as f32;
        let most = (max_secs * hz) as u64;
        let outcome = loop {
            let gone = self.ids.map(|id| lost(w.squads.get(&id)));
            match gone {
                [true, true] => break Outcome::Draw,
                [true, false] => break Outcome::B,
                [false, true] => break Outcome::A,
                _ => {}
            }
            let ran = w.tick - start;
            if ran >= most || (w.tick - last_hurt) as f32 >= STALEMATE_SECS * hz || stop.load(Ordering::Relaxed) {
                break Outcome::Draw;
            }
            self.lead(&mut w, ran);
            w.step();
            self.hold_range(&mut w);
            for shot in &w.last_shots {
                let Some(at) = self.ids.iter().position(|id| Some(*id) == shot.shooter_id) else { continue };
                sides[at].shots += 1;
                sides[at].hits += u32::from(shot.hit);
                sides[at].penetrations += u32::from(shot.hit && shot.penetrated);
            }
            for at in 0..2 {
                let sq = w.squads.get(&self.ids[at]);
                let now = if lost(sq) { 0.0 } else { sq.map_or(0.0, Squad::total_hp) };
                if now < health[at] - 1e-3 {
                    sides[1 - at].damage += health[at] - now;
                    last_hurt = w.tick;
                }
                health[at] = now;
                if let Some(sq) = sq {
                    let pins = sq.suppression_thresholds.pin_activate.max(1e-3);
                    sides[at].peak_suppression = sides[at].peak_suppression.max(sq.suppression / pins);
                    sides[at].suppressed |= sq.suppression_status != SuppressionStatus::Normal;
                    sides[at].pinned |= sq.suppression_status == SuppressionStatus::Pinned;
                }
            }
        };
        for at in 0..2 {
            let sq = w.squads.get(&self.ids[at]).filter(|s| !lost(Some(s)));
            sides[at].models = sq.map_or(0, |s| s.models);
            sides[at].health = sq.map_or(0.0, |s| s.total_hp() / full[at].max(1e-3)).min(1.0);
        }
        DuelRound { seed, outcome, secs: (w.tick - start) as f32 * SIM_DT, sides }
    }

    /// The orders of both sides at `ran` ticks into the fight.
    fn lead(&self, w: &mut SimWorld, ran: u64) {
        for at in 0..2 {
            let (id, foe, plan) = (self.ids[at], self.ids[1 - at], &self.plans[at]);
            let fights = w.squads.get(&id).is_none_or(|s| s.last_combat_tick.is_some());
            if fights {
                for key in &plan.calm {
                    w.end_kit_buff(id, key);
                }
            }
            for (key, _) in plan.ends.iter().filter(|(_, secs)| ran as f32 * SIM_DT >= *secs) {
                w.end_kit_buff(id, key);
            }
            let Some(there) = w.squads.get(&foe).map(|f| (f.x, f.z)) else { continue };
            let Some(sq) = w.squads.get(&id) else { continue };
            if plan.advances && (ran == 0 || (sq.order == crate::OrderKind::None && ran.is_multiple_of(u64::from(SIM_TICK_HZ)))) {
                w.apply_commands(plan.owner, &[SimCommand::AttackSquad { squad_id: id, target_id: foe }]);
            } else if plan.moving && sq.target_pos.is_none() {
                // Back and forth across the enemy's front.
                let (dx, dz) = (sq.x - there.0, sq.z - there.1);
                let far = dx.phypot(dz).max(1.0);
                let side = if sq.z >= there.1 { -STRIDE_M } else { STRIDE_M };
                let (x, z) = (sq.x, there.1 + side.clamp(-far * 0.8, far * 0.8));
                w.apply_commands(plan.owner, &[SimCommand::Move { squad_id: id, x, z, facing: None }]);
            }
        }
    }

    /// Keep the two as far apart as the setup says: who strides to and fro stays on a circle
    /// round the enemy, and nobody is pushed off his place.
    fn hold_range(&self, w: &mut SimWorld) {
        let DuelRange::Fixed(_) = self.range else { return };
        let home = |at: usize| self.world.squads.get(&self.ids[at]).map(|s| (s.x, s.z));
        let (Some(a), Some(b)) = (home(0), home(1)) else { return };
        let apart = dist_sq(a.0, a.1, b.0, b.1).sqrt();
        for (at, home, other) in [(0, a, b), (1, b, a)] {
            let Some(sq) = w.squads.get_mut(&self.ids[at]) else { continue };
            if sq.garrisoned_in.is_some() {
                continue;
            }
            if !self.plans[at].moving {
                (sq.x, sq.z) = home;
                continue;
            }
            let (dx, dz) = (sq.x - other.0, sq.z - other.1);
            let far = dx.phypot(dz);
            if far > 1e-3 {
                (sq.x, sq.z) = (other.0 + dx / far * apart, other.1 + dz / far * apart);
            }
        }
    }
}

/// Whether the unit is out of the fight: wiped out, its gun left behind, or its hull empty.
fn lost(sq: Option<&Squad>) -> bool {
    sq.is_none_or(|s| s.models == 0 || s.abandoned_vehicle)
}

impl SimWorld {
    /// Field the unit of `side` at `at`, fitted out as the setup says and ready to fire.
    fn field_duellist(&mut self, owner: PlayerId, side: &DuelSide, at: (f32, f32), yaw: f32) -> Option<SquadId> {
        let mut bp = side.squad.clone();
        if let Some(crew) = &side.crew {
            (bp.hp_per_model, bp.target_size, bp.models) = (crew.hp_per_model, crew.target_size, crew.models);
            (bp.armor_front, bp.armor_rear) = (crew.armor_front, crew.armor_rear);
        }
        bp.popcap = 0;
        let id = self.spawn_blueprint(owner, bp)?;
        for stem in &side.upgrades {
            self.fit_duellist(id, stem);
        }
        let sq = self.squads.get_mut(&id)?;
        sq.origin_faction = side.army;
        set_veterancy(sq, side.vet);
        heal_fully(sq);
        let standing = sq.models.saturating_sub(side.fallen).max(1);
        sq.models = standing;
        sq.model_hps.truncate(standing as usize);
        sq.current_model_hp = sq.hp_per_model;
        for gun in &side.pickups {
            crate::slot_item_drops::equip_dropped_stem(sq, gun);
        }
        weapon_pickups::lay_down_issued_weapons(sq);
        // The men who still stand keep the squad's guns.
        for gun in &mut sq.slot_weapons {
            gun.carriers = gun.carriers.min(standing);
        }
        sq.slot_weapon_models_seen = standing;
        stand_still(sq);
        (sq.x, sq.z) = at;
        (sq.facing_yaw, sq.turret_yaw) = (yaw, yaw);
        sq.setup_progress = 1.0;
        sq.packup_timer_secs = 0.0;
        self.merge_conscripts(id, side.merged);
        self.recount_weapon_slots(id);
        Some(id)
    }

    /// Put `n` Conscripts in the ranks of `id`, as a merge leaves them.
    fn merge_conscripts(&mut self, id: SquadId, n: u32) {
        if n == 0 {
            return;
        }
        let hp = self.stats.soviet_conscript.hp_per_model;
        let Some(sq) = self.squads.get_mut(&id) else { return };
        let n = (n as usize).min(sq.model_hps.len().saturating_sub(1));
        let native = sq.model_hps.len() - n;
        sq.model_origins = vec![ModelOrigin::Native; native];
        sq.model_origins.extend(std::iter::repeat_n(ModelOrigin::MergedConscript, n));
        for own in &mut sq.model_hps[native..] {
            *own = own.min(hp);
        }
        sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
    }

    /// Fit upgrade `stem` at once and for nothing, along the way a bought one takes.
    fn fit_duellist(&mut self, id: SquadId, stem: &str) {
        let legacy = |stem: &str| {
            let rack = stem.strip_prefix("rack_")?;
            let racks = [SquadUpgrade::Bar, SquadUpgrade::Bazooka, SquadUpgrade::Bren, SquadUpgrade::Piat];
            racks.into_iter().find(|r| retail_slot_loadout(*r).is_some_and(|(gun, _)| gun == rack))
        };
        let quad = quad_halftrack::is_m5_quad_stem(stem).then_some(SquadUpgrade::QuadFifty);
        if let Some(upgrade) = quad.or_else(|| legacy(stem)) {
            if let Some(sq) = self.squads.get_mut(&id) {
                (sq.pending_upgrade, sq.upgrade_remaining_secs) = (Some(upgrade), 0.0);
            }
            self.step_squad_upgrades();
            return;
        }
        if let Some(upgrade) = commander_upgrade_for_kit_stem(stem) {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.pending_commander_upgrade = Some((upgrade, 0.0));
            }
            self.step_commander_upgrades();
            return;
        }
        if crate::BuildingTech::BritishBolsterSquads.retail_blueprint() == stem {
            if let Some(sq) = self.squads.get_mut(&id) {
                add_soldiers(sq, 1);
            }
            return;
        }
        let of_kit = self.squads.get(&id).and_then(|sq| self.squad_kit(sq)).and_then(|kit| kit.upgrade(stem)).cloned();
        if let Some(spec) = of_kit.or_else(|| universal_carrier::uc_upgrade_spec(stem)) {
            self.install_kit_upgrade(id, &spec);
        }
    }

    /// Start `buff` on `id`, dug in and loaded already, and what it does to `foe` on him.
    fn switch_on(&mut self, id: SquadId, foe: SquadId, buff: &BuffOption, plan: &mut Plan) {
        let vet = self.squads.get(&id).map_or(0, |s| s.vet_level);
        if buff.key == buff.parts.first().map_or("", |p| p.key.as_str()) && is_firing_positions_key(&buff.key) {
            self.take_firing_positions(id, &buff.key);
            return;
        }
        let vehicle = self.squads.get(&foe).is_some_and(|s| s.role.is_vehicle());
        let on_foe = buff.foe.iter().filter(|_| vehicle || !buff.foe_vehicles).map(|p| (foe, p));
        for (on, part) in buff.parts.iter().map(|p| (id, p)).chain(on_foe).filter(|(_, p)| vet >= p.vet) {
            let Some(p) = part_of_key(&part.key) else {
                if let Some(gun) = part.gun {
                    self.m72_mount_gun(on, gun);
                }
                continue;
            };
            self.m72_start_part(on, &part.key, &crate::abilities::ability_effects::Part { delay: 0.0, ..*p });
            if part.calm {
                plan.calm.push(part.key.clone());
            }
            if is_army_key(&part.key) && buff.secs > 0.0 {
                plan.ends.push((part.key.clone(), buff.secs));
            }
        }
    }
}

#[cfg(test)]
mod tests;
