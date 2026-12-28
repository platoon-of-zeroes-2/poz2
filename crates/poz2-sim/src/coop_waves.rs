//! Co-op Wave Defense: one team holds its bases against waves of enemies.
//!
//! The rule ([`crate::MatchRules::coop_survival`]) turns any skirmish into a survival match.
//! The defenders are the team the human players are on; the computer players opposite only
//! lend their names and their armies to the waves, and their own orders are ignored
//! ([`SimWorld::coop_withholds_orders`]).
//!
//! A countdown runs to each wave. Clearing the field pays every defender a bonus and cuts the
//! countdown short; a wave that is not beaten in [`WAVE_LIMIT_SECS`] is joined by the next.
//! Waves grow with their number, with the difficulty and with the number of defenders:
//! skirmishers first, then weapon teams with light armor, then medium tanks under indirect
//! fire, and from the fourth on combined arms with heavy tanks and off-map shelling.
//!
//! The defenders win when wave [`CoopSurvival::victory_wave`] is beaten (`0`: the waves never
//! end) and lose with their last base structure. Victory points and Annihilation decide
//! nothing here, and the attackers' own bases cannot be destroyed.
//!
//! Everything follows from the rules, the seed and the state of the world, so peers and
//! replays agree without a single extra message, and a match without the rule neither runs
//! nor hashes any of it.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::sandbox::set_veterancy;
use crate::{
    ActiveGrenade, ArmyStatsDb, BuildingKind, Faction, GrenadePayload, OrderKind, PlayerId,
    SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole, TeamId, TickerKind, UnitBlueprintStats,
    building_obstacle_radius, dist_sq,
};

const HZ: u64 = SIM_TICK_HZ as u64;
/// Waves of a standard match.
pub const DEFAULT_VICTORY_WAVE: u32 = 10;
/// The victory waves a lobby offers; `0` is endless.
pub const VICTORY_WAVE_CHOICES: [u32; 4] = [5, 10, 20, 0];
const MAX_VICTORY_WAVE: u32 = 99;
/// Seconds after which the next wave comes although the last one still stands.
pub const WAVE_LIMIT_SECS: u32 = 240;
/// Enemy squads on the map at once. The rest of a large wave follows as these fall.
pub const MAX_ENEMY_SQUADS: usize = 48;
/// First wave with heavy tanks and off-map shelling.
pub const COMBINED_ARMS_WAVE: u32 = 4;
/// Seconds between the warning of an off-map strike and its first shell.
pub const STRIKE_WARNING_SECS: u32 = 6;
const STRIKE_SHELLS: u8 = 6;
const STRIKE_SPREAD_M: f32 = 11.0;
const STRIKE_BLAST_DM: u16 = 50;
const SHELL_FLIGHT_SECS: f32 = 2.0;
/// Attackers get their orders in turns this many ticks apart.
const ORDER_EVERY_TICKS: u64 = 3 * HZ;
/// An attacker this long on the map who has not fought for [`LOST_CALM_SECS`] is lost
/// somewhere, and leaves so that the wave can end.
const LOST_AFTER_SECS: u64 = 300;
const LOST_CALM_SECS: u64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CoopDifficulty {
    #[default]
    Standard,
    Hard,
    Brutal,
}

impl CoopDifficulty {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Hard, Self::Brutal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Hard => "Hard",
            Self::Brutal => "Brutal",
        }
    }

    /// Size of every wave.
    fn strength(self) -> f32 {
        match self {
            Self::Standard => 1.0,
            Self::Hard => 1.4,
            Self::Brutal => 1.9,
        }
    }

    /// Share of the wave-clear bonus paid out.
    fn bonus(self) -> f32 {
        match self {
            Self::Standard => 1.0,
            Self::Hard => 0.85,
            Self::Brutal => 0.7,
        }
    }

    /// Seconds before the first wave, and between a cleared field and the next.
    fn rest_secs(self) -> (u32, u32) {
        match self {
            Self::Standard => (150, 45),
            Self::Hard => (120, 35),
            Self::Brutal => (90, 25),
        }
    }

    /// Damage of one off-map shell.
    fn shell_damage(self) -> u16 {
        match self {
            Self::Standard => 80,
            Self::Hard => 100,
            Self::Brutal => 120,
        }
    }
}

/// The lobby's wave-defense rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoopSurvival {
    pub difficulty: CoopDifficulty,
    /// The wave whose defeat wins the match; `0` for waves without end.
    pub victory_wave: u32,
}

impl Default for CoopSurvival {
    fn default() -> Self {
        Self { difficulty: CoopDifficulty::Standard, victory_wave: DEFAULT_VICTORY_WAVE }
    }
}

impl CoopSurvival {
    pub fn sanitized(mut self) -> Self {
        self.victory_wave = self.victory_wave.min(MAX_VICTORY_WAVE);
        self
    }
}

/// A squad of a wave that has not reached the map yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Arrival {
    wave: u32,
    owner: PlayerId,
    troop: Troop,
}

/// An off-map strike of the current wave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Strike {
    /// Tick of its first shell.
    tick: u64,
    /// Where it falls, settled when it is announced.
    at: Option<(f32, f32)>,
    shells: u8,
}

/// A wave defense under way. Untouched in every other match.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoopState {
    started: bool,
    defenders: TeamId,
    /// Players the attackers belong to.
    commanders: Vec<PlayerId>,
    /// The last wave sent; `0` before the first.
    pub wave: u32,
    /// Waves beaten so far.
    pub cleared: u32,
    /// Ticks to the next wave.
    countdown: u64,
    /// Attackers on the map: their wave, and when they came.
    attackers: BTreeMap<SquadId, (u32, u64)>,
    arrivals: VecDeque<Arrival>,
    /// Waves not beaten yet.
    open: BTreeSet<u32>,
    strikes: Vec<Strike>,
    /// The victory wave is beaten; whoever plays on meets waves without end.
    won: bool,
    /// State of the director's own dice, apart from the battle's.
    dice: u64,
}

/// What the HUD shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoopStatus {
    pub difficulty: CoopDifficulty,
    pub defenders: TeamId,
    /// The last wave sent; `0` before the first.
    pub wave: u32,
    /// `0` for waves without end.
    pub victory_wave: u32,
    pub cleared: u32,
    /// Seconds to the next wave; `None` once the last one is on the field.
    pub next_wave_secs: Option<u32>,
    /// Enemy squads left, those still on their way included.
    pub enemies: u32,
    /// Seconds until announced off-map shells land.
    pub incoming_secs: Option<u32>,
}

// ---- the waves ---------------------------------------------------------------------------

/// The kinds of squad a wave is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Troop {
    Line,
    Elite,
    MachineGun,
    AtGun,
    Mortar,
    Scout,
    Halftrack,
    AssaultGun,
    MediumTank,
    TankDestroyer,
    HeavyTank,
}

impl Troop {
    /// Its share of a wave's strength; a line squad is 1.
    fn worth(self) -> f32 {
        match self {
            Self::Line => 1.0,
            Self::MachineGun | Self::Mortar => 1.3,
            Self::Elite | Self::AtGun => 1.5,
            Self::Scout | Self::Halftrack => 1.7,
            Self::AssaultGun => 2.8,
            Self::MediumTank => 3.6,
            Self::TankDestroyer => 4.2,
            Self::HeavyTank => 6.5,
        }
    }

    fn blueprint(self, stats: &ArmyStatsDb, faction: Faction) -> UnitBlueprintStats {
        let role = match self {
            Self::Line => SquadRole::LineInfantry,
            Self::Elite => SquadRole::EliteInfantry,
            Self::MachineGun => SquadRole::MachineGun,
            Self::AtGun => SquadRole::AtGun,
            Self::Mortar => SquadRole::Mortar,
            Self::Scout => SquadRole::ScoutVehicle,
            Self::Halftrack => SquadRole::Halftrack,
            Self::AssaultGun => SquadRole::AssaultGun,
            Self::MediumTank => SquadRole::LightTank,
            Self::TankDestroyer => SquadRole::TankDestroyer,
            Self::HeavyTank => {
                return match faction {
                    Faction::Soviet => &stats.soviet_is2,
                    Faction::Wehrmacht => &stats.german_tiger,
                    Faction::UsForces => &stats.aef_pershing,
                    Faction::Okw => &stats.okw_king_tiger,
                    Faction::British => &stats.british_churchill,
                }
                .clone();
            }
        };
        stats.get_for_faction(faction, role).clone()
    }
}

/// The squads of wave `wave` (from 1) against `defenders` players.
fn wave_troops(wave: u32, difficulty: CoopDifficulty, defenders: u32, dice: &mut u64) -> Vec<Troop> {
    use Troop as T;
    // What a wave of this number is about comes first; the rest fills up its strength.
    let (signature, pool): (&[T], &[T]) = match wave {
        0 | 1 => (&[T::Line, T::Line], &[T::Line]),
        2 => (&[T::MachineGun, T::Scout], &[T::Line, T::AtGun, T::Halftrack, T::MachineGun, T::Line]),
        3 => (&[T::MediumTank, T::Mortar], &[T::Line, T::Elite, T::AssaultGun, T::Line, T::Mortar]),
        _ => (
            &[T::HeavyTank, T::Elite, T::Mortar],
            &[
                T::Line, T::MediumTank, T::Elite, T::AtGun, T::TankDestroyer, T::Line, T::MachineGun,
                T::AssaultGun, T::Elite, T::Mortar,
            ],
        ),
    };
    let players = defenders.max(1) as f32;
    // 3, 5, 8 and 13 line squads' worth for one defender, then 2.5 more each wave.
    let base = match wave {
        0 | 1 => 3.0,
        2 => 5.0,
        3 => 8.0,
        n => 13.0 + 2.5 * (n - COMBINED_ARMS_WAVE) as f32,
    };
    let mut left = base * difficulty.strength() * players;
    let mut out = Vec::new();
    for _ in 0..defenders.max(1).div_ceil(2) {
        for &troop in signature {
            out.push(troop);
            left -= troop.worth();
        }
    }
    let mut at = roll(dice) as usize % pool.len();
    let mut skipped = 0;
    while skipped < pool.len() {
        let troop = pool[at % pool.len()];
        at += 1;
        if troop.worth() <= left {
            out.push(troop);
            left -= troop.worth();
            skipped = 0;
        } else {
            skipped += 1;
        }
    }
    out
}

/// Veterancy the squads of `wave` come with.
fn wave_veterancy(wave: u32, difficulty: CoopDifficulty) -> u8 {
    let late = wave.saturating_sub(COMBINED_ARMS_WAVE) / 3;
    (late + u32::from(difficulty == CoopDifficulty::Brutal && wave >= COMBINED_ARMS_WAVE)).min(5) as u8
}

/// Manpower, munitions and fuel each defender gets for beating `wave`.
pub fn wave_bonus(wave: u32, difficulty: CoopDifficulty) -> (f32, f32, f32) {
    let n = wave.min(20) as f32;
    let share = difficulty.bonus();
    (((180.0 + 20.0 * n) * share).round(), ((30.0 + 6.0 * n) * share).round(), ((15.0 + 5.0 * n) * share).round())
}

/// `splitmix64`.
fn roll(dice: &mut u64) -> u64 {
    *dice = dice.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *dice;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) >> 1
}

/// A roll between -1 and 1.
fn swing(dice: &mut u64) -> f32 {
    (roll(dice) % 2001) as f32 / 1000.0 - 1.0
}

// ---- the director ------------------------------------------------------------------------

impl SimWorld {
    /// The defending team and the players whose armies attack.
    fn coop_sides(&self) -> (TeamId, Vec<PlayerId>) {
        let human_on = |team: TeamId| self.players.iter().any(|p| p.team == team && !self.computer_players.contains(&p.id));
        let defenders = TeamId::from(!human_on(0) && human_on(1));
        let of = |computers: bool| -> Vec<PlayerId> {
            let enemy = self.players.iter().filter(|p| p.team != defenders);
            enemy.filter(|p| !computers || self.computer_players.contains(&p.id)).map(|p| p.id).collect()
        };
        let computers = of(true);
        (defenders, if computers.is_empty() { of(false) } else { computers })
    }

    /// Whether `player_id` only lends its army to the waves, and so commands nothing.
    pub(crate) fn coop_withholds_orders(&self, player_id: PlayerId) -> bool {
        self.rules.coop_survival.is_some() && self.coop_sides().1.contains(&player_id)
    }

    /// The state of the wave defense, or `None` in any other match.
    pub fn coop_status(&self) -> Option<CoopStatus> {
        let rule = self.rules.coop_survival?;
        let c = &self.coop;
        let secs = |ticks: u64| ticks.div_ceil(HZ) as u32;
        let first = u64::from(rule.difficulty.rest_secs().0) * HZ;
        let incoming = c.strikes.iter().filter(|s| s.at.is_some()).map(|s| s.tick.saturating_sub(self.tick)).min();
        Some(CoopStatus {
            difficulty: rule.difficulty,
            defenders: if c.started { c.defenders } else { self.coop_sides().0 },
            wave: c.wave,
            victory_wave: rule.victory_wave,
            cleared: c.cleared,
            next_wave_secs: match c.started {
                true => (!self.coop_last_wave_sent()).then(|| secs(c.countdown)),
                false => Some(secs(first)),
            },
            enemies: (c.attackers.len() + c.arrivals.len()) as u32,
            incoming_secs: incoming.map(secs),
        })
    }

    /// No wave follows the one on the field.
    fn coop_last_wave_sent(&self) -> bool {
        let last = self.rules.coop_survival.map_or(0, |r| r.victory_wave);
        last > 0 && !self.coop.won && self.coop.wave >= last
    }

    /// The first tick: take the attackers' opening squads off the field.
    fn start_coop_waves(&mut self, rule: CoopSurvival) {
        let (defenders, commanders) = self.coop_sides();
        let idle: Vec<SquadId> =
            self.squads.values().filter(|s| commanders.contains(&s.owner)).map(|s| s.id).collect();
        for id in idle {
            self.take_squad_off_the_map(id);
        }
        self.coop = CoopState {
            started: true,
            defenders,
            commanders,
            countdown: u64::from(rule.difficulty.rest_secs().0) * HZ,
            dice: self.seed ^ 0x434f_4f50_5741_5645, // "COOPWAVE"
            ..CoopState::default()
        };
    }

    /// End of a tick: count the fallen, pay for beaten waves, send the next one.
    pub(crate) fn step_coop_waves(&mut self) {
        let Some(rule) = self.rules.coop_survival else {
            return;
        };
        if !self.coop.started {
            self.start_coop_waves(rule);
        }
        self.keep_wave_bases_standing();
        self.count_coop_attackers();
        self.settle_beaten_waves(rule);
        if self.winner_team.is_some() && !self.continue_after_victory {
            return;
        }
        if !self.coop.commanders.is_empty() && !self.coop_last_wave_sent() {
            if self.coop.open.is_empty() && self.coop.wave > 0 {
                self.coop.countdown = self.coop.countdown.min(u64::from(rule.difficulty.rest_secs().1) * HZ);
            }
            self.coop.countdown = self.coop.countdown.saturating_sub(1);
            if self.coop.countdown == 0 {
                self.send_wave(rule);
            }
        }
        self.bring_in_arrivals(rule);
        self.direct_attackers();
        self.step_coop_strikes(rule);
    }

    /// The attackers' headquarters are out of the match: nothing there falls, and the match
    /// is never won by what happens to them.
    fn keep_wave_bases_standing(&mut self) {
        let commanders = &self.coop.commanders;
        for b in self.buildings.iter_mut().filter(|b| commanders.contains(&b.owner)) {
            b.hp = b.max_hp;
        }
        // One blow may still have felled a headquarters before it was made good.
        let all_waves = self.players.iter().all(|p| p.team == self.coop.defenders || commanders.contains(&p.id));
        if self.winner_team == Some(self.coop.defenders) && !self.coop.won && all_waves {
            self.winner_team = None;
        }
    }

    fn count_coop_attackers(&mut self) {
        let (tick, defenders) = (self.tick, self.coop.defenders);
        let mut lost = Vec::new();
        let squads = &self.squads;
        self.coop.attackers.retain(|id, &mut (_, since)| {
            let Some(sq) = squads.get(id) else { return false };
            if sq.models == 0 || sq.team == defenders || sq.abandoned_vehicle {
                return false;
            }
            let fought = sq.last_combat_tick.unwrap_or(0).max(since);
            if tick > since + LOST_AFTER_SECS * HZ && tick > fought + LOST_CALM_SECS * HZ {
                lost.push(*id);
                return false;
            }
            true
        });
        for id in lost {
            self.take_squad_off_the_map(id);
        }
        // A gun they crewed again or a crew that bailed out fights on with the latest wave.
        let c = &self.coop;
        if c.wave > 0 {
            let wave = c.open.last().copied().unwrap_or(c.wave);
            let joined: Vec<SquadId> = self
                .squads
                .values()
                .filter(|s| s.models > 0 && !s.abandoned_vehicle && c.commanders.contains(&s.owner))
                .map(|s| s.id)
                .filter(|id| !c.attackers.contains_key(id))
                .collect();
            self.coop.attackers.extend(joined.into_iter().map(|id| (id, (wave, tick))));
        }
    }

    fn settle_beaten_waves(&mut self, rule: CoopSurvival) {
        let c = &self.coop;
        let beaten: Vec<u32> = c
            .open
            .iter()
            .copied()
            .filter(|w| c.attackers.values().all(|(of, _)| of != w) && c.arrivals.iter().all(|a| a.wave != *w))
            .collect();
        let defenders = c.defenders;
        for wave in beaten {
            self.coop.open.remove(&wave);
            self.coop.cleared += 1;
            let (mp, mun, fuel) = wave_bonus(wave, rule.difficulty);
            let mut at = Vec::new();
            for p in self.players.iter_mut().filter(|p| p.team == defenders) {
                p.resources.manpower += mp;
                p.resources.munitions += mun;
                p.resources.fuel += fuel;
                at.push((p.hq_x, p.hq_z));
            }
            for (x, z) in at {
                self.push_ticker(x, z, format!("WAVE {wave} CLEARED! +{mp:.0} MP +{mun:.0} MUN +{fuel:.0} FUEL"), TickerKind::Xp);
            }
        }
        if self.coop_last_wave_sent() && self.coop.open.is_empty() && self.winner_team.is_none() {
            self.coop.won = true;
            self.coop.countdown = u64::from(rule.difficulty.rest_secs().1) * HZ;
            self.winner_team = Some(defenders);
        }
    }

    fn send_wave(&mut self, rule: CoopSurvival) {
        let wave = self.coop.wave + 1;
        let defenders = self.players.iter().filter(|p| p.team == self.coop.defenders).count() as u32;
        let mut dice = self.coop.dice;
        let troops = wave_troops(wave, rule.difficulty, defenders, &mut dice);
        let commanders = self.coop.commanders.clone();
        for (i, troop) in troops.into_iter().enumerate() {
            let owner = commanders[i % commanders.len()];
            self.coop.arrivals.push_back(Arrival { wave, owner, troop });
        }
        if wave >= COMBINED_ARMS_WAVE {
            let strikes = (1 + (wave - COMBINED_ARMS_WAVE) / 3).min(3) + defenders / 2;
            for _ in 0..strikes {
                // Somewhere in the first minute and a half of the fight.
                let wait = u64::from(STRIKE_WARNING_SECS) + 15 + roll(&mut dice) % 75;
                self.coop.strikes.push(Strike { tick: self.tick + wait * HZ, at: None, shells: STRIKE_SHELLS });
            }
        }
        self.coop.dice = dice;
        self.coop.wave = wave;
        self.coop.open.insert(wave);
        self.coop.countdown = u64::from(WAVE_LIMIT_SECS) * HZ;
    }

    /// Let the next squads of the queue onto the map, one a commander every half second.
    fn bring_in_arrivals(&mut self, rule: CoopSurvival) {
        if !self.tick.is_multiple_of(HZ / 2) {
            return;
        }
        for _ in 0..self.coop.commanders.len() {
            if self.coop.attackers.len() >= MAX_ENEMY_SQUADS {
                return;
            }
            let Some(Arrival { wave, owner, troop }) = self.coop.arrivals.pop_front() else {
                return;
            };
            let Some(faction) = self.players.get(usize::from(owner)).map(|p| p.faction) else {
                continue;
            };
            let bp = troop.blueprint(&self.stats, faction);
            let at = self.offmap_entry_point(owner);
            let Some(id) = self.field_free_unit(owner, faction, bp, at) else {
                continue;
            };
            if let Some(sq) = self.squads.get_mut(&id) {
                set_veterancy(sq, wave_veterancy(wave, rule.difficulty));
            }
            self.coop.attackers.insert(id, (wave, self.tick));
            self.send_attacker(id);
        }
    }

    /// Idle attackers go for the bases again.
    fn direct_attackers(&mut self) {
        let tick = self.tick;
        let turn: Vec<SquadId> = self
            .coop
            .attackers
            .keys()
            .copied()
            .filter(|id| (tick + u64::from(*id)).is_multiple_of(ORDER_EVERY_TICKS))
            .filter(|id| {
                self.squads
                    .get(id)
                    .is_some_and(|s| s.order == OrderKind::None && s.target_pos.is_none() && !s.retreating)
            })
            .collect();
        for id in turn {
            self.send_attacker(id);
        }
    }

    /// Order an attack-move to a point in reach of the nearest base structure still standing.
    fn send_attacker(&mut self, id: SquadId) {
        let Some(sq) = self.squads.get(&id) else { return };
        let (owner, x, z) = (sq.owner, sq.x, sq.z);
        let lane = self.coop.commanders.iter().position(|c| *c == owner).unwrap_or(0);
        let defenders: Vec<PlayerId> =
            self.players.iter().filter(|p| p.team == self.coop.defenders).map(|p| p.id).collect();
        // Each commander goes for his own opposite number first, then for whoever is left.
        let mine = defenders.get(lane % defenders.len().max(1)).copied();
        let Some(target) = self
            .buildings
            .iter()
            .filter(|b| b.team == self.coop.defenders && b.hp > 0.0 && b.kind != BuildingKind::BaseBunker)
            .min_by(|a, b| {
                let rank = |t: &crate::PlacedBuilding| (Some(t.owner) != mine, dist_sq(t.x, t.z, x, z));
                let (a, b) = (rank(a), rank(b));
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
            })
        else {
            return;
        };
        let reach = sq.vet_weapon_range_far();
        let stand_off = match sq.role {
            // Behind its minimum range.
            SquadRole::Mortar => (reach * 0.75).max(30.0),
            _ => reach * 0.7,
        };
        let stand_off = stand_off.max(building_obstacle_radius(target.kind) + 6.0);
        let gap = dist_sq(target.x, target.z, x, z).sqrt();
        if gap <= stand_off + 4.0 {
            return;
        }
        // The squads of a wave fan out over sixty degrees of the way they come.
        let fan = ((id % 7) as f32 - 3.0) * 0.17;
        let bearing = (x - target.x).patan2(z - target.z) + fan;
        let (tx, tz) =
            self.clamp_to_playable(target.x + bearing.psin() * stand_off, target.z + bearing.pcos() * stand_off);
        self.bake_house_nav();
        self.apply_each_command(owner, &[SimCommand::AttackMove { squad_id: id, x: tx, z: tz }]);
    }

    fn step_coop_strikes(&mut self, rule: CoopSurvival) {
        if self.coop.strikes.is_empty() {
            return;
        }
        let warning = u64::from(STRIKE_WARNING_SECS) * HZ;
        let mut strikes = std::mem::take(&mut self.coop.strikes);
        let mut dice = self.coop.dice;
        for strike in &mut strikes {
            if strike.at.is_none() && self.tick + warning >= strike.tick {
                strike.at = self.strike_target(&mut dice);
                let Some((x, z)) = strike.at else {
                    strike.shells = 0;
                    continue;
                };
                self.push_ticker(x, z, "INCOMING ARTILLERY!", TickerKind::Critical);
                if let Some(t) = self.tickers.last_mut() {
                    t.remaining_secs = STRIKE_WARNING_SECS as f32;
                    t.always_visible_through_fow = true;
                }
            }
            // One shell every half second.
            let Some((x, z)) = strike.at.filter(|_| {
                self.tick >= strike.tick && (self.tick - strike.tick).is_multiple_of(HZ / 2)
            }) else {
                continue;
            };
            strike.shells = strike.shells.saturating_sub(1);
            let to = (x + swing(&mut dice) * STRIKE_SPREAD_M, z + swing(&mut dice) * STRIKE_SPREAD_M);
            self.drop_shell(rule, to);
        }
        strikes.retain(|s| s.shells > 0);
        self.coop.strikes = strikes;
        self.coop.dice = dice;
    }

    /// A strike falls on a defending squad outside a vehicle, or on a base when there is none.
    fn strike_target(&self, dice: &mut u64) -> Option<(f32, f32)> {
        let team = self.coop.defenders;
        let mut at: Vec<(f32, f32)> =
            self.squads.values().filter(|s| s.team == team && s.models > 0 && s.boarded_in.is_none()).map(|s| (s.x, s.z)).collect();
        if at.is_empty() {
            at = self.buildings.iter().filter(|b| b.team == team && b.hp > 0.0).map(|b| (b.x, b.z)).collect();
        }
        let n = at.len();
        (n > 0).then(|| at[roll(dice) as usize % n])
    }

    fn drop_shell(&mut self, rule: CoopSurvival, (x, z): (f32, f32)) {
        let Some(&owner) = self.coop.commanders.first() else { return };
        let from = self.players.get(usize::from(owner)).map_or((x, z), |p| (p.hq_x, p.hq_z));
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.grenades.push(ActiveGrenade {
            id,
            owner_team: 1 - self.coop.defenders,
            start_x: from.0,
            start_z: from.1,
            target_x: x,
            target_z: z,
            fuse_total: SHELL_FLIGHT_SECS,
            fuse_remaining: SHELL_FLIGHT_SECS,
            payload: GrenadePayload::Shell { radius_dm: STRIKE_BLAST_DM, damage: rule.difficulty.shell_damage() },
            source_player: owner,
            source_name: "Off-map artillery".to_string(),
            source_role: SquadRole::Mortar,
            source_mortar: true,
            source_squad: None,
        });
    }

    /// Lockstep words of the wave defense; none without the rule.
    pub(crate) fn coop_hash_words(&self) -> Vec<u64> {
        let Some(rule) = self.rules.coop_survival else {
            return Vec::new();
        };
        let c = &self.coop;
        let mut out = vec![
            0x434f_4f50 | (rule.difficulty as u64) << 32 | u64::from(rule.victory_wave) << 40,
            u64::from(c.wave) | u64::from(c.cleared) << 32,
            u64::from(c.started) | u64::from(c.won) << 1 | u64::from(c.defenders) << 2,
            c.countdown,
            c.dice,
        ];
        out.extend(c.commanders.iter().map(|p| u64::from(*p)));
        out.extend(c.open.iter().map(|w| u64::from(*w)));
        for (id, (wave, since)) in &c.attackers {
            out.extend([u64::from(*id) | u64::from(*wave) << 32, *since]);
        }
        out.extend(c.arrivals.iter().map(|a| u64::from(a.wave) | u64::from(a.owner) << 32 | (a.troop as u64) << 40));
        for s in &c.strikes {
            let (x, z) = s.at.unwrap_or((f32::MAX, f32::MAX));
            out.extend([s.tick, u64::from(s.shells), u64::from(x.to_bits()) << 32 | u64::from(z.to_bits())]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MatchRules, MatchSetup, PlayerController, TacticalAiController, VictoryMode, gameplay_tests};
    use poz2_map::{MapPoint, ScenarioMap};

    /// Flat ground with `per_side` starts in the west and in the east.
    fn field(per_side: usize) -> ScenarioMap {
        let mut map = gameplay_tests::test_map(false);
        map.cover.width = 128;
        map.cover.height = 128;
        map.cover.cells = vec![0; 128 * 128];
        map.info.max_players = per_side as u32 * 2;
        let point = |x: f32, y: f32, owner_id: i32, name: &str| MapPoint { x, y, owner_id, ebp_name: name.into() };
        let mut points = Vec::new();
        for side in 0..2 {
            for i in 0..per_side {
                let z = (i as f32 + 0.5) * 220.0 / per_side as f32 - 110.0;
                points.push(point(if side == 0 { -95.0 } else { 95.0 }, z, (side * per_side + i) as i32, "starting_position"));
            }
        }
        points.push(point(0.0, 0.0, -1, "victory_point"));
        map.info.points = points;
        map
    }

    const ALLIES: [Faction; 4] = [Faction::Soviet, Faction::UsForces, Faction::British, Faction::Soviet];
    const AXIS: [Faction; 4] = [Faction::Wehrmacht, Faction::Okw, Faction::Wehrmacht, Faction::Okw];

    fn match_with(per_side: usize, seed: u64, rules: &MatchRules) -> SimWorld {
        let side = |team: TeamId, army: &[Faction]| army[..per_side].iter().map(|f| (team, *f)).collect::<Vec<_>>();
        let players = [side(0, &ALLIES), side(1, &AXIS)].concat();
        let mut w = SimWorld::from_map_with_rules(field(per_side), ArmyStatsDb::defaults(), &MatchSetup { seed, players }, rules);
        w.set_computer_players(per_side as u8..per_side as u8 * 2);
        w
    }

    fn rules(difficulty: CoopDifficulty, victory_wave: u32) -> MatchRules {
        MatchRules { coop_survival: Some(CoopSurvival { difficulty, victory_wave }), ..MatchRules::default() }
    }

    fn defense(per_side: usize, seed: u64) -> SimWorld {
        match_with(per_side, seed, &rules(CoopDifficulty::Standard, 10))
    }

    fn steps(w: &mut SimWorld, n: u64) {
        for _ in 0..n {
            w.step();
        }
    }

    /// Step to the next wave, or past its last arrival.
    fn to_next_wave(w: &mut SimWorld) {
        w.coop.countdown = w.coop.countdown.min(1);
        w.step();
    }

    fn wipe_attackers(w: &mut SimWorld) {
        w.coop.arrivals.clear();
        for id in w.coop.attackers.keys().copied().collect::<Vec<_>>() {
            w.take_squad_off_the_map(id);
        }
    }

    #[test]
    fn waves_escalate_from_skirmishers_to_heavy_armor_without_end() {
        use Troop as T;
        for difficulty in CoopDifficulty::ALL {
            let wave = |n: u32, players: u32| wave_troops(n, difficulty, players, &mut 42);
            let worth = |t: &[Troop]| t.iter().map(|t| t.worth()).sum::<f32>();
            assert!(wave(1, 1).iter().all(|t| *t == T::Line));
            let second = wave(2, 1);
            assert!(second.contains(&T::MachineGun) && second.contains(&T::Scout));
            assert!(second.iter().all(|t| !matches!(t, T::MediumTank | T::HeavyTank)));
            let third = wave(3, 1);
            assert!(third.contains(&T::MediumTank) && third.contains(&T::Mortar) && !third.contains(&T::HeavyTank));
            for n in COMBINED_ARMS_WAVE..30 {
                let troops = wave(n, 1);
                assert!(troops.contains(&T::HeavyTank) && troops.contains(&T::Elite), "wave {n}");
                assert!(worth(&troops) > worth(&wave(n - 1, 1)), "{difficulty:?} wave {n} is no stronger");
            }
            for n in 1..12 {
                assert!(worth(&wave(n, 4)) > 2.5 * worth(&wave(n, 1)), "four defenders meet more, wave {n}");
            }
        }
        let strength = |d| wave_troops(6, d, 2, &mut 1).iter().map(|t| t.worth()).sum::<f32>();
        assert!(strength(CoopDifficulty::Standard) < strength(CoopDifficulty::Hard));
        assert!(strength(CoopDifficulty::Hard) < strength(CoopDifficulty::Brutal));
        assert!(wave_veterancy(3, CoopDifficulty::Brutal) == 0 && wave_veterancy(40, CoopDifficulty::Standard) == 5);
    }

    #[test]
    fn a_wave_comes_fights_and_pays_when_it_is_beaten() {
        let mut w = defense(1, 3);
        let before = w.coop_status().unwrap();
        assert_eq!((before.wave, before.next_wave_secs, before.defenders), (0, Some(150), 0));
        w.step();
        assert!(w.squads.values().all(|s| s.owner == 0), "the attackers' opening squads are gone");
        assert_eq!(w.players[1].popcap_used, 0);
        steps(&mut w, 150 * HZ - 2);
        assert_eq!(w.coop_status().unwrap().wave, 0);
        steps(&mut w, 1);
        let status = w.coop_status().unwrap();
        assert_eq!((status.wave, status.next_wave_secs), (1, Some(WAVE_LIMIT_SECS)));
        assert_eq!(status.enemies, 3);
        // They arrive and come closer without a single order from the computer player.
        steps(&mut w, 8 * HZ);
        assert_eq!((w.coop.arrivals.len(), w.coop.attackers.len()), (0, 3));
        let gap = |w: &SimWorld| -> f32 {
            let hq = (w.players[0].hq_x, w.players[0].hq_z);
            w.coop.attackers.keys().map(|id| dist_sq(w.squads[id].x, w.squads[id].z, hq.0, hq.1).sqrt()).fold(0.0, f32::max)
        };
        let far = gap(&w);
        steps(&mut w, 12 * HZ);
        assert!(gap(&w) < far - 15.0, "{} from {far}", gap(&w));
        // Beaten: the bonus is paid once and the countdown falls to the rest.
        wipe_attackers(&mut w);
        let bank = w.players[0].resources.clone();
        w.step();
        let status = w.coop_status().unwrap();
        assert_eq!((status.cleared, status.enemies, status.next_wave_secs), (1, 0, Some(45)));
        let (mp, mun, fuel) = wave_bonus(1, CoopDifficulty::Standard);
        let now = w.players[0].resources.clone();
        assert!(now.manpower >= bank.manpower + mp && now.munitions >= bank.munitions + mun && now.fuel >= bank.fuel + fuel);
        w.step();
        assert!(w.players[0].resources.manpower < now.manpower + 5.0, "paid once");
    }

    #[test]
    fn an_unbeaten_wave_is_joined_by_the_next() {
        let mut w = defense(1, 5);
        w.step();
        to_next_wave(&mut w);
        to_next_wave(&mut w);
        let status = w.coop_status().unwrap();
        assert_eq!((status.wave, status.cleared, w.coop.open.len()), (2, 0, 2));
    }

    #[test]
    fn beating_the_last_wave_wins_and_endless_never_does() {
        for (last, wins) in [(2, true), (0, false)] {
            let mut w = match_with(1, 11, &rules(CoopDifficulty::Standard, last));
            w.step();
            for _ in 0..2 {
                assert_eq!(w.winner_team, None);
                to_next_wave(&mut w);
                steps(&mut w, 6 * HZ);
                wipe_attackers(&mut w);
                w.step();
            }
            assert_eq!(w.winner_team, wins.then_some(0), "victory wave {last}");
            assert!(w.coop_status().unwrap().next_wave_secs.is_some(), "whoever plays on meets more");
        }
        let mut w = match_with(1, 11, &rules(CoopDifficulty::Standard, 1));
        w.step();
        to_next_wave(&mut w);
        assert_eq!(w.coop_status().unwrap().next_wave_secs, None, "nothing follows the last wave");
    }

    #[test]
    fn the_defenders_lose_with_their_last_building_and_the_attackers_base_stands() {
        let mut w = defense(1, 9);
        w.step();
        let foe_hq = w.buildings.iter().find(|b| b.owner == 1).unwrap().id;
        w.apply_building_damage(&[(foe_hq, 1.0e6)]);
        w.step_coop_waves();
        let hq = w.buildings.iter().find(|b| b.owner == 1 && b.kind == BuildingKind::Hq).unwrap();
        assert_eq!((hq.hp, w.winner_team), (hq.max_hp, None));
        // Every victory point in enemy hands costs nothing.
        for p in &mut w.points {
            p.owner_team = Some(1);
        }
        let tickets = w.team_vp;
        steps(&mut w, 80);
        assert_eq!(w.team_vp, tickets);
        for b in w.buildings.iter().filter(|b| b.team == 0).map(|b| b.id).collect::<Vec<_>>() {
            w.apply_building_damage(&[(b, 1.0e6)]);
        }
        w.step();
        assert_eq!(w.winner_team, Some(1));
    }

    #[test]
    fn annihilation_does_not_decide_a_wave_defense() {
        let mut w = match_with(1, 2, &MatchRules { victory_mode: VictoryMode::Annihilation, ..rules(CoopDifficulty::Hard, 5) });
        steps(&mut w, 20);
        assert_eq!(w.winner_team, None);
    }

    #[test]
    fn heavy_waves_bring_announced_shelling() {
        let mut w = defense(1, 21);
        w.step();
        w.coop.wave = COMBINED_ARMS_WAVE - 1;
        to_next_wave(&mut w);
        assert_eq!(w.coop.strikes.len(), 1);
        let first = w.coop.strikes[0].tick;
        while w.tick < first {
            assert!(w.grenades.iter().all(|g| g.source_name != "Off-map artillery"));
            w.step();
            let warned = w.tick + u64::from(STRIKE_WARNING_SECS) * HZ >= first && w.tick < first;
            if warned {
                assert!(w.coop_status().unwrap().incoming_secs.is_some());
            }
        }
        assert!(w.grenades.iter().any(|g| g.source_name == "Off-map artillery" && g.owner_team == 1));
        steps(&mut w, 6 * HZ);
        assert!(w.coop.strikes.is_empty());
    }

    /// The same seed and orders give the same match, tick by tick, for one to four
    /// defenders with the computer at the controls of everybody.
    #[test]
    fn two_runs_agree_for_one_to_four_defenders() {
        for per_side in 1..=4 {
            let run = || {
                let mut w = match_with(per_side, 77, &rules(CoopDifficulty::Hard, 10));
                let mut ais: Vec<_> = (0..per_side * 2).map(|_| TacticalAiController::new("AI", 0.8)).collect();
                let mut hashes = Vec::new();
                // Four waves in as many minutes.
                for tick in 0..(4 * 60 * HZ) {
                    if tick % (55 * HZ) == 20 * HZ {
                        w.coop.countdown = 1;
                    }
                    for (pid, ai) in ais.iter_mut().enumerate() {
                        let orders = ai.decide(&w.observe(pid as u8));
                        w.apply_commands(pid as u8, &orders);
                    }
                    w.step();
                    if tick % 64 == 0 {
                        hashes.push(w.state_hash());
                    }
                }
                (hashes, w)
            };
            let ((a, w), (b, _)) = (run(), run());
            assert_eq!(a, b, "{per_side} defenders");
            let status = w.coop_status().unwrap();
            assert!(status.wave >= 4 || w.winner_team.is_some(), "{per_side}: {status:?}");
            assert!(w.coop.attackers.len() <= MAX_ENEMY_SQUADS);
            // Whatever is on the attackers' side came with a wave.
            let strays: Vec<_> = w
                .squads
                .values()
                .filter(|s| s.team == 1 && !s.abandoned_vehicle && !w.coop.attackers.contains_key(&s.id))
                .map(|s| (s.id, &s.display_name, s.models, s.order, s.x, s.z))
                .collect();
            assert!(strays.is_empty(), "{per_side}: {strays:?}");
        }
    }

    #[test]
    fn a_saved_wave_defense_goes_on_as_it_was() {
        let mut w = defense(2, 31);
        w.step();
        to_next_wave(&mut w);
        steps(&mut w, 40);
        let mut again = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
        assert_eq!(again.coop, w.coop);
        for _ in 0..200 {
            w.step();
            again.step();
        }
        assert_eq!(again.state_hash(), w.state_hash());
    }

    #[test]
    fn a_match_without_the_rule_is_untouched() {
        for victory_mode in [VictoryMode::default(), VictoryMode::Annihilation] {
            let mut w = match_with(2, 13, &MatchRules { victory_mode, ..MatchRules::default() });
            let squads = w.squads.len();
            steps(&mut w, 100);
            assert_eq!(w.squads.len(), squads);
            assert_eq!((&w.coop, w.coop_status()), (&CoopState::default(), None));
            assert!(w.coop_hash_words().is_empty() && w.sandbox_hash_words().is_empty());
            assert!((0..4).all(|p| !w.coop_withholds_orders(p) && !w.sandbox_withholds_orders(p)));
        }
        // Rules from before there were waves load, and default rules are saved as before.
        let saved = serde_json::to_string(&MatchRules::default()).unwrap();
        assert!(!saved.contains("coop_survival"));
        let on = rules(CoopDifficulty::Brutal, 0);
        assert_eq!(serde_json::from_str::<MatchRules>(&serde_json::to_string(&on).unwrap()).unwrap(), on);
        assert_eq!(rules(CoopDifficulty::Hard, 5000).sanitized().coop_survival.unwrap().victory_wave, 99);
    }

    #[test]
    fn the_humans_defend_whichever_side_they_are_on() {
        let mut w = defense(1, 1);
        w.set_computer_players([0]);
        assert_eq!(w.coop_sides(), (1, vec![0]));
        assert!(w.coop_withholds_orders(0) && !w.coop_withholds_orders(1));
        // With nobody but computers (a soak test) the first team defends.
        w.set_computer_players([0, 1]);
        assert_eq!(w.coop_sides(), (0, vec![1]));
        w.set_computer_players([]);
        assert_eq!(w.coop_sides(), (0, vec![1]));
    }
}
