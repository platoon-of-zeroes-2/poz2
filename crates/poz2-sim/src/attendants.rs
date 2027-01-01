//! Building-spawned attendants: the walking medics and repair pioneers that retail CoH2 base
//! structures put on the field once their research (or bunker upgrade) is done.
//!
//! - Soviet HQ (`hq_mp`) with Field Infirmary (`hq_healing_aura_mp`): two [`AttendantKind::Medic`].
//! - Wehrmacht Medic Station bunker ([`BunkerUpgrade::Medic`]): as many medics, as far and as
//!   fast as `bunker_mp` says, each mending one man at a time ([`BuildingAttendant::one_man`]).
//! - OKW Battlegroup HQ with Field Medics ([`BuildingTech::OkwBattlegroupMedics`]): two medics.
//! - OKW Mechanized Regiment HQ with Repair Pioneers ([`BuildingTech::OkwRepairPioneers`]),
//!   repair bunkers and stations: as many [`AttendantKind::RepairPioneer`] as their files say.
//!
//! How far from home they work, and how many repair soldiers and bunker medics there are and
//! how fast they mend, comes from the building's `repair_station_ext`
//! ([`crate::construction::repair_stations`]).
//!
//! The healing and repairing of these structures happens only through live attendants: an
//! attendant walks to the nearest wounded friendly squad (or damaged vehicle) within
//! its station's radius of its home, works on it while in reach, and walks back to its
//! idle post when nothing needs it. Attendants take blast damage and enemy small-arms fire;
//! a dead one comes back [`ATTENDANT_RESPAWN_SECS`] later while its building still stands, and
//! all of them vanish with their building. Retail soldier figures (`german_medic_mp`,
//! `usf_medic_mp`, `brit_medic_mp`): 80 hit points, 3.0 m/s.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::protocol::{BuildingKind, BuildingTech, BunkerUpgrade, Faction, FieldDefenseKind};
use crate::{
    PlayerId, SIM_DT, SIM_TICK_HZ, ShotEvent, SimWorld, SquadId, SquadRole, TeamId,
    clear_criticals_if_repaired, dist_sq, faction_has_hq_medics,
};

/// Medics each structure but the Medical Bunker keeps on the field. Retail keeps three, each
/// mending one man at 5 a second; here such a medic mends the whole squad he kneels by at
/// [`MEDIC_HEAL_HP_PER_SEC`] a man. The maintainer settled the bunker only (2027-01-01); the
/// others wait for a decision of their own (`docs/bug-log.md`).
pub const ATTENDANTS_PER_SOURCE: usize = 2;
/// The building of the Medical Bunker.
pub const MEDIC_BUNKER: &str = "bunker_mp";
/// Retail medic soldier hit points (`german_medic_mp` / `usf_medic_mp` / `brit_medic_mp`).
pub const ATTENDANT_MAX_HP: f32 = 80.0;
/// Retail medic soldier walking speed (m/s).
pub const ATTENDANT_SPEED: f32 = 3.0;
/// Seconds before a killed attendant walks out of its building again.
pub const ATTENDANT_RESPAWN_SECS: f32 = 15.0;
/// A medic kneels and heals within this distance of its squad (m).
pub const MEDIC_WORK_REACH_M: f32 = 3.2;
/// A repair pioneer welds within this distance of its vehicle (m).
pub const PIONEER_WORK_REACH_M: f32 = 4.0;
/// How far a gun pit's rim is from its middle (m): that much farther off he works on one.
const PIT_RIM_M: f32 = 3.0;
/// Hit points per second one medic restores to each wounded soldier of its squad, where the
/// station does not go by its file ([`ATTENDANTS_PER_SOURCE`]).
pub const MEDIC_HEAL_HP_PER_SEC: f32 = 4.5;
/// Distance of an attendant's idle post from its building's centre (m).
pub const ATTENDANT_IDLE_OFFSET_M: f32 = 4.5;
/// A repaired vehicle back at this share of its hit points has its engine working again
/// (Milestone 33: full health, the same rule as every other repairable critical).
pub const PIONEER_ENGINE_FIX_RATIO: f32 = crate::CRITICAL_REPAIR_RATIO;
/// A squad hit within this many seconds is in combat: most stations leave it alone.
const MEDIC_OUT_OF_COMBAT_SECS: u64 = 4;

/// What an attendant does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttendantKind {
    /// Heals wounded friendly infantry.
    Medic,
    /// Repairs damaged friendly vehicles.
    RepairPioneer,
}

/// The structure an attendant belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AttendantSource {
    /// [`crate::PlacedBuilding::id`] (Soviet HQ, OKW Battlegroup HQ, OKW Mechanized HQ).
    Building(u32),
    /// [`crate::FieldDefense::id`] (Wehrmacht Medical Bunker).
    FieldDefense(u32),
}

/// One walking medic or repair pioneer on the field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingAttendant {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub faction: Faction,
    pub kind: AttendantKind,
    pub source: AttendantSource,
    /// Centre of the parent structure.
    pub home_x: f32,
    pub home_z: f32,
    pub x: f32,
    pub z: f32,
    /// Same convention as [`crate::Squad::facing_yaw`]: `atan2(dx, dz)`.
    pub facing_yaw: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub speed: f32,
    pub alive: bool,
    /// 0.0 while alive; counts down from [`ATTENDANT_RESPAWN_SECS`] after a death.
    pub respawn_secs: f32,
    pub target_squad: Option<SquadId>,
    /// True while kneeling to heal or welding a vehicle.
    pub working: bool,
    pub cur_speed: f32,
    /// Index among its structure's attendants (picks the idle post).
    #[serde(default)]
    pub slot: u8,
    /// How far from home it looks for work (m).
    pub radius_m: f32,
    /// Hit points a second it restores.
    pub rate: f32,
    /// It leaves alone who is in combat.
    pub spares_combat: bool,
    /// It mends the army's gun pits when no vehicle needs it.
    #[serde(default)]
    pub mends_emplacements: bool,
    /// It tends one man at a time, and nobody another medic tends (`has_other_healer`).
    #[serde(default)]
    pub one_man: bool,
    /// How far the healing aura reaches that it carries (m), 0 without one.
    #[serde(default)]
    pub aura_m: f32,
}

impl BuildingAttendant {
    /// Where this attendant waits when nothing needs it: [`ATTENDANT_IDLE_OFFSET_M`] from
    /// home, on the side facing the map centre, the two slots either side of that line.
    pub fn idle_post(&self) -> (f32, f32) {
        idle_post(self.home_x, self.home_z, self.slot)
    }

    fn work_reach(&self) -> f32 {
        match self.kind {
            AttendantKind::Medic => MEDIC_WORK_REACH_M,
            AttendantKind::RepairPioneer => PIONEER_WORK_REACH_M,
        }
    }
}

fn idle_post(home_x: f32, home_z: f32, slot: u8) -> (f32, f32) {
    let len = (home_x * home_x + home_z * home_z).sqrt();
    let base = if len > 0.5 {
        (-home_x).patan2(-home_z)
    } else {
        std::f32::consts::FRAC_PI_2
    };
    let spread = 0.7 * (f32::from(slot) - (ATTENDANTS_PER_SOURCE as f32 - 1.0) * 0.5) * 2.0;
    let a = base + spread;
    (
        home_x + a.psin() * ATTENDANT_IDLE_OFFSET_M,
        home_z + a.pcos() * ATTENDANT_IDLE_OFFSET_M,
    )
}

/// The first wounded man of `sq` no medic `tends` (squad, man).
fn untended_man(sq: &crate::Squad, tended: &[(SquadId, usize)]) -> Option<usize> {
    (sq.model_hps.iter().enumerate())
        .find(|(man, hp)| **hp < sq.hp_per_model - 0.01 && !tended.contains(&(sq.id, *man)))
        .map(|(man, _)| man)
}

/// A structure that should keep attendants this tick.
struct WantedSource {
    source: AttendantSource,
    /// The building its [`StationProfile`] is read from.
    ebp: String,
    owner: PlayerId,
    team: TeamId,
    faction: Faction,
    kind: AttendantKind,
    x: f32,
    z: f32,
}

impl SimWorld {
    /// The live attendants of one structure.
    pub fn attendants_of(
        &self,
        source: AttendantSource,
    ) -> impl Iterator<Item = &BuildingAttendant> {
        self.attendants.iter().filter(move |a| a.source == source)
    }

    fn wanted_attendant_sources(&self) -> Vec<WantedSource> {
        let mut out = Vec::new();
        for b in &self.buildings {
            if !b.is_complete() {
                continue;
            }
            let Some(p) = self.players.get(b.owner as usize) else {
                continue;
            };
            let kind = match b.kind {
                BuildingKind::Hq if p.unlocked_medics && faction_has_hq_medics(p.faction) => {
                    AttendantKind::Medic
                }
                BuildingKind::Barracks
                    if p.faction == Faction::Okw
                        && p.building_techs
                            .contains(&BuildingTech::OkwBattlegroupMedics) =>
                {
                    AttendantKind::Medic
                }
                BuildingKind::SupportDepot
                    if p.faction == Faction::Okw
                        && p.building_techs.contains(&BuildingTech::OkwRepairPioneers) =>
                {
                    AttendantKind::RepairPioneer
                }
                _ => continue,
            };
            let ebp = crate::construction::construction_markers::building_marker_ebp(p.faction, b.kind);
            out.push(WantedSource {
                source: AttendantSource::Building(b.id),
                ebp: ebp.unwrap_or_default().to_string(),
                owner: b.owner,
                team: b.team,
                faction: p.faction,
                kind,
                x: b.x,
                z: b.z,
            });
        }
        for d in &self.field_defenses {
            if d.kind == FieldDefenseKind::Bunker
                && d.bunker_upgrade.has(BunkerUpgrade::Medic)
                && !d.destroyed
                && d.hp > 0.0
                && d.build_progress >= 0.999
            {
                out.push(WantedSource {
                    source: AttendantSource::FieldDefense(d.id),
                    ebp: MEDIC_BUNKER.to_string(),
                    owner: d.owner,
                    team: d.team,
                    faction: d.faction,
                    kind: AttendantKind::Medic,
                    x: d.x,
                    z: d.z,
                });
            }
        }
        // Retail repair bunkers and stations, and forward HQs (milestone 25).
        for (id, kind) in self.retail_attendant_sources() {
            if let Some(d) = self.field_defenses.iter().find(|d| d.id == id) {
                let ebp = if kind == AttendantKind::RepairPioneer && self.is_forward_assembly(id) {
                    "brit_forward_hq_repair_mp"
                } else {
                    self.retail_placed.get(&id).map_or("", |p| p.ebp.as_str())
                };
                out.push(WantedSource {
                    source: AttendantSource::FieldDefense(d.id),
                    ebp: ebp.to_string(),
                    owner: d.owner,
                    team: d.team,
                    faction: d.faction,
                    kind,
                    x: d.x,
                    z: d.z,
                });
            }
        }
        out
    }

    /// Spawn attendants for new structures and remove those of lost ones.
    pub(crate) fn sync_attendants(&mut self) {
        let wanted = self.wanted_attendant_sources();
        self.attendants.retain(|a| {
            wanted
                .iter()
                .any(|w| w.source == a.source && w.kind == a.kind && w.owner == a.owner)
        });
        for w in wanted {
            let Some(station) = self.stats.repair_station(&w.ebp, w.faction).filter(|s| s.kind == w.kind) else {
                continue;
            };
            let (radius_m, spares_combat, mends_emplacements) =
                (station.radius_m, station.spares_combat, station.mends_emplacements);
            let one_man = w.kind == AttendantKind::Medic && w.ebp == MEDIC_BUNKER;
            let (count, rate) = if one_man || w.kind == AttendantKind::RepairPioneer {
                (usize::from(station.count), station.rate)
            } else {
                (ATTENDANTS_PER_SOURCE, MEDIC_HEAL_HP_PER_SEC)
            };
            let aura_m = if one_man { station.aura_m.unwrap_or(0.0) } else { 0.0 };
            // "Valor & Gallantry!": British medics walk 5% faster (Milestone 70, BUG-290).
            let speed_mult = if w.faction == Faction::British && w.kind == AttendantKind::Medic {
                self.unit_type_bulletin_mult(w.owner, "brit_medic", crate::BulletinStat::MaxSpeed)
            } else {
                1.0
            };
            for slot in 0..count as u8 {
                if self
                    .attendants
                    .iter()
                    .any(|a| a.source == w.source && a.slot == slot)
                {
                    continue;
                }
                let id = self.next_attendant_id;
                self.next_attendant_id += 1;
                let (x, z) = idle_post(w.x, w.z, slot);
                self.attendants.push(BuildingAttendant {
                    id,
                    owner: w.owner,
                    team: w.team,
                    faction: w.faction,
                    kind: w.kind,
                    source: w.source,
                    home_x: w.x,
                    home_z: w.z,
                    x,
                    z,
                    facing_yaw: (x - w.x).patan2(z - w.z),
                    hp: ATTENDANT_MAX_HP,
                    max_hp: ATTENDANT_MAX_HP,
                    speed: ATTENDANT_SPEED * speed_mult,
                    alive: true,
                    respawn_secs: 0.0,
                    target_squad: None,
                    working: false,
                    cur_speed: 0.0,
                    slot,
                    radius_m,
                    rate,
                    spares_combat,
                    mends_emplacements,
                    one_man,
                    aura_m,
                });
            }
        }
    }

    /// The squad an attendant should go to: the nearest one needing it within reach of its
    /// home, preferring one its sibling is not already on. Who tends one man goes to the nearest
    /// squad with a wounded man nobody `tends` yet (squad, man).
    fn pick_attendant_target(&self, idx: usize, claimed: &[SquadId], tended: &[(SquadId, usize)]) -> Option<SquadId> {
        let a = &self.attendants[idx];
        let r2 = a.radius_m * a.radius_m;
        let tick = self.tick;
        let combat_ticks = u64::from(SIM_TICK_HZ) * MEDIC_OUT_OF_COMBAT_SECS;
        let mut best: Option<(bool, f32, SquadId)> = None;
        for sq in self.squads.values() {
            if sq.team != a.team
                || sq.models == 0
                || sq.boarded_in.is_some()
                || sq.garrisoned_in.is_some()
                || dist_sq(sq.x, sq.z, a.home_x, a.home_z) > r2
            {
                continue;
            }
            let wounded = if a.one_man {
                untended_man(sq, tended).is_some()
            } else {
                sq.model_hps.iter().any(|&hp| hp < sq.hp_per_model - 0.01)
            };
            if !wounded {
                continue;
            }
            let in_combat = sq.last_combat_tick.is_some_and(|t| tick.saturating_sub(t) < combat_ticks);
            let fits = match a.kind {
                AttendantKind::Medic => sq.role.is_infantry() && !sq.retreating,
                AttendantKind::RepairPioneer => sq.role.is_vehicle(),
            };
            if !fits || a.spares_combat && in_combat {
                continue;
            }
            let taken = !a.one_man && claimed.contains(&sq.id);
            let d2 = dist_sq(sq.x, sq.z, a.x, a.z);
            let better = match best {
                None => true,
                Some((bt, bd, _)) => (taken, d2) < (bt, bd),
            };
            if better {
                best = Some((taken, d2, sq.id));
            }
        }
        best.map(|(_, _, id)| id)
    }

    /// The damaged emplacement attendant `idx` mends when no vehicle needs it: the nearest.
    fn pick_attendant_emplacement(&self, idx: usize) -> Option<u32> {
        use FieldDefenseKind::{Bofors, MortarPit, SeventeenPounder};
        let a = &self.attendants[idx];
        self.field_defenses
            .iter()
            .filter(|d| a.mends_emplacements && d.team == a.team && !d.destroyed && d.build_progress >= 0.999)
            // Typed `commonwealth_emplacements` in their files.
            .filter(|d| matches!(d.kind, Bofors | MortarPit | SeventeenPounder) && d.hp < d.max_hp - 0.01)
            .filter(|d| dist_sq(d.x, d.z, a.home_x, a.home_z) <= a.radius_m * a.radius_m)
            .min_by(|p, q| dist_sq(p.x, p.z, a.x, a.z).total_cmp(&dist_sq(q.x, q.z, a.x, a.z)).then(p.id.cmp(&q.id)))
            .map(|d| d.id)
    }

    /// Per tick: spawn, respawn, walk, heal and repair.
    pub(crate) fn step_attendants(&mut self) {
        self.last_attendant_deaths.clear();
        self.sync_attendants();
        let mut claimed: Vec<(AttendantSource, SquadId)> = Vec::new();
        let mut tended: Vec<(SquadId, usize)> = Vec::new();
        for i in 0..self.attendants.len() {
            if !self.attendants[i].alive {
                let a = &mut self.attendants[i];
                a.respawn_secs -= SIM_DT;
                if a.respawn_secs <= 0.0 {
                    let (x, z) = idle_post(a.home_x, a.home_z, a.slot);
                    a.x = x;
                    a.z = z;
                    a.facing_yaw = (x - a.home_x).patan2(z - a.home_z);
                    a.hp = a.max_hp;
                    a.alive = true;
                    a.respawn_secs = 0.0;
                }
                continue;
            }
            let source = self.attendants[i].source;
            let sibling_claims: Vec<SquadId> = claimed
                .iter()
                .filter(|(s, _)| *s == source)
                .map(|&(_, id)| id)
                .collect();
            let target = self.pick_attendant_target(i, &sibling_claims, &tended);
            if let Some(t) = target {
                claimed.push((source, t));
            }
            let patient = if self.attendants[i].one_man {
                target.and_then(|t| untended_man(self.squads.get(&t)?, &tended).map(|man| (t, man)))
            } else {
                None
            };
            tended.extend(patient);
            let pit = if target.is_none() { self.pick_attendant_emplacement(i) } else { None };
            let pit_at = pit.and_then(|id| self.field_defenses.iter().find(|d| d.id == id)).map(|d| (d.x, d.z));
            let goal = target.and_then(|t| self.squads.get(&t)).map(|s| (s.x, s.z)).or(pit_at);
            // A pit is worked on from its rim.
            let reach = self.attendants[i].work_reach() + if pit.is_some() { PIT_RIM_M } else { 0.0 };
            let (ax, az) = (self.attendants[i].x, self.attendants[i].z);
            let (gx, gz, stop_at) = match goal {
                Some((x, z)) => (x, z, reach),
                None => {
                    let (x, z) = self.attendants[i].idle_post();
                    (x, z, 0.25)
                }
            };
            let d = dist_sq(ax, az, gx, gz).sqrt();
            let in_reach = d <= stop_at;
            let (nx, nz, speed) = if in_reach {
                (ax, az, 0.0)
            } else {
                let step = (self.attendants[i].speed * SIM_DT).min(d - stop_at * 0.9);
                let (mx, mz) = self.attendant_step(ax, az, gx, gz, step);
                (mx, mz, self.attendants[i].speed)
            };
            {
                let a = &mut self.attendants[i];
                a.target_squad = target;
                a.x = nx;
                a.z = nz;
                a.cur_speed = speed;
                if d > 0.05 && (speed > 0.0 || goal.is_some()) {
                    a.facing_yaw = (gx - ax).patan2(gz - az);
                }
                a.working = goal.is_some() && in_reach;
            }
            if !self.attendants[i].working {
                continue;
            }
            let kind = self.attendants[i].kind;
            if let Some(d) = pit.and_then(|id| self.field_defenses.iter_mut().find(|d| d.id == id)) {
                d.hp = (d.hp + self.attendants[i].rate * SIM_DT).min(d.max_hp);
                continue;
            }
            let Some(sq) = target.and_then(|t| self.squads.get_mut(&t)) else {
                continue;
            };
            let rate = self.attendants[i].rate * SIM_DT;
            for (man, hp) in sq.model_hps.iter_mut().enumerate() {
                if *hp < sq.hp_per_model && patient.is_none_or(|(_, his)| his == man) {
                    *hp = (*hp + rate).min(sq.hp_per_model);
                }
            }
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
            if kind == AttendantKind::RepairPioneer {
                if sq.hp_ratio() >= PIONEER_ENGINE_FIX_RATIO {
                    sq.engine_damaged = false;
                    sq.engine_damaged_ticks = 0;
                }
                clear_criticals_if_repaired(sq);
            }
        }
    }

    /// One walking step toward the goal, steering round blocked ground and kept on the map.
    fn attendant_step(&self, ax: f32, az: f32, gx: f32, gz: f32, step: f32) -> (f32, f32) {
        let heading = (gx - ax).patan2(gz - az);
        let bounds = self.playable_bounds().inset(1.0);
        let start_blocked = self.nav.is_blocked_world(ax, az);
        for turn in [0.0f32, 0.6, -0.6, 1.2, -1.2] {
            let h = heading + turn;
            let (x, z) = bounds.clamp(ax + h.psin() * step, az + h.pcos() * step);
            // Leaving a building's own footprint is always allowed.
            if start_blocked || !self.nav.is_blocked_world(x, z) {
                return (x, z);
            }
        }
        bounds.clamp(ax + heading.psin() * step, az + heading.pcos() * step)
    }

    /// Kill an attendant: it lies where it fell until it respawns at home.
    fn kill_attendant(&mut self, idx: usize) {
        let a = &mut self.attendants[idx];
        a.hp = 0.0;
        a.alive = false;
        a.working = false;
        a.cur_speed = 0.0;
        a.target_squad = None;
        a.respawn_secs = ATTENDANT_RESPAWN_SECS;
        let id = a.id;
        self.last_attendant_deaths.push(id);
    }

    /// Damage attendants inside a blast, each at his own distance through `profile`, like the
    /// men of a squad. `source_team` spares the firing team's own.
    pub(crate) fn blast_attendants(
        &mut self,
        (bx, bz): (f32, f32),
        radius: f32,
        max_dmg: f32,
        profile: &crate::stats::AoeProfile,
        source_team: Option<TeamId>,
    ) {
        if radius <= 0.0 || max_dmg <= 0.0 {
            return;
        }
        for i in 0..self.attendants.len() {
            let a = &mut self.attendants[i];
            if !a.alive || source_team == Some(a.team) {
                continue;
            }
            let d = dist_sq(a.x, a.z, bx, bz).sqrt();
            if d > radius {
                continue;
            }
            a.hp -= max_dmg * profile.falloff(d, radius);
            if a.hp <= 0.0 {
                self.kill_attendant(i);
            }
        }
    }

    /// Enemy squads with nothing better to shoot fire on exposed attendants in range.
    pub(crate) fn fire_at_attendants(&mut self) {
        let alive: Vec<usize> =
            (0..self.attendants.len()).filter(|&i| self.attendants[i].alive).collect();
        let targets: Vec<(TeamId, f32, f32)> = alive
            .iter()
            .map(|&i| &self.attendants[i])
            .map(|a| (a.team, a.x, a.z))
            .collect();
        for hit in self.fire_at_lone_men(&targets) {
            self.last_shots.extend(hit.shot);
            let idx = alive[hit.target];
            let a = &mut self.attendants[idx];
            if !a.alive {
                continue;
            }
            a.hp -= hit.damage;
            if a.hp <= 0.0 {
                self.kill_attendant(idx);
            }
        }
    }

    /// The fire of every squad with nothing better to shoot on `men` (team and place): lone
    /// men who are no squad, such as medics and fleeing gun crews. Each squad fires at the
    /// nearest enemy one it can see and hit.
    pub(crate) fn fire_at_lone_men(&self, men: &[(TeamId, f32, f32)]) -> Vec<LoneManHit> {
        let mut hits = Vec::new();
        if men.is_empty() {
            return hits;
        }
        for sh in self.squads.values() {
            if sh.models == 0
                || sh.boarded_in.is_some()
                || sh.retreating
                || sh.hold_fire
                || sh.weapon.is_mortar
                || matches!(sh.role, SquadRole::Mortar | SquadRole::RocketArtillery)
                || sh.weapon.damage <= 0.0
                || !sh.weapon_online()
                || !sh.is_deployed()
            {
                continue;
            }
            let range = sh.weapon.range_far.min(sh.vision_radius.max(1.0));
            let r2 = range * range;
            let nearest = men
                .iter()
                .enumerate()
                .filter(|(_, m)| m.0 != sh.team)
                .map(|(i, m)| (dist_sq(sh.x, sh.z, m.1, m.2), i))
                .filter(|&(d2, i)| {
                    // Milestone 55 (BUG-100): only a man the squad's team can see.
                    d2 <= r2 && self.is_point_visible_to_team(sh.team, men[i].1, men[i].2)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((_, target)) = nearest else {
                continue;
            };
            // A squad already fighting another squad keeps that fight.
            let busy = self.squads.values().any(|t| {
                t.team != sh.team
                    && t.models > 0
                    && t.boarded_in.is_none()
                    && !t.stealthed
                    && dist_sq(sh.x, sh.z, t.x, t.z) <= r2
                    && self.is_squad_visible_to_team(t.id, sh.team)
            });
            if busy {
                continue;
            }
            let (_, x, z) = men[target];
            if self.line_blocked_by_smoke(sh.x, sh.z, x, z)
                || self.hedgerow_blocks_direct_fire(sh, x, z)
            {
                continue;
            }
            let shooters = if sh.role.is_vehicle() {
                1.0
            } else {
                sh.models as f32
            };
            let acc = if sh.weapon.acc_mid > 0.0 {
                sh.weapon.acc_mid
            } else {
                0.5
            };
            let cooldown = sh.weapon.cooldown_secs.max(0.25);
            let dps = sh.weapon.damage * shooters * acc.min(1.0) / cooldown;
            let period = ((cooldown * SIM_TICK_HZ as f32).round() as u64).max(1);
            // One tracer per weapon cycle; the damage itself is spread over every tick.
            let visible = (self.tick + u64::from(sh.id)).is_multiple_of(period);
            hits.push(LoneManHit {
                target,
                shooter: sh.id,
                damage: dps * SIM_DT,
                shot: visible.then(|| ShotEvent {
                    shooter_id: Some(sh.id),
                    hardpoint: Some(sh.main_hardpoint()),
                    from: (sh.x, sh.z),
                    to: (x, z),
                    team: sh.team,
                    is_cannon: sh.weapon.is_cannon,
                    hit: true,
                    penetrated: true,
                    is_sniper: sh.is_true_sniper(),
                    sniper_kill: false,
                    weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
                }),
            });
        }
        hits
    }
}

/// One tick of a squad's fire on a lone man ([`SimWorld::fire_at_lone_men`]).
pub(crate) struct LoneManHit {
    /// Index into the men fired at.
    pub target: usize,
    pub shooter: SquadId,
    pub damage: f32,
    pub shot: Option<ShotEvent>,
}
