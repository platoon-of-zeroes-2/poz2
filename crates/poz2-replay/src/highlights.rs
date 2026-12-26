//! The moments of a recorded match worth jumping to: squads wiped out, tanks destroyed,
//! barrages and air strikes, changes of the victory point lead, and close calls.
//!
//! [`HighlightFinder`] looks at the world after every tick and never changes it.
//! [`HighlightScan`] plays a whole replay on a thread of its own and hands out what it has
//! found so far.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use poz2_sim::protocol::VehicleClass;
use poz2_sim::squad_kits::AbilityArchetype;
use poz2_sim::{
    ActiveGrenade, GrenadePayload, PlayerId, SIM_TICK_HZ, SimWorld, SquadId, SquadRole, TeamId,
};

use crate::oc2rec::RecordedCommand;
use crate::scrub::give_tick_commands;

const SECOND: u64 = SIM_TICK_HZ as u64;
/// How long before a highlight a jump to it lands, so that its build-up is seen.
pub const LEAD_IN_TICKS: u64 = 3 * SECOND;
/// Past this much of a highlight, "previous" goes back to its start and not to the one before.
const BACK_GRACE_TICKS: u64 = 2 * SECOND;

/// Losses of one kind on one side this close together are one highlight.
const MERGE_TICKS: u64 = 10 * SECOND;
const MERGE_M: f32 = 45.0;
/// Rounds of one barrage come no further apart than this.
const BARRAGE_GAP_TICKS: u64 = 15 * SECOND;
/// An infantry squad that costs this much, or has this many stars, is worth a highlight.
const DEAR_SQUAD_MP: f32 = 300.0;
const VETERAN_STARS: u8 = 2;
/// Mortars and field guns fire all match long. A barrage of guns on the map is only watched
/// when its shells hit at least this hard, as howitzers' do. Rocket racks always are.
const HEAVY_SHELL_DAMAGE: f32 = 120.0;
/// A salvo from guns on the map counts once it costs the enemy this many soldiers, or a unit.
const SALVO_SOLDIERS: u32 = 4;
const SALVO_TICKS: u64 = 15 * SECOND;
const SALVO_REACH_M: f32 = 45.0;
/// A side leads once it is this many victory points ahead.
const LEAD_MARGIN: i32 = 5;
/// Below this many victory points a side is close to losing.
pub const CLOSE_CALL_VP: i32 = 100;
/// A side that close which loses no points for this long has held on.
const HOLD_TICKS: u64 = 20 * SECOND;
/// Points lost after a hold before another one counts.
const HOLD_AGAIN_VP: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HighlightKind {
    SquadWipe,
    TankKill,
    Barrage,
    VpSwing,
    CloseCall,
}

impl HighlightKind {
    pub const ALL: [HighlightKind; 5] = [
        HighlightKind::SquadWipe,
        HighlightKind::TankKill,
        HighlightKind::Barrage,
        HighlightKind::VpSwing,
        HighlightKind::CloseCall,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub tick: u64,
    pub kind: HighlightKind,
    /// The side it was good for.
    pub team: TeamId,
    pub label: String,
    /// Where on the map, for the camera. Victory point highlights have no place.
    pub pos: Option<(f32, f32)>,
    /// Losses taken together, and the tick of the last of them.
    count: u32,
    last_tick: u64,
}

impl Highlight {
    pub fn new(
        tick: u64,
        kind: HighlightKind,
        team: TeamId,
        label: impl Into<String>,
        pos: Option<(f32, f32)>,
    ) -> Self {
        Self {
            tick,
            kind,
            team,
            label: label.into(),
            pos,
            count: 1,
            last_tick: tick,
        }
    }

    /// The tick a jump to this highlight lands on.
    pub fn start(&self) -> u64 {
        self.tick.saturating_sub(LEAD_IN_TICKS)
    }
}

/// The first highlight that starts after `tick`. `list` is in tick order.
pub fn next_after(list: &[Highlight], tick: u64) -> Option<&Highlight> {
    list.iter().find(|h| h.start() > tick)
}

/// The highlight "previous" goes to from `tick`: the last that started a moment ago or longer.
pub fn prev_before(list: &[Highlight], tick: u64) -> Option<&Highlight> {
    list.iter()
        .rev()
        .find(|h| h.start().saturating_add(BACK_GRACE_TICKS) < tick)
}

/// What the finder remembers of a squad from the tick before.
struct Seen {
    owner: PlayerId,
    team: TeamId,
    name: String,
    role: SquadRole,
    pos: (f32, f32),
    models: u32,
    dear: bool,
}

/// A squad or vehicle that left the field this tick.
struct Fallen {
    id: SquadId,
    seen: Seen,
}

/// A barrage by guns on the map, watched for what it costs the enemy.
struct Salvo {
    tick: u64,
    team: TeamId,
    name: String,
    target: (f32, f32),
    last_fired: u64,
    soldiers: u32,
    units: u32,
    told: bool,
}

/// How one side stands on victory points.
#[derive(Default, Clone, Copy)]
struct VpWatch {
    vp: i32,
    last_loss: u64,
    warned: bool,
    /// The points it had when it last held on.
    held_at: Option<i32>,
}

/// Finds highlights in a match watched tick by tick, from any tick on.
#[derive(Default)]
pub struct HighlightFinder {
    found: Vec<Highlight>,
    started: bool,
    squads: BTreeMap<SquadId, Seen>,
    /// Squads lost so far, by owner and unit name.
    lost: BTreeMap<(PlayerId, String), u32>,
    last_round: Option<u32>,
    last_loiter: Option<u32>,
    salvos: BTreeMap<SquadId, Salvo>,
    vp: [VpWatch; 2],
    leader: Option<TeamId>,
}

impl HighlightFinder {
    /// What was found so far, in tick order.
    pub fn found(&self) -> &[Highlight] {
        &self.found
    }

    /// Look at `world` after a tick. True when [`Self::found`] changed.
    pub fn look(&mut self, world: &SimWorld) -> bool {
        let first = !std::mem::replace(&mut self.started, true);
        let before = &self.lost;
        let mut newly_lost: Vec<(PlayerId, String, u32)> = Vec::new();
        for (owner, stats) in world.match_stats.players.iter().enumerate() {
            for (name, unit) in &stats.unit_stats {
                let key = (owner as PlayerId, name.clone());
                let more = unit.lost.saturating_sub(before.get(&key).copied().unwrap_or(0));
                if more > 0 {
                    newly_lost.push((key.0, key.1, more));
                }
            }
        }
        for (owner, name, more) in &newly_lost {
            *self.lost.entry((*owner, name.clone())).or_default() += more;
        }

        let mut soldiers_lost: Vec<(TeamId, (f32, f32), u32)> = Vec::new();
        let mut fallen = self.follow_squads(world, &mut soldiers_lost);
        let rounds = self.new_offmap_rounds(world);
        let loiters = self.new_loiters(world);
        if first {
            // The match as it stands is where the watching starts.
            self.start_victory_points(world);
            return false;
        }

        let mut changed = false;
        for (owner, name, more) in newly_lost {
            for _ in 0..more {
                let Some(at) = fallen
                    .iter()
                    .position(|f| f.seen.owner == owner && f.seen.name == name)
                else {
                    break;
                };
                let gone = fallen.swap_remove(at);
                changed |= self.note_loss(world, &gone);
                self.charge_salvos(gone.seen.team, gone.seen.pos, 0, 1);
            }
        }
        for (team, pos, soldiers) in soldiers_lost {
            self.charge_salvos(team, pos, soldiers, 0);
        }
        for (team, name, pos) in rounds.into_iter().chain(loiters) {
            changed |= self.note_barrage(world.tick, team, name, pos);
        }
        changed |= self.watch_salvos(world);
        changed |= self.watch_victory_points(world);
        changed
    }

    /// Bring the remembered squads up to date. Returns the ones that are gone, and adds the
    /// soldiers that fell and where.
    fn follow_squads(
        &mut self,
        world: &SimWorld,
        soldiers_lost: &mut Vec<(TeamId, (f32, f32), u32)>,
    ) -> Vec<Fallen> {
        let alive = |id: &SquadId| world.squads.get(id).is_some_and(|s| s.models > 0);
        let gone: Vec<SquadId> = self.squads.keys().filter(|id| !alive(id)).copied().collect();
        let mut fallen = Vec::new();
        for id in gone {
            if let Some(seen) = self.squads.remove(&id) {
                if !seen.role.is_vehicle() {
                    soldiers_lost.push((seen.team, seen.pos, seen.models));
                }
                fallen.push(Fallen { id, seen });
            }
        }
        for (id, s) in world.squads.iter().filter(|(_, s)| s.models > 0) {
            let dear = s.role.is_team_weapon()
                || s.cost_mp >= DEAR_SQUAD_MP
                || s.vet_level >= VETERAN_STARS;
            match self.squads.get_mut(id) {
                Some(seen) => {
                    if s.models < seen.models && !s.role.is_vehicle() {
                        soldiers_lost.push((s.team, (s.x, s.z), seen.models - s.models));
                    }
                    if seen.name != s.display_name {
                        seen.name.clone_from(&s.display_name);
                    }
                    seen.owner = s.owner;
                    seen.team = s.team;
                    seen.role = s.role;
                    seen.pos = (s.x, s.z);
                    seen.models = s.models;
                    seen.dear = dear;
                }
                None => {
                    self.squads.insert(
                        *id,
                        Seen {
                            owner: s.owner,
                            team: s.team,
                            name: s.display_name.clone(),
                            role: s.role,
                            pos: (s.x, s.z),
                            models: s.models,
                            dear,
                        },
                    );
                }
            }
        }
        fallen
    }

    fn note_loss(&mut self, world: &SimWorld, gone: &Fallen) -> bool {
        let seen = &gone.seen;
        let kind = match VehicleClass::classify(&seen.name, seen.role) {
            Some(VehicleClass::Medium | VehicleClass::Heavy) => HighlightKind::TankKill,
            None if seen.dear => HighlightKind::SquadWipe,
            _ => return false,
        };
        let winner = other_team(seen.team);
        let tick = world.tick;
        if let Some(h) = self.found.iter_mut().rev().find(|h| {
            h.kind == kind
                && h.team == winner
                && tick.saturating_sub(h.last_tick) <= MERGE_TICKS
                && h.pos.is_some_and(|p| distance(p, seen.pos) <= MERGE_M)
        }) {
            h.count += 1;
            h.last_tick = tick;
            h.label = match kind {
                HighlightKind::TankKill => format!("{} tanks destroyed", h.count),
                _ => format!("{} squads wiped out", h.count),
            };
            return true;
        }
        let verb = match kind {
            HighlightKind::TankKill => "destroyed",
            _ => "wiped out",
        };
        let killer = world
            .m53
            .wipes
            .iter()
            .find(|w| w.victim_id == gone.id)
            .and_then(|w| world.squads.get(&w.killer_id))
            .filter(|k| k.team != seen.team);
        let label = match killer {
            Some(killer) => format!("{} {verb} by {}", seen.name, killer.display_name),
            None => format!("{} {verb}", seen.name),
        };
        self.add(Highlight::new(tick, kind, winner, label, Some(seen.pos)));
        true
    }

    /// Off-map rounds called in since the last look: side, ability and aim point.
    fn new_offmap_rounds(&mut self, world: &SimWorld) -> Vec<(TeamId, String, (f32, f32))> {
        let known = self.last_round;
        let new = |g: &&ActiveGrenade| known.is_none_or(|last| g.id > last);
        let rounds = world
            .grenades
            .iter()
            .filter(new)
            .filter(|g| is_offmap_round(g))
            .map(|g| (g.owner_team, g.source_name.clone(), (g.target_x, g.target_z)))
            .collect();
        self.last_round = world.grenades.iter().map(|g| g.id).max().max(known);
        rounds
    }

    /// Aircraft that began to circle a target since the last look.
    fn new_loiters(&mut self, world: &SimWorld) -> Vec<(TeamId, String, (f32, f32))> {
        let known = self.last_loiter;
        let all = world.active_loiter_strikes();
        self.last_loiter = all.iter().map(|l| l.id).max().max(known);
        all.into_iter()
            .filter(|l| known.is_none_or(|last| l.id > last))
            .map(|l| (l.team, plain_name(&l.ability), (l.center_x, l.center_z)))
            .collect()
    }

    fn note_barrage(&mut self, tick: u64, team: TeamId, name: String, pos: (f32, f32)) -> bool {
        if let Some(h) = self.found.iter_mut().rev().find(|h| {
            h.kind == HighlightKind::Barrage
                && h.team == team
                && h.label == name
                && tick.saturating_sub(h.last_tick) <= BARRAGE_GAP_TICKS
        }) {
            h.last_tick = tick;
            return false;
        }
        self.add(Highlight::new(tick, HighlightKind::Barrage, team, name, Some(pos)));
        true
    }

    /// Put down a loss of `team` to every enemy salvo that falls around it.
    fn charge_salvos(&mut self, team: TeamId, pos: (f32, f32), soldiers: u32, units: u32) {
        for salvo in self.salvos.values_mut() {
            if salvo.team != team && distance(salvo.target, pos) <= SALVO_REACH_M {
                salvo.soldiers += soldiers;
                salvo.units += units;
            }
        }
    }

    fn watch_salvos(&mut self, world: &SimWorld) -> bool {
        let tick = world.tick;
        let mut firing: Vec<(SquadId, TeamId, &str, (f32, f32))> = Vec::new();
        for (id, s) in &world.squads {
            if let Some(b) = &s.active_barrage {
                firing.push((*id, s.team, &s.display_name, (b.target_x, b.target_z)));
            }
        }
        for b in &world.m23.barrages {
            let harmless = matches!(
                b.archetype,
                AbilityArchetype::BarrageSmoke | AbilityArchetype::BarrageFlare
            );
            if !harmless && !b.is_mortar && b.damage >= HEAVY_SHELL_DAMAGE {
                firing.push((b.squad_id, b.team, &b.name, b.target));
            }
        }
        for (id, team, name, target) in firing {
            let same = self.salvos.get_mut(&id).filter(|s| s.target == target);
            match same {
                Some(salvo) => salvo.last_fired = tick,
                None => {
                    self.salvos.insert(
                        id,
                        Salvo {
                            tick,
                            team,
                            name: format!("{name} barrage"),
                            target,
                            last_fired: tick,
                            soldiers: 0,
                            units: 0,
                            told: false,
                        },
                    );
                }
            }
        }
        self.salvos
            .retain(|_, s| tick.saturating_sub(s.last_fired) <= SALVO_TICKS);
        let mut hits = Vec::new();
        for salvo in self.salvos.values_mut() {
            if !salvo.told && (salvo.soldiers >= SALVO_SOLDIERS || salvo.units > 0) {
                salvo.told = true;
                hits.push(Highlight::new(
                    salvo.tick,
                    HighlightKind::Barrage,
                    salvo.team,
                    salvo.name.clone(),
                    Some(salvo.target),
                ));
            }
        }
        // Two racks firing at one place are one barrage.
        hits.retain(|hit| {
            !self.found.iter().any(|h| {
                h.kind == hit.kind
                    && h.team == hit.team
                    && h.label == hit.label
                    && h.tick.abs_diff(hit.tick) <= BARRAGE_GAP_TICKS
                    && h.pos.zip(hit.pos).is_some_and(|(a, b)| distance(a, b) <= SALVO_REACH_M)
            })
        });
        let any = !hits.is_empty();
        for hit in hits {
            self.add(hit);
        }
        any
    }

    fn start_victory_points(&mut self, world: &SimWorld) {
        for (watch, &vp) in self.vp.iter_mut().zip(&world.team_vp) {
            *watch = VpWatch {
                vp,
                last_loss: world.tick,
                // A match set to so few points starts below the mark.
                warned: vp < CLOSE_CALL_VP,
                held_at: (vp < CLOSE_CALL_VP).then_some(vp),
            };
        }
        self.leader = ahead(world.team_vp);
    }

    fn watch_victory_points(&mut self, world: &SimWorld) -> bool {
        if !world.rules.victory_mode.drains_victory_points() {
            return false;
        }
        let mut changed = false;
        let tick = world.tick;
        let now = world.team_vp;
        if let Some(team) = ahead(now)
            && self.leader != Some(team)
        {
            // The first lead of a match is no swing.
            if self.leader.is_some() {
                let [own, other] = [now[team as usize], now[other_team(team) as usize]];
                let label = format!("{} take the lead {own}-{other}", side_name(world, team));
                self.add(Highlight::new(tick, HighlightKind::VpSwing, team, label, None));
                changed = true;
            }
            self.leader = Some(team);
        }
        for team in [0u8, 1] {
            let i = team as usize;
            let mut watch = self.vp[i];
            let vp = now[i];
            if vp != watch.vp {
                watch.last_loss = tick;
                watch.vp = vp;
            }
            if vp < CLOSE_CALL_VP && !watch.warned {
                watch.warned = true;
                let label = format!("{} down to {vp} VP", side_name(world, team));
                let enemy = other_team(team);
                self.add(Highlight::new(tick, HighlightKind::CloseCall, enemy, label, None));
                changed = true;
            }
            let fresh = watch.held_at.is_none_or(|held| held - vp >= HOLD_AGAIN_VP);
            if (1..CLOSE_CALL_VP).contains(&vp)
                && fresh
                && now[other_team(team) as usize] > vp
                && tick.saturating_sub(watch.last_loss) >= HOLD_TICKS
            {
                watch.held_at = Some(vp);
                let label = format!("{} hold on at {vp} VP", side_name(world, team));
                let at = watch.last_loss;
                self.add(Highlight::new(at, HighlightKind::CloseCall, team, label, None));
                changed = true;
            }
            self.vp[i] = watch;
        }
        changed
    }

    fn add(&mut self, h: Highlight) {
        let at = self.found.partition_point(|o| o.tick <= h.tick);
        self.found.insert(at, h);
    }
}

/// A round of an off-map commander barrage or an air strike. They have no squad behind them
/// and are launched 20 m short of where they land, along one axis or both.
fn is_offmap_round(g: &ActiveGrenade) -> bool {
    let d = (g.target_x - g.start_x).hypot(g.target_z - g.start_z);
    g.source_squad.is_none()
        && g.source_role == SquadRole::LineInfantry
        && !g.source_name.is_empty()
        && matches!(
            g.payload,
            GrenadePayload::Blast | GrenadePayload::Shell { .. } | GrenadePayload::IncendiaryShell
        )
        && ((19.0..=21.0).contains(&d) || (27.9..=28.7).contains(&d))
}

/// `p47_rocket_attack` as a reader would write it: `P47 rocket attack`.
fn plain_name(stem: &str) -> String {
    let words = stem.trim_end_matches("_mp").replace('_', " ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Air strike".to_string(),
    }
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn other_team(team: TeamId) -> TeamId {
    1 - team.min(1)
}

fn ahead(vp: [i32; 2]) -> Option<TeamId> {
    match vp[0] - vp[1] {
        d if d >= LEAD_MARGIN => Some(0),
        d if d <= -LEAD_MARGIN => Some(1),
        _ => None,
    }
}

/// "Allies" or "Axis", or the team's number when both sides or a mix of armies would share it.
fn side_name(world: &SimWorld, team: TeamId) -> String {
    let allied = |t: TeamId| {
        let mut side = world.players.iter().filter(|p| p.team == t);
        let first = side.next()?.faction.is_allies();
        side.all(|p| p.faction.is_allies() == first).then_some(first)
    };
    match (allied(team), allied(other_team(team))) {
        (Some(true), Some(false)) => "Allies".to_string(),
        (Some(false), Some(true)) => "Axis".to_string(),
        _ => format!("Team {}", team + 1),
    }
}

#[derive(Default)]
struct ScanShared {
    found: Mutex<Vec<Highlight>>,
    revision: AtomicU64,
    tick: AtomicU64,
    done: AtomicBool,
    cancel: AtomicBool,
}

/// A replay being searched for highlights in the background. Dropping it stops the search.
pub struct HighlightScan {
    shared: Arc<ScanShared>,
    first_tick: u64,
    total_ticks: u64,
}

impl HighlightScan {
    /// Search the match that starts as `start` and is played by `commands`.
    pub fn start(
        mut start: SimWorld,
        commands: Vec<RecordedCommand>,
        total_ticks: u64,
    ) -> std::io::Result<Self> {
        // Playback shows what was recorded after the match was won, so the search does too.
        start.continue_after_victory = true;
        let shared = Arc::new(ScanShared::default());
        shared.tick.store(start.tick, Ordering::Relaxed);
        let scan = Self {
            shared: Arc::clone(&shared),
            first_tick: start.tick,
            total_ticks,
        };
        std::thread::Builder::new()
            .name("replay-highlights".into())
            .spawn(move || search(start, &commands, total_ticks, &shared))?;
        Ok(scan)
    }

    /// Goes up whenever the list changes.
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    pub fn found(&self) -> Vec<Highlight> {
        self.shared
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn is_done(&self) -> bool {
        self.shared.done.load(Ordering::Acquire)
    }

    /// How much of the match has been searched, 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.is_done() {
            return 1.0;
        }
        let whole = self.total_ticks.saturating_sub(self.first_tick).max(1);
        let tick = self.shared.tick.load(Ordering::Relaxed);
        (tick.saturating_sub(self.first_tick) as f32 / whole as f32).min(1.0)
    }
}

impl Drop for HighlightScan {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

fn search(mut world: SimWorld, commands: &[RecordedCommand], total: u64, shared: &ScanShared) {
    let mut finder = HighlightFinder::default();
    finder.look(&world);
    while world.tick < total && !shared.cancel.load(Ordering::Relaxed) {
        let tick = world.tick;
        give_tick_commands(&mut world, commands);
        world.step();
        if world.tick == tick {
            break;
        }
        if finder.look(&world) {
            *shared.found.lock().unwrap_or_else(PoisonError::into_inner) = finder.found().to_vec();
            shared.revision.fetch_add(1, Ordering::Release);
        }
        shared.tick.store(world.tick, Ordering::Relaxed);
    }
    shared.done.store(true, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
    use poz2_sim::{
        ActiveRocketBarrage, ArmyStatsDb, Faction, MatchRules, MatchSetup, SimCommand,
    };

    fn map() -> ScenarioMap {
        let pt = |x: f32, y: f32, owner_id: i32, ebp: &str| MapPoint {
            x,
            y,
            owner_id,
            ebp_name: ebp.into(),
        };
        ScenarioMap {
            vfs_base: "highlight-test".into(),
            info: ScenarioInfo {
                scenario_name: "highlight-test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    pt(-90.0, 0.0, 0, "starting_position"),
                    pt(90.0, 0.0, 1, "starting_position"),
                    pt(0.0, -50.0, -1, "victory_point"),
                    pt(0.0, 0.0, -1, "victory_point"),
                    pt(0.0, 50.0, -1, "victory_point"),
                ],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 64,
                height: 64,
                cells: vec![0; 64 * 64],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn world() -> SimWorld {
        let setup = MatchSetup {
            seed: 91,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        };
        SimWorld::from_map_with_rules(
            map(),
            ArmyStatsDb::defaults(),
            &setup,
            &MatchRules::default(),
        )
    }

    /// Put a squad of `role` for `player` at a place and leave it alone there.
    fn unit(world: &mut SimWorld, player: u8, role: SquadRole, at: (f32, f32)) -> SquadId {
        let id = world.spawn_squad(player, role).expect("the unit exists");
        let s = world.squads.get_mut(&id).unwrap();
        (s.x, s.z) = at;
        s.target_pos = None;
        s.waypoints.clear();
        id
    }

    /// A round of player 0 that lands on `at` in half a second.
    fn round(world: &mut SimWorld, at: (f32, f32), damage: u16) {
        let id = 50_000 + world.tick as u32 * 10 + world.grenades.len() as u32;
        world.grenades.push(ActiveGrenade {
            id,
            owner_team: 0,
            start_x: at.0 - 20.0,
            start_z: at.1,
            target_x: at.0,
            target_z: at.1,
            fuse_total: 1.0,
            fuse_remaining: 0.5,
            payload: GrenadePayload::Shell { radius_dm: 60, damage },
            source_player: 0,
            source_name: "Railway Artillery".into(),
            source_role: SquadRole::LineInfantry,
            source_mortar: false,
            source_squad: None,
        });
    }

    fn play(world: &mut SimWorld, finder: &mut HighlightFinder, ticks: u32) {
        for _ in 0..ticks {
            world.step();
            finder.look(world);
        }
    }

    fn of(finder: &HighlightFinder, kind: HighlightKind) -> Vec<&Highlight> {
        finder.found().iter().filter(|h| h.kind == kind).collect()
    }

    #[test]
    fn a_wiped_team_weapon_is_found_where_it_fell() {
        let mut w = world();
        let gun = unit(&mut w, 1, SquadRole::MachineGun, (20.0, 30.0));
        let mut finder = HighlightFinder::default();
        assert!(!finder.look(&w));
        round(&mut w, (20.0, 30.0), 5000);
        play(&mut w, &mut finder, 6);
        assert!(!w.squads.contains_key(&gun), "the round kills the crew");
        let wipes = of(&finder, HighlightKind::SquadWipe);
        assert_eq!(wipes.len(), 1, "{:?}", finder.found());
        assert_eq!(wipes[0].team, 0, "good for the side that fired");
        assert!(wipes[0].label.contains("wiped out"), "{}", wipes[0].label);
        let (x, z) = wipes[0].pos.unwrap();
        assert!(distance((x, z), (20.0, 30.0)) < 5.0);
        assert!(wipes[0].tick <= w.tick && wipes[0].tick + 4 >= w.tick);
        assert_eq!(of(&finder, HighlightKind::Barrage).len(), 1, "and the round itself");
    }

    #[test]
    fn cheap_infantry_is_no_highlight_and_losses_together_are_one() {
        let mut w = world();
        let cheap = unit(&mut w, 1, SquadRole::LineInfantry, (20.0, 30.0));
        {
            let s = w.squads.get_mut(&cheap).unwrap();
            s.cost_mp = 200.0;
            s.vet_level = 0;
        }
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        round(&mut w, (20.0, 30.0), 5000);
        play(&mut w, &mut finder, 6);
        assert!(!w.squads.contains_key(&cheap));
        assert!(of(&finder, HighlightKind::SquadWipe).is_empty());

        unit(&mut w, 1, SquadRole::MachineGun, (20.0, -30.0));
        unit(&mut w, 1, SquadRole::Mortar, (32.0, -30.0));
        finder.look(&w);
        round(&mut w, (20.0, -30.0), 5000);
        play(&mut w, &mut finder, 8);
        round(&mut w, (32.0, -30.0), 5000);
        play(&mut w, &mut finder, 6);
        let wipes = of(&finder, HighlightKind::SquadWipe);
        assert_eq!(wipes.len(), 1, "{:?}", finder.found());
        assert_eq!(wipes[0].label, "2 squads wiped out");
    }

    #[test]
    fn a_destroyed_tank_is_found_and_a_scout_car_is_not() {
        let mut w = world();
        let tank = unit(&mut w, 1, SquadRole::LightTank, (20.0, 30.0));
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        round(&mut w, (20.0, 30.0), 20_000);
        play(&mut w, &mut finder, 6);
        assert!(!w.squads.contains_key(&tank), "the round destroys the tank");
        let kills = of(&finder, HighlightKind::TankKill);
        assert_eq!(kills.len(), 1, "{:?}", finder.found());
        assert!(kills[0].label.contains("destroyed"), "{}", kills[0].label);
        assert!(kills[0].pos.is_some());

        let car = unit(&mut w, 1, SquadRole::ScoutVehicle, (20.0, -60.0));
        w.squads.get_mut(&car).unwrap().display_name = "Scout Car".into();
        finder.look(&w);
        round(&mut w, (20.0, -60.0), 20_000);
        play(&mut w, &mut finder, 6);
        assert!(!w.squads.contains_key(&car));
        assert_eq!(of(&finder, HighlightKind::TankKill).len(), 1);
    }

    #[test]
    fn a_barrage_is_one_highlight_until_the_next_is_called() {
        let mut w = world();
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        for _ in 0..5 {
            round(&mut w, (40.0, 10.0), 100);
            play(&mut w, &mut finder, 8);
        }
        let barrages = of(&finder, HighlightKind::Barrage);
        assert_eq!(barrages.len(), 1, "{:?}", finder.found());
        assert_eq!(barrages[0].label, "Railway Artillery");
        assert_eq!(barrages[0].pos, Some((40.0, 10.0)));
        assert_eq!(barrages[0].team, 0);
        play(&mut w, &mut finder, BARRAGE_GAP_TICKS as u32 + 1);
        round(&mut w, (40.0, 10.0), 100);
        play(&mut w, &mut finder, 1);
        assert_eq!(of(&finder, HighlightKind::Barrage).len(), 2);
    }

    /// Rockets count when they cost the enemy something, and from when they were fired.
    #[test]
    fn a_rocket_salvo_counts_when_it_hits() {
        for hits in [false, true] {
            let mut w = world();
            let rack = unit(&mut w, 0, SquadRole::RocketArtillery, (-60.0, 60.0));
            unit(&mut w, 1, SquadRole::MachineGun, (20.0, 30.0));
            let mut finder = HighlightFinder::default();
            finder.look(&w);
            let target = if hits { (24.0, 30.0) } else { (24.0, -80.0) };
            let salvo = ActiveRocketBarrage {
                target_x: target.0,
                target_z: target.1,
                windup_remaining: 0.0,
                rockets_remaining: 8,
                rockets_total: 16,
                next_rocket_secs: 9.0,
                interval_secs: 1.0,
                damage: 100.0,
                radius: 5.0,
                scatter: 10.0,
                creep_end: None,
            };
            let mut shown = w.clone();
            shown.squads.get_mut(&rack).unwrap().active_barrage = Some(salvo);
            shown.tick += 1;
            finder.look(&shown);
            assert!(finder.found().is_empty(), "nothing has come down yet");
            let fired = shown.tick;
            w.tick = shown.tick;
            round(&mut w, (20.0, 30.0), 5000);
            // Not an off-map round: it stands in for one of the rack's.
            w.grenades.last_mut().unwrap().start_x = -60.0;
            play(&mut w, &mut finder, 6);
            let barrages = of(&finder, HighlightKind::Barrage);
            assert_eq!(barrages.len(), usize::from(hits), "{:?}", finder.found());
            if let Some(b) = barrages.first() {
                assert_eq!((b.tick, b.team, b.pos), (fired, 0, Some(target)));
                assert!(b.label.ends_with(" barrage"), "{}", b.label);
            }
        }
    }

    #[test]
    fn a_thrown_grenade_is_no_barrage() {
        let mut w = world();
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        round(&mut w, (40.0, 10.0), 50);
        w.grenades.last_mut().unwrap().start_x = 30.0;
        play(&mut w, &mut finder, 2);
        assert!(finder.found().is_empty(), "{:?}", finder.found());
    }

    #[test]
    fn lead_changes_and_close_calls_are_found() {
        let mut w = world();
        w.team_vp = [300, 300];
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        w.team_vp = [290, 300];
        play(&mut w, &mut finder, 1);
        assert!(finder.found().is_empty(), "the first lead is no swing");
        // Level again, and a hair ahead: the lead has not changed hands yet.
        w.team_vp = [290, 287];
        play(&mut w, &mut finder, 1);
        assert!(finder.found().is_empty());
        w.team_vp = [290, 280];
        play(&mut w, &mut finder, 1);
        let swings = of(&finder, HighlightKind::VpSwing);
        assert_eq!(swings.len(), 1);
        assert_eq!(swings[0].label, "Allies take the lead 290-280");
        assert_eq!((swings[0].team, swings[0].pos), (0, None));

        w.team_vp = [290, 99];
        play(&mut w, &mut finder, 1);
        let down = w.tick;
        w.team_vp = [290, 95];
        play(&mut w, &mut finder, 1);
        let calls = of(&finder, HighlightKind::CloseCall);
        assert_eq!(calls.len(), 1, "crossing the mark counts once");
        assert_eq!((calls[0].tick, calls[0].label.as_str()), (down, "Axis down to 99 VP"));

        play(&mut w, &mut finder, HOLD_TICKS as u32 * 3);
        let calls = of(&finder, HighlightKind::CloseCall);
        assert_eq!(calls.len(), 2, "one hold, however long: {calls:?}");
        assert_eq!(calls[1].label, "Axis hold on at 95 VP");
        assert_eq!((calls[1].tick, calls[1].team), (down + 1, 1));
        assert!(finder.found().is_sorted_by_key(|h| h.tick));
    }

    #[test]
    fn next_and_previous_step_through_every_highlight() {
        let at = |tick| Highlight::new(tick, HighlightKind::TankKill, 0, "x", None);
        let list = [at(200), at(400), at(900)];
        let mut here = 0;
        let mut forwards = Vec::new();
        while let Some(h) = next_after(&list, here) {
            here = h.start();
            forwards.push(h.tick);
        }
        assert_eq!(forwards, [200, 400, 900]);
        let mut back = Vec::new();
        while let Some(h) = prev_before(&list, here) {
            here = h.start();
            back.push(h.tick);
        }
        assert_eq!(back, [400, 200]);
        // A moment into a highlight goes to the one before, well into it to its own start.
        assert_eq!(prev_before(&list, 400 - LEAD_IN_TICKS + 8).unwrap().tick, 200);
        assert_eq!(prev_before(&list, 420).unwrap().tick, 400);
        assert!(next_after(&[], 0).is_none() && prev_before(&[], 10).is_none());
    }

    #[test]
    fn the_background_search_finds_what_watching_finds() {
        let mut start = world();
        unit(&mut start, 1, SquadRole::MachineGun, (20.0, 30.0));
        round(&mut start, (20.0, 30.0), 5000);
        start.grenades.last_mut().unwrap().fuse_remaining = 2.0;
        let commands: Vec<RecordedCommand> = vec![(4, 1, SimCommand::Retreat { squad_id: 0 })];

        let mut w = start.clone();
        let mut finder = HighlightFinder::default();
        finder.look(&w);
        while w.tick < 80 {
            give_tick_commands(&mut w, &commands);
            w.step();
            finder.look(&w);
        }
        assert!(!finder.found().is_empty());

        let scan = HighlightScan::start(start, commands, 80).unwrap();
        for _ in 0..2000 {
            if scan.is_done() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(scan.is_done());
        assert_eq!(scan.progress(), 1.0);
        assert_eq!(scan.found(), finder.found());
        assert!(scan.revision() > 0);
    }

    #[test]
    fn dropping_a_search_stops_it() {
        let scan = HighlightScan::start(world(), Vec::new(), u64::MAX).unwrap();
        let shared = Arc::clone(&scan.shared);
        drop(scan);
        for _ in 0..2000 {
            if shared.done.load(Ordering::Acquire) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the search went on");
    }
}
