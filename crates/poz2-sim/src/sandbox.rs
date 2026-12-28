//! The offline Sandbox: a unit spawner, practice cheats and the live matchup inspector.
//!
//! A match is a sandbox when its host says so ([`crate::MatchRules::sandbox_mode`]). Every
//! tool goes through [`SimWorld::sandbox_apply`], which asks where the match is played
//! ([`SandboxVenue`]) and refuses anywhere but in an offline game. The tools are deliberately
//! not [`crate::SimCommand`]s: nothing here can be sent to another player or be read from a
//! recording, so no peer can cheat by asking.
//!
//! The inspector ([`SimWorld::matchup`]) reads the same numbers the combat step rolls with:
//! the weapon's range curves, veterancy, cover, suppression, movement and facing armor.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::protocol::RETAIL_ROSTER;
use crate::stats::{WeaponStats, clamp_shot_distance};
use crate::{
    ArmyStatsDb, BunkerUpgrade, CoverLevel, Faction, FieldDefense, FieldDefenseKind, OrderKind,
    PINNED_ACCURACY_MULT, PINNED_FIRE_RATE_MULT, PlayerId, SIM_DT, SUPPRESSED_ACCURACY_MULT,
    SUPPRESSED_COOLDOWN_MULT, SimWorld, Squad, SquadId, SquadRole, SuppressionState, TeamId,
    TickerKind, UnitBlueprintStats, VetRankModifiers, building_obstacle_radius, combat,
    deflection_chip_damage, dist_sq, garrison_shell_damage_mult, is_rear_armor_hit,
    penetration_ratio, slot_weapon_carriers, squads,
};

/// Manpower, munitions and fuel of one "Resources" press.
pub const SANDBOX_GRANT: (f32, f32, f32) = (500.0, 200.0, 100.0);
/// What "Fill Max" fills the bank to.
pub const SANDBOX_FULL_BANK: (f32, f32, f32) = (5000.0, 2000.0, 1000.0);
/// The highest veterancy the tool offers; armies with three ranks stop at three.
pub const SANDBOX_MAX_VET: u8 = 5;
/// Free ground kept round a spawned vehicle or emplacement, and round a foot squad (m).
const VEHICLE_ROOM_M: f32 = 6.0;
const FOOT_ROOM_M: f32 = 3.0;
/// Shares of a work's build progress an engineer still has to finish under Instant
/// Production, so that it is completed the ordinary way, with everything that brings.
const ALMOST_BUILT: f32 = 0.995;

/// Where a match is being played, as far as cheats are concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxVenue {
    /// One machine, no peers.
    Offline,
    /// Host or client of a networked match, players and spectators alike.
    Networked,
    /// Watching a recording.
    Replay,
}

/// Why a sandbox tool did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxRefusal {
    /// The match was not started with the sandbox rule.
    RuleOff,
    /// Networked matches never have a sandbox.
    Networked,
    /// A recording cannot be changed.
    Replay,
    UnknownUnit,
    /// Nobody plays the wanted side.
    NoSuchOwner,
    /// No squad of the selection is still alive.
    NothingSelected,
    /// The point is outside the map.
    OffMap,
}

impl SandboxRefusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::RuleOff => "This match is not a sandbox",
            Self::Networked => "The sandbox is for offline matches only",
            Self::Replay => "A replay cannot be changed",
            Self::UnknownUnit => "No such unit",
            Self::NoSuchOwner => "Nobody plays that side in this match",
            Self::NothingSelected => "Select a squad first",
            Self::OffMap => "Point at the battlefield first",
        }
    }
}

/// Whose unit is spawned, seen from the player at the controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SandboxOwner {
    #[default]
    Player,
    Enemy,
    Ally,
}

impl SandboxOwner {
    pub const ALL: [Self; 3] = [Self::Player, Self::Enemy, Self::Ally];

    pub fn label(self) -> &'static str {
        match self {
            Self::Player => "Player",
            Self::Enemy => "Enemy dummy",
            Self::Ally => "Ally",
        }
    }
}

/// What the computer-controlled enemy does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EnemyStance {
    /// It plays the match.
    #[default]
    Active,
    /// It takes no orders and stands where it is, but shoots back.
    Frozen,
    /// Frozen, and its squads hold their fire.
    Targets,
}

impl EnemyStance {
    pub fn next(self) -> Self {
        match self {
            Self::Active => Self::Frozen,
            Self::Frozen => Self::Targets,
            Self::Targets => Self::Active,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Frozen => "Frozen, shoots back",
            Self::Targets => "Frozen, holds fire",
        }
    }
}

/// One use of a sandbox tool.
#[derive(Debug, Clone, PartialEq)]
pub enum SandboxAction {
    /// Field the catalogue unit `key` ([`SandboxUnit::key`]) at a point.
    Spawn { key: String, owner: SandboxOwner, x: f32, z: f32 },
    SetVeterancy { squads: Vec<SquadId>, level: u8 },
    /// Full health, every soldier back, vehicle damage repaired, suppression gone.
    Heal { squads: Vec<SquadId> },
    /// Take squads, and field defenses by id, off the map without a trace.
    Delete { squads: Vec<SquadId>, defenses: Vec<u32> },
    /// [`SANDBOX_GRANT`].
    GiveResources,
    /// [`SANDBOX_FULL_BANK`].
    FillResources,
    /// Production, research and recharges finish at once.
    SetInstantProduction(bool),
    SetFogRevealed(bool),
    SetEnemyStance(EnemyStance),
}

/// What a tool did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxOutcome {
    Spawned(SquadId),
    Emplaced(u32),
    /// How many squads, defenses or players it touched.
    Changed(usize),
}

/// The tools left switched on. Empty in every match but a sandbox somebody used them in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SandboxState {
    /// Players whose production, research and recharges finish at once.
    pub instant_production: BTreeSet<PlayerId>,
    /// The battlefield is drawn without fog. The simulation itself never reads this.
    pub fog_revealed: bool,
    pub enemy_stance: EnemyStance,
    /// The team [`Self::enemy_stance`] is about.
    pub enemy_team: Option<TeamId>,
    /// Squads told to hold fire by [`EnemyStance::Targets`], to be let go again.
    pub silenced: BTreeSet<SquadId>,
}

// ---- the catalogue -----------------------------------------------------------------------

/// Kinds of unit, as the spawner sorts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SandboxClass {
    Infantry,
    TeamWeapon,
    Vehicle,
    Emplacement,
}

impl SandboxClass {
    pub const ALL: [Self; 4] = [Self::Infantry, Self::TeamWeapon, Self::Vehicle, Self::Emplacement];

    pub fn label(self) -> &'static str {
        match self {
            Self::Infantry => "Infantry",
            Self::TeamWeapon => "Team weapons",
            Self::Vehicle => "Vehicles",
            Self::Emplacement => "Emplacements",
        }
    }

    fn of(role: SquadRole) -> Self {
        if role.is_vehicle() {
            Self::Vehicle
        } else if role.is_team_weapon() {
            Self::TeamWeapon
        } else {
            Self::Infantry
        }
    }
}

/// One line of the spawner.
#[derive(Debug, Clone, PartialEq)]
pub struct SandboxUnit {
    /// `<army>/<squad blueprint stem>`, unique in the catalogue.
    pub key: String,
    pub name: String,
    pub faction: Faction,
    pub class: SandboxClass,
}

impl SandboxUnit {
    /// Whether every word of `query` is in the name, the blueprint or the army's name.
    pub fn matches(&self, query: &str) -> bool {
        let hay = format!("{} {} {}", self.name, self.key, self.faction.display_name()).to_lowercase();
        query.to_lowercase().split_whitespace().all(|word| hay.contains(word))
    }
}

/// The emplacements each army digs, in the order the spawner lists them.
fn emplacements(faction: Faction) -> &'static [FieldDefenseKind] {
    use FieldDefenseKind as K;
    match faction {
        Faction::Soviet => &[K::Bunker, K::MortarPit],
        Faction::Wehrmacht | Faction::Okw => &[K::Bunker, K::Pak43],
        Faction::UsForces => &[K::Bunker],
        Faction::British => &[K::MortarPit, K::Bofors, K::SeventeenPounder],
    }
}

fn emplacement_key(faction: Faction, kind: FieldDefenseKind) -> String {
    format!("{}/emplacement:{kind:?}", faction.code())
}

/// Every squad blueprint of `faction` in `stats`, each with its catalogue key: the retail
/// roster, the army's stock units, its named heavies and whatever its commanders call in.
fn army_blueprints(stats: &ArmyStatsDb, faction: Faction) -> Vec<(String, UnitBlueprintStats)> {
    const ROLES: [SquadRole; 13] = [
        SquadRole::Pioneer,
        SquadRole::LineInfantry,
        SquadRole::EliteInfantry,
        SquadRole::Sniper,
        SquadRole::MachineGun,
        SquadRole::Mortar,
        SquadRole::AtGun,
        SquadRole::ScoutVehicle,
        SquadRole::Halftrack,
        SquadRole::AssaultGun,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
        SquadRole::RocketArtillery,
    ];
    let mut out: Vec<(String, UnitBlueprintStats)> = Vec::new();
    let mut add = |bp: UnitBlueprintStats, fallback: String| {
        let stem = if bp.retail_squad.is_empty() { fallback } else { bp.retail_squad.clone() };
        let key = format!("{}/{stem}", faction.code());
        if !bp.display_name.is_empty() && bp.models > 0 && out.iter().all(|(k, _)| *k != key) {
            out.push((key, bp));
        }
    };
    for unit in RETAIL_ROSTER.iter().filter(|u| u.faction == faction) {
        add(stats.roster_blueprint(unit), unit.sbps.to_string());
    }
    for role in ROLES {
        add(stats.get_for_faction(faction, role).clone(), format!("{role:?}").to_lowercase());
    }
    let named: &[&UnitBlueprintStats] = match faction {
        Faction::Soviet => &[
            &stats.soviet_guards,
            &stats.soviet_shocks,
            &stats.soviet_hm120,
            &stats.soviet_t34_85,
            &stats.soviet_kv8,
            &stats.soviet_kv1,
            &stats.soviet_is2,
        ],
        Faction::Wehrmacht => &[&stats.german_tiger],
        Faction::UsForces => &[&stats.aef_pershing],
        Faction::Okw => &[&stats.okw_king_tiger],
        Faction::British => &[&stats.british_churchill],
    };
    for bp in named {
        add((*bp).clone(), bp.display_name.to_lowercase().replace(' ', "_"));
    }
    for path in crate::doctrine::doctrine_squads_for(faction) {
        if let Some(bp) = stats.doctrine_units.get(path) {
            add(bp.clone(), crate::doctrine::sbps_stem(path).to_string());
        }
    }
    out
}

/// Everything the spawner can field from `stats`: army by army, infantry first.
pub fn sandbox_catalog(stats: &ArmyStatsDb) -> Vec<SandboxUnit> {
    let mut out = Vec::new();
    for &faction in Faction::all().iter() {
        let mut army: Vec<SandboxUnit> = army_blueprints(stats, faction)
            .into_iter()
            .map(|(key, bp)| SandboxUnit {
                key,
                name: bp.display_name,
                faction,
                class: SandboxClass::of(bp.role),
            })
            .collect();
        army.extend(emplacements(faction).iter().map(|&kind| SandboxUnit {
            key: emplacement_key(faction, kind),
            name: kind.display_name(faction).to_string(),
            faction,
            class: SandboxClass::Emplacement,
        }));
        army.sort_by_key(|u| u.class);
        out.extend(army);
    }
    out
}

/// The blueprint `key` names, with its army.
pub(crate) fn sandbox_blueprint(stats: &ArmyStatsDb, key: &str) -> Option<(Faction, UnitBlueprintStats)> {
    let faction = Faction::all().iter().copied().find(|f| key.strip_prefix(f.code()).is_some_and(|k| k.starts_with('/')))?;
    army_blueprints(stats, faction)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, bp)| (faction, bp))
}

// ---- the tools ---------------------------------------------------------------------------

impl SimWorld {
    /// Whether the sandbox tools may be used here.
    pub fn sandbox_allowed(&self, venue: SandboxVenue) -> Result<(), SandboxRefusal> {
        match venue {
            SandboxVenue::Networked => Err(SandboxRefusal::Networked),
            SandboxVenue::Replay => Err(SandboxRefusal::Replay),
            SandboxVenue::Offline if !self.rules.sandbox_mode => Err(SandboxRefusal::RuleOff),
            SandboxVenue::Offline => Ok(()),
        }
    }

    /// Use a sandbox tool as `player_id`. The one way in: it checks the venue first.
    pub fn sandbox_apply(
        &mut self,
        player_id: PlayerId,
        action: SandboxAction,
        venue: SandboxVenue,
    ) -> Result<SandboxOutcome, SandboxRefusal> {
        self.sandbox_allowed(venue)?;
        let team = self
            .players
            .get(usize::from(player_id))
            .map(|p| p.team)
            .ok_or(SandboxRefusal::NoSuchOwner)?;
        match action {
            SandboxAction::Spawn { key, owner, x, z } => self.sandbox_spawn(player_id, &key, owner, (x, z)),
            SandboxAction::SetVeterancy { squads, level } => self.each_squad(&squads, |sq| set_veterancy(sq, level)),
            SandboxAction::Heal { squads } => self.each_squad(&squads, heal_fully),
            SandboxAction::Delete { squads, defenses } => {
                let mut gone = 0;
                for id in squads {
                    gone += usize::from(self.take_squad_off_the_map(id));
                }
                let before = self.field_defenses.len();
                self.field_defenses.retain(|d| !defenses.contains(&d.id));
                gone += before - self.field_defenses.len();
                changed(gone)
            }
            SandboxAction::GiveResources => {
                let bank = &mut self.players[usize::from(player_id)].resources;
                bank.manpower += SANDBOX_GRANT.0;
                bank.munitions += SANDBOX_GRANT.1;
                bank.fuel += SANDBOX_GRANT.2;
                Ok(SandboxOutcome::Changed(1))
            }
            SandboxAction::FillResources => {
                let bank = &mut self.players[usize::from(player_id)].resources;
                bank.manpower = bank.manpower.max(SANDBOX_FULL_BANK.0);
                bank.munitions = bank.munitions.max(SANDBOX_FULL_BANK.1);
                bank.fuel = bank.fuel.max(SANDBOX_FULL_BANK.2);
                Ok(SandboxOutcome::Changed(1))
            }
            SandboxAction::SetInstantProduction(on) => {
                if on {
                    self.sandbox.instant_production.insert(player_id);
                } else {
                    self.sandbox.instant_production.remove(&player_id);
                }
                Ok(SandboxOutcome::Changed(1))
            }
            SandboxAction::SetFogRevealed(on) => {
                self.sandbox.fog_revealed = on;
                Ok(SandboxOutcome::Changed(1))
            }
            SandboxAction::SetEnemyStance(stance) => {
                self.sandbox.enemy_stance = stance;
                self.sandbox.enemy_team = (stance != EnemyStance::Active).then_some(1 - team);
                for id in std::mem::take(&mut self.sandbox.silenced) {
                    if let Some(sq) = self.squads.get_mut(&id) {
                        sq.hold_fire = false;
                    }
                }
                if stance != EnemyStance::Active {
                    for id in self.frozen_squads() {
                        if let Some(sq) = self.squads.get_mut(&id) {
                            stand_still(sq);
                        }
                    }
                }
                Ok(SandboxOutcome::Changed(1))
            }
        }
    }

    /// The player `owner` means for `player_id`; computer players come first.
    pub fn sandbox_owner(&self, player_id: PlayerId, owner: SandboxOwner) -> Option<PlayerId> {
        let team = self.players.get(usize::from(player_id))?.team;
        let of_team = |want: TeamId| {
            self.players
                .iter()
                .filter(|p| p.team == want && p.id != player_id)
                .map(|p| p.id)
                .min_by_key(|id| (!self.computer_players.contains(id), *id))
        };
        match owner {
            SandboxOwner::Player => Some(player_id),
            SandboxOwner::Enemy => of_team(1 - team),
            SandboxOwner::Ally => of_team(team),
        }
    }

    fn each_squad(&mut self, ids: &[SquadId], mut change: impl FnMut(&mut Squad)) -> Result<SandboxOutcome, SandboxRefusal> {
        let mut n = 0;
        for id in ids {
            if let Some(sq) = self.squads.get_mut(id).filter(|s| s.models > 0) {
                change(sq);
                n += 1;
            }
        }
        changed(n)
    }

    fn sandbox_spawn(
        &mut self,
        player_id: PlayerId,
        key: &str,
        owner: SandboxOwner,
        at: (f32, f32),
    ) -> Result<SandboxOutcome, SandboxRefusal> {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return Err(SandboxRefusal::OffMap);
        }
        let owner = self.sandbox_owner(player_id, owner).ok_or(SandboxRefusal::NoSuchOwner)?;
        let dug = Faction::all()
            .iter()
            .flat_map(|&f| emplacements(f).iter().map(move |&k| (f, k)))
            .find(|&(f, k)| emplacement_key(f, k) == key);
        if let Some((faction, kind)) = dug {
            return Ok(SandboxOutcome::Emplaced(self.emplace(owner, faction, kind, at)));
        }
        let (faction, bp) = sandbox_blueprint(&self.stats, key).ok_or(SandboxRefusal::UnknownUnit)?;
        let id = self.field_free_unit(owner, faction, bp, at).ok_or(SandboxRefusal::UnknownUnit)?;
        if let Some((x, z)) = self.squads.get(&id).map(|s| (s.x, s.z)) {
            self.push_ticker(x, z, "SPAWNED", TickerKind::Xp);
        }
        Ok(SandboxOutcome::Spawned(id))
    }

    /// Field `bp` for `owner` on open ground at or near `at`, looking at the enemy. It takes
    /// no population, so that neither practice units nor waves are bound by the cap.
    pub(crate) fn field_free_unit(
        &mut self,
        owner: PlayerId,
        faction: Faction,
        mut bp: UnitBlueprintStats,
        at: (f32, f32),
    ) -> Option<SquadId> {
        let room = if bp.role.is_vehicle() { VEHICLE_ROOM_M } else { FOOT_ROOM_M };
        bp.popcap = 0;
        self.bake_house_nav();
        let id = self.spawn_blueprint(owner, bp)?;
        let agent = self.squads.get(&id)?.nav_agent();
        let yard = self.offmap_entry_point(owner);
        let mut spot = self.clear_spot(at, room, Some(id));
        if self.nav.is_blocked_world_for(spot.0, spot.1, agent) {
            spot = self.nav.nearest_reachable_world(spot, yard, agent, 30).unwrap_or(spot);
        }
        let yaw = self.yaw_to_enemy(owner, spot);
        let sq = self.squads.get_mut(&id)?;
        sq.origin_faction = faction;
        (sq.x, sq.z) = spot;
        sq.facing_yaw = yaw;
        sq.turret_yaw = yaw;
        stand_still(sq);
        Some(id)
    }

    fn emplace(&mut self, owner: PlayerId, faction: Faction, kind: FieldDefenseKind, at: (f32, f32)) -> u32 {
        let (x, z) = self.clear_spot(at, VEHICLE_ROOM_M, None);
        let yaw = self.yaw_to_enemy(owner, (x, z));
        let id = self.next_defense_id;
        self.next_defense_id += 1;
        self.field_defenses.push(FieldDefense {
            id,
            owner,
            team: self.players[usize::from(owner)].team,
            faction,
            kind,
            x,
            z,
            yaw,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: if kind == FieldDefenseKind::Bunker { BunkerUpgrade::Mg } else { BunkerUpgrade::None },
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        self.push_ticker(x, z, "EMPLACED", TickerKind::Xp);
        id
    }

    /// `at`, or the nearest of a few rings round it, with nobody within `room` metres.
    fn clear_spot(&self, at: (f32, f32), room: f32, except: Option<SquadId>) -> (f32, f32) {
        let at = self.clamp_to_playable(at.0, at.1);
        let taken = |x: f32, z: f32| {
            let near = |ox: f32, oz: f32, r: f32| dist_sq(x, z, ox, oz) < r * r;
            self.squads.values().any(|s| Some(s.id) != except && s.models > 0 && near(s.x, s.z, room))
                || self.field_defenses.iter().any(|d| !d.destroyed && near(d.x, d.z, room))
                || self.buildings.iter().any(|b| near(b.x, b.z, building_obstacle_radius(b.kind) + room * 0.5))
        };
        (0..37)
            .map(|k: u32| {
                // The middle, then rings of 6, 12 and 18 places.
                let (ring, slot) = match k {
                    0 => return at,
                    1..=6 => (1, k - 1),
                    7..=18 => (2, k - 7),
                    _ => (3, k - 19),
                };
                let angle = slot as f32 / (ring * 6) as f32 * std::f32::consts::TAU;
                let r = room * ring as f32 * 1.05;
                self.clamp_to_playable(at.0 + angle.psin() * r, at.1 + angle.pcos() * r)
            })
            .find(|&(x, z)| !taken(x, z))
            .unwrap_or(at)
    }

    /// The way from `at` to the nearest enemy headquarters.
    fn yaw_to_enemy(&self, owner: PlayerId, at: (f32, f32)) -> f32 {
        let team = self.player_team(owner);
        self.players
            .iter()
            .filter(|p| p.team != team)
            .min_by(|a, b| dist_sq(a.hq_x, a.hq_z, at.0, at.1).total_cmp(&dist_sq(b.hq_x, b.hq_z, at.0, at.1)))
            .map_or(0.0, |p| (p.hq_x - at.0).patan2(p.hq_z - at.1))
    }

    /// Take a squad away as if it had never been there: no wreck, no dropped gun, no loss
    /// on the scorecard. Its passengers climb out first.
    pub(crate) fn take_squad_off_the_map(&mut self, id: SquadId) -> bool {
        if self.squads.get(&id).is_some_and(|s| s.transport_occupant.is_some()) {
            self.unload_transport(id, false);
        }
        let Some(sq) = self.squads.remove(&id) else {
            return false;
        };
        if let Some(transport) = sq.boarded_in {
            self.m53_forget_passenger(transport, id);
        }
        self.m53.transport_extra.remove(&id);
        for house in self.world_buildings.iter_mut().filter(|b| b.occupant == Some(id)) {
            house.occupant = None;
        }
        if let Some(p) = self.players.get_mut(usize::from(sq.owner)) {
            p.popcap_used = p.popcap_used.saturating_sub(sq.popcap);
        }
        // Its soldiers left the world alive: no corpse or blood is drawn for them.
        self.last_recrew_transfers.push(combat::team_weapon_crews::RecrewTransfer {
            donor: id,
            crew: id,
            models: sq.models,
            donor_consumed: true,
        });
        true
    }

    /// Squads of the frozen side that a computer commands.
    fn frozen_squads(&self) -> Vec<SquadId> {
        let team = self.sandbox.enemy_team;
        self.squads
            .values()
            .filter(|s| Some(s.team) == team && self.computer_players.contains(&s.owner))
            .map(|s| s.id)
            .collect()
    }

    /// Whether `player_id` is a computer player the sandbox has frozen.
    pub(crate) fn sandbox_withholds_orders(&self, player_id: PlayerId) -> bool {
        self.rules.sandbox_mode
            && self.sandbox.enemy_stance != EnemyStance::Active
            && self.sandbox.enemy_team == Some(self.player_team(player_id))
            && self.computer_players.contains(&player_id)
    }

    /// Start of a tick: keep the switched-on tools going.
    pub(crate) fn begin_sandbox_tick(&mut self) {
        if !self.rules.sandbox_mode {
            return;
        }
        if self.sandbox.enemy_stance == EnemyStance::Targets {
            for id in self.frozen_squads() {
                if let Some(sq) = self.squads.get_mut(&id)
                    && !sq.hold_fire
                {
                    sq.hold_fire = true;
                    self.sandbox.silenced.insert(id);
                }
            }
        }
        for player_id in self.sandbox.instant_production.clone() {
            self.finish_waiting(player_id);
        }
    }

    /// Bring every clock `player_id` waits for to its last moment. The ordinary step then
    /// finishes each one, with all that belongs to it.
    fn finish_waiting(&mut self, player_id: PlayerId) {
        let hurry = |secs: &mut f32| *secs = secs.min(SIM_DT);
        for b in self.buildings.iter_mut().filter(|b| b.owner == player_id) {
            if b.build_progress > 0.0 && b.build_progress < ALMOST_BUILT {
                b.build_progress = ALMOST_BUILT;
            }
            if let Some(head) = b.production_queue.first_mut() {
                hurry(&mut head.remaining_secs);
            }
        }
        for d in self.field_defenses.iter_mut().filter(|d| d.owner == player_id) {
            if d.build_progress > 0.0 && d.build_progress < ALMOST_BUILT {
                d.build_progress = ALMOST_BUILT;
            }
        }
        if let Some(p) = self.players.get_mut(usize::from(player_id)) {
            p.ability_cooldowns.clear();
            p.doctrine_cooldowns.clear();
            for secs in [
                &mut p.molotov_research_secs,
                &mut p.at_grenade_research_secs,
                &mut p.medics_research_secs,
                &mut p.platoon_post_research_secs,
                &mut p.company_post_research_secs,
                &mut p.weapon_racks_research_secs,
            ] {
                hurry(secs);
            }
            p.faction_tech_research.values_mut().for_each(hurry);
            p.building_tech_research.values_mut().for_each(hurry);
        }
        self.m22.artillery_cd.retain(|(owner, _), _| *owner != player_id);
        for sq in self.squads.values_mut().filter(|s| s.owner == player_id) {
            sq.grenade_cd_secs = 0.0;
            sq.smoke_cd_secs = 0.0;
            sq.barrage_cd_secs = 0.0;
            sq.barrage_cooldown_secs = 0.0;
            sq.at_grenade_cooldown_ticks = 0;
            sq.oorah_cooldown_ticks = 0;
            hurry(&mut sq.upgrade_remaining_secs);
            hurry(&mut sq.reinforce_timer_secs);
            if let Some(kit) = self.m23.squads.get_mut(&sq.id) {
                kit.ability_cooldowns.clear();
                if let Some((_, left, _)) = kit.pending_kit_upgrade.as_mut() {
                    hurry(left);
                }
            }
        }
    }

    /// Lockstep words of the tools; none in a match where nobody used one.
    pub(crate) fn sandbox_hash_words(&self) -> Vec<u64> {
        let s = &self.sandbox;
        if *s == SandboxState::default() {
            return Vec::new();
        }
        let mut out = vec![0x5341_4e44, s.enemy_stance as u64, u64::from(s.enemy_team.map_or(9, u32::from))];
        out.extend(s.instant_production.iter().map(|p| u64::from(*p)));
        out.extend(s.silenced.iter().map(|id| u64::from(*id)));
        out
    }
}

fn changed(n: usize) -> Result<SandboxOutcome, SandboxRefusal> {
    if n == 0 { Err(SandboxRefusal::NothingSelected) } else { Ok(SandboxOutcome::Changed(n)) }
}

/// Drop every order and queued step.
pub(crate) fn stand_still(sq: &mut Squad) {
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.order = OrderKind::None;
    sq.order_queue.clear();
    sq.focus_target = None;
    sq.focus_building = None;
    sq.desired_facing = None;
    sq.retreating = false;
}

/// Experience at which `sq` holds `rank`.
fn rank_xp(sq: &Squad, rank: u8) -> f32 {
    if rank == 0 {
        return 0.0;
    }
    sq.vet_ranks.iter().find(|r| r.rank == rank).map_or_else(
        || match rank {
            1 => 800.0,
            2 => 1800.0,
            3 => 3600.0,
            4 => 4800.0,
            _ => 6400.0,
        },
        |r| r.xp_required,
    )
}

/// Put `sq` at veterancy `level`, or at the highest its army has. Ranks change the squad's
/// body (speed, sight, health) when they are earned, so ranks given up are taken back out.
pub fn set_veterancy(sq: &mut Squad, level: u8) {
    let level = level.min(sq.max_veterancy());
    let rank = |sq: &Squad, n: u8| sq.vet_ranks.iter().find(|r| r.rank == n).cloned();
    while sq.vet_level < level {
        sq.vet_level += 1;
        if let Some(mods) = rank(sq, sq.vet_level) {
            crate::apply_vet_rank_body(sq, &mods);
        }
    }
    while sq.vet_level > level {
        if let Some(mods) = rank(sq, sq.vet_level) {
            undo_vet_rank_body(sq, &mods);
        }
        sq.vet_level -= 1;
    }
    sq.vet_xp = rank_xp(sq, level);
}

/// The inverse of `apply_vet_rank_body`.
fn undo_vet_rank_body(sq: &mut Squad, mods: &VetRankModifiers) {
    let undo = |value: &mut f32, mult: f32| {
        if mult > 1e-3 {
            *value /= mult;
        }
    };
    undo(&mut sq.speed, mods.speed_mult);
    sq.vision_radius = (sq.vision_radius - mods.sight_add).max(0.0);
    undo(&mut sq.vision_radius, mods.sight_mult);
    undo(&mut sq.rotation_rate_rad, mods.rotation_mult);
    undo(&mut sq.acceleration, mods.acceleration_mult);
    undo(&mut sq.deceleration, mods.deceleration_mult);
    let hp_mult = mods.max_hp_mult.max(0.01);
    if mods.bonus_hp > 0.0 || (hp_mult - 1.0).abs() > 1e-4 {
        sq.hp_per_model = (sq.hp_per_model - mods.bonus_hp) / hp_mult;
        for hp in &mut sq.model_hps {
            // A soldier who lives on the bonus alone keeps his last breath.
            *hp = ((*hp - mods.bonus_hp) / hp_mult).max(1.0);
        }
        sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
    }
}

/// Full health and strength, no damage, no suppression.
pub fn heal_fully(sq: &mut Squad) {
    sq.models = sq.max_models.max(sq.models);
    sq.model_hps = vec![sq.hp_per_model; sq.models as usize];
    while sq.slot_offsets.len() < sq.models as usize {
        let k = sq.slot_offsets.len() as f32;
        sq.slot_offsets.push(((k * 1.3).psin() * 1.6, (k * 1.3).pcos() * 1.6));
    }
    sq.current_model_hp = sq.hp_per_model;
    sq.reinforce_queue = 0;
    sq.reinforce_timer_secs = 0.0;
    sq.suppression = 0.0;
    sq.refresh_suppression_status();
    sq.crew_shocked_ticks = 0;
    crate::clear_criticals_if_repaired(sq);
}

// ---- the inspector -----------------------------------------------------------------------

/// One kind of weapon in a matchup.
#[derive(Debug, Clone, PartialEq)]
pub struct GunReadout {
    pub name: String,
    /// How many of them fire by themselves; none of a gun that waits for a barrage order.
    pub guns: u32,
    /// Chance a round hits, as rolled (0 to 1).
    pub hit_chance: f32,
    /// Chance a hit goes through (0 to 1).
    pub pen_chance: f32,
    pub dps: f32,
}

/// What one squad does to another where both stand now. Damage counts direct hits: a shell's
/// blast is named ([`Self::blast_radius`]) but not added up.
#[derive(Debug, Clone, PartialEq)]
pub struct Matchup {
    pub attacker: String,
    pub target: String,
    pub distance: f32,
    pub min_range: f32,
    pub max_range: f32,
    /// The squad's main weapon first, then what else shoots.
    pub guns: Vec<GunReadout>,
    pub penetration: f32,
    pub armor: f32,
    /// The shot meets the vehicle's rear plate.
    pub rear: bool,
    /// The cover the target has from this side.
    pub cover: CoverLevel,
    pub garrisoned: bool,
    /// Caught on open road.
    pub negative_cover: bool,
    /// Accuracy and damage that cover leaves the main weapon.
    pub cover_accuracy: f32,
    pub cover_damage: f32,
    /// Near, mid and far distance of the main weapon, and the damage per second of all
    /// weapons there.
    pub bands: [(f32, f32); 3],
    pub target_hp: f32,
    pub blast_radius: f32,
}

impl Matchup {
    pub fn in_range(&self) -> bool {
        (self.min_range..=self.max_range).contains(&self.distance)
    }

    /// Damage per second of every weapon at this distance (0 out of range).
    pub fn dps(&self) -> f32 {
        self.guns.iter().map(|g| g.dps).sum()
    }

    /// Seconds until the target is gone at this rate.
    pub fn time_to_kill(&self) -> Option<f32> {
        let dps = self.dps();
        (dps > 0.01).then(|| self.target_hp / dps)
    }

    pub fn hit_chance(&self) -> f32 {
        self.guns.first().map_or(0.0, |g| g.hit_chance)
    }

    pub fn pen_chance(&self) -> f32 {
        self.guns.first().map_or(0.0, |g| g.pen_chance)
    }
}

/// A weapon ready to be measured.
struct Gun {
    weapon: WeaponStats,
    guns: u32,
    range: (f32, f32),
    /// Multiplier on the damage of a hit from the squad's own state.
    damage: f32,
}

impl SimWorld {
    /// The live matchup of `attacker` on `target`; `None` when either is gone or both are on
    /// the same side.
    pub fn matchup(&self, attacker: SquadId, target: SquadId) -> Option<Matchup> {
        let a = self.squads.get(&attacker).filter(|s| s.models > 0)?;
        let t = self.squads.get(&target).filter(|s| s.models > 0)?;
        if a.team == t.team {
            return None;
        }
        let distance = dist_sq(a.x, a.z, t.x, t.z).sqrt();
        let guns = self.guns_of(a, t);
        let main = guns.first()?;
        let (cover, negative_cover) = self.effective_cover_against(t, a.x, a.z);
        let garrisoned = t.garrisoned_in.is_some();
        let rear = t.role.is_vehicle() && is_rear_armor_hit(a.x, a.z, t.x, t.z, t.facing_yaw);
        let (cover_accuracy, cover_damage) = self.cover_against(&main.weapon, t, cover, negative_cover);
        let shot = |gun: &Gun, dist: f32| self.measure(a, t, gun, dist, (cover, negative_cover), rear);
        let band = |band: usize| {
            let dist = combat::weapon_cycle::fielded_band_distance(&main.weapon, band);
            // Standing in the middle of a gun's dead zone tells nothing.
            let dist = dist.max(main.range.0);
            (dist, guns.iter().map(|g| shot(g, dist).dps).sum())
        };
        let armor = t.vet_mods().armor(if rear { t.armor_rear } else { t.armor_front });
        let reach = clamp_shot_distance(distance, 0.0, main.weapon.range_far.max(0.0));
        Some(Matchup {
            attacker: a.display_name.clone(),
            target: t.display_name.clone(),
            distance,
            min_range: main.range.0,
            max_range: main.range.1,
            penetration: main.weapon.interp_penetration(reach) * a.vet_mods().penetration_mult,
            armor,
            rear,
            cover,
            garrisoned,
            negative_cover,
            cover_accuracy,
            cover_damage,
            bands: [band(0), band(1), band(2)],
            target_hp: t.total_hp(),
            blast_radius: if garrisoned { 0.0 } else { main.weapon.aoe_radius },
            guns: guns.iter().map(|g| shot(g, distance)).collect(),
        })
    }

    /// The weapons `a` turns on `t`, as many as fire, with the veterancy that reshapes them.
    fn guns_of(&self, a: &Squad, t: &Squad) -> Vec<Gun> {
        let vet = a.vet_mods();
        let mut main = a.weapon.clone();
        main.damage = (main.damage + vet.damage_add) * vet.damage_mult;
        main.range_far = vet.weapon_range(main.range_far);
        for pen in [&mut main.pen_near, &mut main.pen_mid, &mut main.pen_far] {
            *pen += vet.live.penetration_add;
        }
        main.burst_duration_secs *= vet.burst_length_mult;
        if main.burst_rate_of_fire > 0.0 {
            main.burst_rate_of_fire *= vet.burst_rof_mult;
        } else {
            main.rounds_per_burst = ((main.rounds_per_burst as f32 * vet.burst_rof_mult).round() as u32).max(1);
        }
        let carriers = slot_weapon_carriers(a);
        let soldiers = match a.role {
            SquadRole::LightTank | SquadRole::MachineGun | SquadRole::AtGun => 1,
            role if role.is_infantry() && !role.is_team_weapon() => a.models.saturating_sub(carriers),
            _ => a.models.saturating_sub(carriers).max(1),
        };
        // A garrison fires one soldier per window that bears on the target.
        let ports = |slot| {
            self.garrison_fire_ports(a, slot).map_or(u32::MAX, |p| {
                p.free_toward(t.x, t.z, crate::dist_sq(a.x, a.z, t.x, t.z), t.role.is_vehicle())
            })
        };
        let soldiers = soldiers.min(ports(None));
        let rule = squads::retail_roster_tables::fire_rule(&a.retail_squad, &main);
        let min = squads::retail_roster_tables::primary_min_range(rule, &main);
        // Rockets and howitzers fire ordered barrages only.
        let barrage_only = squads::retail_roster_tables::primary_holds_auto_fire(a.role, rule);
        let guns = if barrage_only { 0 } else { soldiers };
        let mut out = vec![Gun { range: (min, main.range_far), weapon: main, guns, damage: 1.0 }];
        for (i, slot) in a.slot_weapons.iter().enumerate() {
            // An anti-tank rifle or launcher in a soldier's hands is kept for vehicles.
            let anti_tank = !slot.weapon.is_cannon && slot.weapon.pen_near >= 60.0;
            if slot.carriers > 0 && (t.role.is_vehicle() || !anti_tank) {
                out.push(Gun {
                    guns: slot.carriers.min(a.models).min(ports(Some(i))),
                    range: (0.0, slot.weapon.range_far),
                    weapon: slot.weapon.clone(),
                    damage: 1.0,
                });
            }
        }
        for gun in a.secondary_weapons.iter().filter(|g| a.secondary_fitted(g)) {
            if gun.is_small_arms() && t.role.is_vehicle() && t.armor_front > gun.weapon.pen_near * 4.0 {
                continue;
            }
            out.push(Gun {
                guns: 1,
                range: (0.0, gun.weapon.range_far),
                weapon: gun.weapon.clone(),
                damage: vet.damage_mult,
            });
        }
        out
    }

    /// Accuracy and damage a weapon keeps against `t` behind its cover.
    fn cover_against(&self, weapon: &WeaponStats, t: &Squad, cover: CoverLevel, negative: bool) -> (f32, f32) {
        let garrisoned = t.garrisoned_in.is_some();
        let (accuracy, mut damage, _) = weapon.received_cover_mods_on(garrisoned, cover, negative);
        if garrisoned && (weapon.is_cannon || weapon.is_mortar) {
            damage = garrison_shell_damage_mult(weapon);
        }
        (accuracy, damage * self.house_cover_mult(t.garrisoned_in))
    }

    /// Hit and penetration chance of one round of `gun` at `dist`, and the damage per second
    /// of them all over a full magazine.
    fn measure(&self, a: &Squad, t: &Squad, gun: &Gun, dist: f32, cover: (CoverLevel, bool), rear: bool) -> GunReadout {
        let w = &gun.weapon;
        let vet = a.vet_mods();
        let moving = a.cur_speed > 0.4 || a.target_pos.is_some();
        let reachable = dist >= gun.range.0 && dist <= gun.range.1 && !(moving && w.disable_moving_firing);
        let at = clamp_shot_distance(dist, 0.0, w.range_far.max(0.0));
        let (cover_acc, cover_dmg) = self.cover_against(w, t, cover.0, cover.1);
        let (received_acc, received_dmg) = combat::structure_guns::received_fire_mods(t, w);
        let (state_acc, state_cooldown) = match a.suppression_state() {
            SuppressionState::Suppressed if a.role.is_infantry() => (SUPPRESSED_ACCURACY_MULT, SUPPRESSED_COOLDOWN_MULT),
            SuppressionState::Pinned if a.role.is_infantry() => (PINNED_ACCURACY_MULT, 1.0 / PINNED_FIRE_RATE_MULT),
            _ => (1.0, 1.0),
        };
        let hit = (w.interp_accuracy(at)
            * t.target_size.max(0.5)
            * vet.accuracy_mult
            * received_acc
            * self.section_received_accuracy(t)
            * cover_acc
            * state_acc
            * if moving { w.moving_acc_mult * vet.moving_accuracy_mult } else { 1.0 })
        .clamp(0.0, 1.0);
        let armor = t.vet_mods().armor(if rear { t.armor_rear } else { t.armor_front });
        let pen = penetration_ratio(w.interp_penetration(at) * vet.penetration_mult, armor);
        let through = w.damage * gun.damage;
        let bounced = deflection_chip_damage(through, w.deflection_damage_multiplier);
        let per_hit = (pen * through + (1.0 - pen) * bounced) * received_dmg * cover_dmg;
        let (section_cd, section_reload) = self.section_fire_mults(a);
        let rounds = w.rounds_in_burst(at, moving) as f32;
        let shots = w.mag_size.max(1) as f32;
        let shot = w.effective_shot_cycle_secs(at, moving, vet.cooldown_mult * section_cd).max(0.15);
        let reload = w.effective_reload_cycle_secs(at, vet.reload_mult * section_reload).max(0.15);
        let magazine_secs = ((shots - 1.0) * shot + reload) * state_cooldown;
        let dps = if reachable { gun.guns as f32 * rounds * shots * hit * per_hit / magazine_secs } else { 0.0 };
        GunReadout { name: w.name.clone(), guns: gun.guns, hit_chance: hit, pen_chance: pen, dps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BuildingKind, MatchRules, MatchSetup, SimCommand, gameplay_tests};

    const HERE: SandboxVenue = SandboxVenue::Offline;

    fn world_with(rules: &MatchRules) -> SimWorld {
        let setup = MatchSetup { seed: 7, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] };
        let mut w = SimWorld::from_map_with_rules(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &setup, rules);
        w.set_computer_players([1]);
        w
    }

    fn sandbox() -> SimWorld {
        world_with(&MatchRules { sandbox_mode: true, ..MatchRules::default() })
    }

    fn spawn(w: &mut SimWorld, key: &str, owner: SandboxOwner, x: f32, z: f32) -> SquadId {
        match w.sandbox_apply(0, SandboxAction::Spawn { key: key.into(), owner, x, z }, HERE) {
            Ok(SandboxOutcome::Spawned(id)) => id,
            other => panic!("{key}: {other:?}"),
        }
    }

    /// The first catalogue unit of an army with this role.
    fn key_of(faction: Faction, role: SquadRole) -> String {
        let stats = ArmyStatsDb::defaults();
        let bp = stats.get_for_faction(faction, role).display_name.clone();
        let unit = sandbox_catalog(&stats).into_iter().find(|u| u.faction == faction && u.name == bp);
        unit.unwrap_or_else(|| panic!("no {bp} in the catalogue")).key
    }

    fn every_action(squad: SquadId) -> Vec<SandboxAction> {
        vec![
            SandboxAction::Spawn { key: key_of(Faction::Soviet, SquadRole::LineInfantry), owner: SandboxOwner::Player, x: 0.0, z: 0.0 },
            SandboxAction::SetVeterancy { squads: vec![squad], level: 3 },
            SandboxAction::Heal { squads: vec![squad] },
            SandboxAction::Delete { squads: vec![squad], defenses: vec![1] },
            SandboxAction::GiveResources,
            SandboxAction::FillResources,
            SandboxAction::SetInstantProduction(true),
            SandboxAction::SetFogRevealed(true),
            SandboxAction::SetEnemyStance(EnemyStance::Frozen),
        ]
    }

    #[test]
    fn no_tool_works_online_in_a_replay_or_without_the_rule() {
        let mut on = sandbox();
        let mut off = world_with(&MatchRules::default());
        let squad = *on.squads.keys().next().unwrap();
        let (hash_on, hash_off) = (on.state_hash(), off.state_hash());
        for action in every_action(squad) {
            for (venue, why) in [(SandboxVenue::Networked, SandboxRefusal::Networked), (SandboxVenue::Replay, SandboxRefusal::Replay)] {
                assert_eq!(on.sandbox_apply(0, action.clone(), venue), Err(why), "{action:?}");
                assert_eq!(off.sandbox_apply(0, action.clone(), venue), Err(why), "{action:?}");
            }
            assert_eq!(off.sandbox_apply(0, action.clone(), HERE), Err(SandboxRefusal::RuleOff), "{action:?}");
        }
        assert_eq!((on.state_hash(), off.state_hash()), (hash_on, hash_off));
        assert_eq!(on.sandbox, SandboxState::default());
    }

    #[test]
    fn a_networked_match_never_gets_the_rule_and_old_rules_read_as_before() {
        let host = MatchRules { sandbox_mode: true, allow_unit_transfer: true, ..MatchRules::default() };
        assert_eq!(host.for_network(), MatchRules { allow_unit_transfer: true, ..MatchRules::default() });
        let old: MatchRules = serde_json::from_str(r#"{"victory_mode":"Annihilation"}"#).unwrap();
        assert!(!old.sandbox_mode && old.coop_survival.is_none());
        // Being allowed to cheat changes nothing until somebody does.
        assert_eq!(sandbox().state_hash(), world_with(&MatchRules::default()).state_hash());
    }

    #[test]
    fn the_catalogue_fields_every_army_and_the_search_finds_units() {
        let stats = ArmyStatsDb::defaults();
        let all = sandbox_catalog(&stats);
        let keys: BTreeSet<&str> = all.iter().map(|u| u.key.as_str()).collect();
        assert_eq!(keys.len(), all.len(), "keys are unique");
        for faction in Faction::all() {
            for class in SandboxClass::ALL {
                assert!(all.iter().any(|u| u.faction == faction && u.class == class), "{faction:?} {class:?}");
            }
        }
        let tigers: Vec<_> = all.iter().filter(|u| u.matches("tiger wehr")).collect();
        assert!(!tigers.is_empty() && tigers.iter().all(|u| u.faction == Faction::Wehrmacht), "{tigers:?}");
        // Every line of it can be fielded, whatever its army and the player's population.
        let mut w = sandbox();
        w.players[0].popcap_used = w.players[0].popcap_max;
        for (i, unit) in all.iter().enumerate() {
            let (x, z) = ((i % 20) as f32 * 8.0 - 76.0, (i / 20) as f32 * 8.0 - 60.0);
            let action = SandboxAction::Spawn { key: unit.key.clone(), owner: SandboxOwner::Player, x, z };
            let done = w.sandbox_apply(0, action, HERE).unwrap_or_else(|e| panic!("{}: {e:?}", unit.key));
            match done {
                SandboxOutcome::Spawned(id) => {
                    let sq = &w.squads[&id];
                    assert_eq!((sq.owner, sq.origin_faction, sq.popcap), (0, unit.faction, 0), "{}", unit.key);
                    assert_eq!(sq.display_name, unit.name);
                }
                SandboxOutcome::Emplaced(id) => {
                    let d = w.field_defenses.iter().find(|d| d.id == id).unwrap();
                    assert_eq!((d.owner, d.faction, d.build_progress), (0, unit.faction, 1.0), "{}", unit.key);
                }
                SandboxOutcome::Changed(_) => panic!("{}", unit.key),
            }
        }
        assert_eq!(w.players[0].popcap_used, w.players[0].popcap_max);
        for _ in 0..40 {
            w.step();
        }
        let nobody = SandboxAction::Spawn { key: "soviet/none".into(), owner: SandboxOwner::Player, x: 0.0, z: 0.0 };
        assert_eq!(w.sandbox_apply(0, nobody, HERE), Err(SandboxRefusal::UnknownUnit));
    }

    #[test]
    fn units_appear_at_the_point_for_the_owner_asked_for() {
        let mut w = sandbox();
        let rifles = key_of(Faction::Wehrmacht, SquadRole::LineInfantry);
        let mine = spawn(&mut w, &rifles, SandboxOwner::Player, 10.0, -30.0);
        let foe = spawn(&mut w, &rifles, SandboxOwner::Enemy, 10.0, 30.0);
        let (a, b) = (&w.squads[&mine], &w.squads[&foe]);
        assert!(dist_sq(a.x, a.z, 10.0, -30.0) < 1.0 && dist_sq(b.x, b.z, 10.0, 30.0) < 1.0);
        assert_eq!((a.team, b.team, b.owner), (0, 1, 1));
        // A second one on the same spot stands beside the first.
        let twin = spawn(&mut w, &rifles, SandboxOwner::Player, 10.0, -30.0);
        let (a, c) = (&w.squads[&mine], &w.squads[&twin]);
        assert!(dist_sq(a.x, a.z, c.x, c.z) >= FOOT_ROOM_M * FOOT_ROOM_M - 0.01);
        // A point past the border is brought in, and one that is no point is refused.
        let far = spawn(&mut w, &rifles, SandboxOwner::Player, 900.0, 0.0);
        assert!(w.squads[&far].x <= w.playable_width * 0.5);
        let ally = SandboxAction::Spawn { key: rifles.clone(), owner: SandboxOwner::Ally, x: 0.0, z: 0.0 };
        assert_eq!(w.sandbox_apply(0, ally, HERE), Err(SandboxRefusal::NoSuchOwner), "a 1v1 has no ally");
        let nowhere = SandboxAction::Spawn { key: rifles, owner: SandboxOwner::Player, x: f32::NAN, z: 0.0 };
        assert_eq!(w.sandbox_apply(0, nowhere, HERE), Err(SandboxRefusal::OffMap));
    }

    #[test]
    fn veterancy_goes_up_to_the_armys_highest_and_back_down() {
        let mut w = sandbox();
        for (faction, role) in [(Faction::Soviet, SquadRole::LineInfantry), (Faction::Wehrmacht, SquadRole::LightTank), (Faction::Okw, SquadRole::LineInfantry)] {
            let id = spawn(&mut w, &key_of(faction, role), SandboxOwner::Player, 0.0, 0.0);
            let green = w.squads[&id].clone();
            let set = |w: &mut SimWorld, level| w.sandbox_apply(0, SandboxAction::SetVeterancy { squads: vec![id], level }, HERE).unwrap();
            for level in 0..=SANDBOX_MAX_VET {
                set(&mut w, level);
                let sq = &w.squads[&id];
                assert_eq!(sq.vet_level, level.min(green.max_veterancy()), "{faction:?}");
                assert_eq!(sq.vet_xp, rank_xp(sq, sq.vet_level));
            }
            // It keeps the rank it was given.
            w.step();
            assert_eq!(w.squads[&id].vet_level, green.max_veterancy());
            set(&mut w, 0);
            let sq = &w.squads[&id];
            let same = |a: f32, b: f32| (a - b).abs() <= b.abs() * 1e-4 + 1e-3;
            assert!(same(sq.speed, green.speed) && same(sq.hp_per_model, green.hp_per_model), "{faction:?}");
            assert!(same(sq.vision_radius, green.vision_radius) && same(sq.total_hp(), green.total_hp()));
            assert!(same(sq.rotation_rate_rad, green.rotation_rate_rad) && same(sq.acceleration, green.acceleration));
            assert_eq!((sq.vet_level, sq.vet_xp), (0, 0.0));
        }
        let nobody = SandboxAction::SetVeterancy { squads: vec![9999], level: 1 };
        assert_eq!(w.sandbox_apply(0, nobody, HERE), Err(SandboxRefusal::NothingSelected));
    }

    #[test]
    fn healing_restores_soldiers_health_and_engines() {
        let mut w = sandbox();
        let men = spawn(&mut w, &key_of(Faction::Soviet, SquadRole::LineInfantry), SandboxOwner::Player, 0.0, 0.0);
        let tank = spawn(&mut w, &key_of(Faction::Soviet, SquadRole::LightTank), SandboxOwner::Player, 0.0, 20.0);
        let sq = w.squads.get_mut(&men).unwrap();
        let full = sq.max_models;
        sq.models = 2;
        sq.model_hps = vec![5.0, 9.0];
        sq.suppression = 0.9;
        let t = w.squads.get_mut(&tank).unwrap();
        t.model_hps[0] = 10.0;
        t.engine_damaged = true;
        t.main_gun_destroyed = true;
        let done = w.sandbox_apply(0, SandboxAction::Heal { squads: vec![men, tank] }, HERE);
        assert_eq!(done, Ok(SandboxOutcome::Changed(2)));
        let (sq, t) = (&w.squads[&men], &w.squads[&tank]);
        assert_eq!((sq.models, sq.model_hps.len() as u32, sq.hp_ratio()), (full, full, 1.0));
        assert!(!sq.is_pinned() && t.hp_ratio() == 1.0 && !t.has_vehicle_critical());
        w.step();
    }

    #[test]
    fn deleting_leaves_nothing_behind() {
        let mut w = sandbox();
        let gun = spawn(&mut w, &key_of(Faction::Soviet, SquadRole::MachineGun), SandboxOwner::Player, 0.0, 0.0);
        let tank = spawn(&mut w, &key_of(Faction::Wehrmacht, SquadRole::LightTank), SandboxOwner::Enemy, 0.0, 25.0);
        let pit = SandboxAction::Spawn { key: emplacement_key(Faction::British, FieldDefenseKind::Bofors), owner: SandboxOwner::Player, x: -30.0, z: 0.0 };
        let Ok(SandboxOutcome::Emplaced(pit)) = w.sandbox_apply(0, pit, HERE) else { panic!() };
        // The starting squad takes its population along.
        let starter = w.squads.values().find(|s| s.owner == 0 && s.popcap > 0).unwrap();
        let (starter, pop, used) = (starter.id, starter.popcap, w.players[0].popcap_used);
        let lost = w.players[0].squads_lost;
        let action = SandboxAction::Delete { squads: vec![gun, tank, starter, 9999], defenses: vec![pit] };
        assert_eq!(w.sandbox_apply(0, action, HERE), Ok(SandboxOutcome::Changed(4)));
        assert!([gun, tank, starter].iter().all(|id| !w.squads.contains_key(id)));
        assert!(w.wrecks.is_empty() && w.dropped_weapons.is_empty() && w.field_defenses.iter().all(|d| d.id != pit));
        assert_eq!((w.players[0].popcap_used, w.players[0].squads_lost), (used - pop, lost));
        for _ in 0..16 {
            w.step();
        }
    }

    #[test]
    fn resources_are_added_or_filled() {
        let mut w = sandbox();
        let before = w.players[0].resources.clone();
        w.sandbox_apply(0, SandboxAction::GiveResources, HERE).unwrap();
        let after = w.players[0].resources.clone();
        assert_eq!(after.manpower - before.manpower, SANDBOX_GRANT.0);
        assert_eq!(after.munitions - before.munitions, SANDBOX_GRANT.1);
        assert_eq!(after.fuel - before.fuel, SANDBOX_GRANT.2);
        w.players[0].resources.fuel = 7777.0;
        w.sandbox_apply(0, SandboxAction::FillResources, HERE).unwrap();
        let full = w.players[0].resources.clone();
        assert_eq!((full.manpower, full.munitions, full.fuel), (SANDBOX_FULL_BANK.0, SANDBOX_FULL_BANK.1, 7777.0));
        assert!(w.players[1].resources.manpower < SANDBOX_FULL_BANK.0, "the enemy gets nothing");
    }

    #[test]
    fn instant_production_trains_at_once_and_clears_recharges() {
        let mut w = sandbox();
        w.sandbox_apply(0, SandboxAction::FillResources, HERE).unwrap();
        let order = [SimCommand::Produce { role: SquadRole::Pioneer }];
        w.apply_commands(0, &order);
        let count = |w: &SimWorld| w.squads.values().filter(|s| s.owner == 0).count();
        let before = count(&w);
        for _ in 0..8 {
            w.step();
        }
        assert_eq!(count(&w), before, "training takes time");
        w.sandbox_apply(0, SandboxAction::SetInstantProduction(true), HERE).unwrap();
        w.step();
        w.step();
        assert_eq!(count(&w), before + 1);
        let id = *w.squads.keys().next().unwrap();
        w.squads.get_mut(&id).unwrap().grenade_cd_secs = 30.0;
        w.step();
        assert_eq!(w.squads[&id].grenade_cd_secs, 0.0);
        w.sandbox_apply(0, SandboxAction::SetInstantProduction(false), HERE).unwrap();
        w.squads.get_mut(&id).unwrap().grenade_cd_secs = 30.0;
        w.step();
        assert!(w.squads[&id].grenade_cd_secs > 29.0);
    }

    #[test]
    fn a_frozen_enemy_stands_still_and_a_target_does_not_shoot() {
        let mut w = sandbox();
        let rifles = key_of(Faction::Wehrmacht, SquadRole::LineInfantry);
        let foe = spawn(&mut w, &rifles, SandboxOwner::Enemy, 0.0, 0.0);
        let walk = [SimCommand::Move { squad_id: foe, x: 40.0, z: 40.0, facing: None }];
        w.apply_commands(1, &walk);
        w.step();
        assert!(w.squads[&foe].target_pos.is_some());
        w.sandbox_apply(0, SandboxAction::SetEnemyStance(EnemyStance::Targets), HERE).unwrap();
        let at = (w.squads[&foe].x, w.squads[&foe].z);
        let mine = spawn(&mut w, &key_of(Faction::Soviet, SquadRole::LineInfantry), SandboxOwner::Player, 0.0, -15.0);
        let healthy = w.squads[&mine].total_hp();
        for _ in 0..80 {
            w.apply_commands(1, &walk);
            w.step();
        }
        let foe_now = &w.squads[&foe];
        assert!(dist_sq(foe_now.x, foe_now.z, at.0, at.1) < 9.0, "it stays");
        assert!(foe_now.total_hp() < foe_now.max_hp(), "and is shot at");
        assert_eq!(w.squads[&mine].total_hp(), healthy, "and holds its fire");
        // The player's own orders are never withheld.
        w.apply_commands(0, &[SimCommand::Move { squad_id: mine, x: 0.0, z: -40.0, facing: None }]);
        w.step();
        assert!(w.squads[&mine].target_pos.is_some());
        // Active again: orders count and the rifles are loose.
        w.sandbox_apply(0, SandboxAction::SetEnemyStance(EnemyStance::Active), HERE).unwrap();
        assert!(!w.squads[&foe].hold_fire);
        w.apply_commands(1, &walk);
        w.step();
        assert!(w.squads[&foe].target_pos.is_some());
    }

    #[test]
    fn the_inspector_names_armor_facing_range_and_cover() {
        let mut w = sandbox();
        let tank = key_of(Faction::Soviet, SquadRole::LightTank);
        let mine = spawn(&mut w, &tank, SandboxOwner::Player, 0.0, 0.0);
        let foe = spawn(&mut w, &key_of(Faction::Wehrmacht, SquadRole::LightTank), SandboxOwner::Enemy, 0.0, 20.0);
        let face = |w: &mut SimWorld, yaw: f32| w.squads.get_mut(&foe).unwrap().facing_yaw = yaw;
        // Nose to the shooter, then tail.
        face(&mut w, std::f32::consts::PI);
        let front = w.matchup(mine, foe).unwrap();
        face(&mut w, 0.0);
        let rear = w.matchup(mine, foe).unwrap();
        let (a, t) = (&w.squads[&mine], &w.squads[&foe]);
        assert!((front.distance - 20.0).abs() < 0.01 && front.in_range());
        assert_eq!((front.rear, rear.rear), (false, true));
        assert_eq!((front.armor, rear.armor), (t.armor_front, t.armor_rear));
        assert_eq!(front.penetration, a.weapon.interp_penetration(20.0));
        assert_eq!(front.pen_chance(), penetration_ratio(front.penetration, front.armor));
        assert!(rear.pen_chance() >= front.pen_chance() && rear.dps() > 0.0);
        let ttk = rear.time_to_kill().unwrap();
        assert!((ttk - t.total_hp() / rear.dps()).abs() < 1e-3);
        // A veteran target of the same hull is no easier; a veteran shooter is no worse.
        w.sandbox_apply(0, SandboxAction::SetVeterancy { squads: vec![mine], level: 3 }, HERE).unwrap();
        assert!(w.matchup(mine, foe).unwrap().dps() >= rear.dps());
        // Out of range the tank does nothing here, but the bands still say what it would.
        w.squads.get_mut(&foe).unwrap().z = 100.0;
        let far = w.matchup(mine, foe).unwrap();
        assert!(!far.in_range() && far.dps() == 0.0 && far.time_to_kill().is_none());
        assert!(far.bands.iter().all(|&(_, dps)| dps > 0.0));
        // No matchup with a friend or with nobody.
        let friend = spawn(&mut w, &tank, SandboxOwner::Player, 10.0, 0.0);
        assert!(w.matchup(mine, friend).is_none() && w.matchup(mine, 9999).is_none());
    }

    #[test]
    fn cover_and_suppression_lower_the_reading() {
        let mut w = sandbox();
        let mine = spawn(&mut w, &key_of(Faction::Soviet, SquadRole::LineInfantry), SandboxOwner::Player, 0.0, 0.0);
        let foe = spawn(&mut w, &key_of(Faction::Wehrmacht, SquadRole::LineInfantry), SandboxOwner::Enemy, 0.0, 20.0);
        let open = w.matchup(mine, foe).unwrap();
        assert_eq!((open.cover, open.cover_accuracy, open.cover_damage), (CoverLevel::Open, 1.0, 1.0));
        w.squads.get_mut(&foe).unwrap().cover = CoverLevel::Heavy;
        let heavy = w.matchup(mine, foe).unwrap();
        assert_eq!(heavy.cover, CoverLevel::Heavy);
        let (acc, dmg, _) = w.squads[&mine].weapon.received_cover_mods_on(false, CoverLevel::Heavy, false);
        assert_eq!((heavy.cover_accuracy, heavy.cover_damage), (acc, dmg));
        assert!((heavy.dps() / open.dps() - acc * dmg).abs() < 0.02, "{} {}", heavy.dps(), open.dps());
        let sq = w.squads.get_mut(&mine).unwrap();
        sq.suppression = 0.4;
        sq.refresh_suppression_status();
        let shaken = w.matchup(mine, foe).unwrap();
        assert!(shaken.dps() < heavy.dps() * 0.2);
    }

    /// The reading is what the battle deals: a line squad shoots for two minutes at targets
    /// that are healed every tick.
    #[test]
    fn the_reading_agrees_with_the_battle() {
        for (faction, role, dist) in [
            (Faction::Soviet, SquadRole::LineInfantry, 20.0),
            (Faction::Wehrmacht, SquadRole::LineInfantry, 30.0),
            (Faction::Soviet, SquadRole::AtGun, 28.0),
        ] {
            let mut w = sandbox();
            w.sandbox_apply(0, SandboxAction::SetEnemyStance(EnemyStance::Targets), HERE).unwrap();
            let target = if role == SquadRole::AtGun { SquadRole::LightTank } else { SquadRole::LineInfantry };
            let mine = spawn(&mut w, &key_of(faction, role), SandboxOwner::Player, 0.0, 0.0);
            let foe = spawn(&mut w, &key_of(Faction::Wehrmacht, target), SandboxOwner::Enemy, 0.0, dist);
            // A gun crew looks at its target; the fire has settled in before the clock starts.
            w.squads.get_mut(&mine).unwrap().facing_yaw = 0.0;
            let mut dealt = 0.0;
            let mut said = 0.0;
            for tick in 0..(8 * 140) {
                heal_fully(w.squads.get_mut(&foe).unwrap());
                let full = w.squads[&foe].total_hp();
                if tick >= 160 {
                    said += w.matchup(mine, foe).unwrap().dps() * SIM_DT;
                }
                w.step();
                if tick >= 160 {
                    dealt += full - w.squads[&foe].total_hp();
                }
            }
            let ratio = dealt / said;
            assert!((0.75..1.25).contains(&ratio), "{faction:?} {role:?}: dealt {dealt}, read {said}");
        }
    }

    #[test]
    fn instant_buildings_wait_for_their_builder() {
        let mut w = sandbox();
        w.sandbox_apply(0, SandboxAction::SetInstantProduction(true), HERE).unwrap();
        w.sandbox_apply(0, SandboxAction::FillResources, HERE).unwrap();
        let b = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().clone();
        w.buildings.push(crate::PlacedBuilding { id: 900, kind: BuildingKind::Barracks, x: b.x + 25.0, build_progress: 0.0, ..b });
        w.step();
        assert_eq!(w.buildings.iter().find(|b| b.id == 900).unwrap().build_progress, 0.0);
        w.buildings.iter_mut().find(|b| b.id == 900).unwrap().build_progress = 0.1;
        w.step();
        assert!(w.buildings.iter().find(|b| b.id == 900).unwrap().build_progress >= ALMOST_BUILT);
    }
}
