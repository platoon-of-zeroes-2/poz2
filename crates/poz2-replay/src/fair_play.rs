//! Was a match played with more than the fog of war lets a player see?
//!
//! [`audit_replay`] plays a recorded match again and holds every order against what the team of
//! its player saw at that moment. Two things count:
//!
//! - **Orders that name an unseen enemy.** The game only lets a player click what it shows, so
//!   an attack, snare or ability order on a squad, building, mine or charge that is hidden can
//!   only come from a changed client. What the team saw within [`GRACE_TICKS`] counts as seen:
//!   a hand is slower than the fog.
//! - **Blind fire that hits.** Ground fire, barrages and off-map strikes may go anywhere, and
//!   good players guess well. Shots at anything the player had a reason to shoot at (a last known
//!   position, a known building, a capture point, the enemy base) do not count. For the rest the
//!   audit asks how likely luck is: for each shot, how much of the ground around the aim hides
//!   somebody, and from all of them together, how likely that many hits are. One or two hits are
//!   always luck.
//!
//! The verdict is advice for a person to look at, not proof. It is only as good as the playback:
//! a replay of another build may drift from the real match, and then the fog is another one
//! ([`FairPlayReport::distrust_playback`]).

use std::collections::BTreeMap;

use poz2_map::ScenarioMap;
use poz2_sim::squad_kits::AbilityArchetype;
use poz2_sim::tactical_lab::ReplayCheckpoint;
use poz2_sim::{
    ArmyStatsDb, BaseArtilleryMode, BuildingVisibility, CommanderAbilityKind, DoctrineAbility,
    DoctrineEffect, EmplacementAbility, Faction, PlayerId, RetailCommander, SIM_TICK_HZ, SimCommand,
    SimWorld, SquadId, StrikePayload, StructureId, TeamId,
    building_display_name,
};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::oc2rec::{Oc2RecError, Oc2Replay};
use crate::scrub::give_tick_commands;

const SECOND: u64 = SIM_TICK_HZ as u64;
/// An enemy that went out of sight this lately still counts as seen: 2.5 seconds.
pub const GRACE_TICKS: u64 = 20;

/// Orders on one hidden target this close together are one finding: a group order is one
/// command per squad, and people click twice.
const SAME_ORDER_TICKS: u64 = 2 * SECOND;
/// This many orders on hidden enemies are no accident.
const SUSPICIOUS_FOG_ORDERS: u32 = 3;

/// A shot lands on an enemy this close to where it was aimed.
const HIT_M: f32 = 6.0;
/// Something a player knows of, this close to the aim, is what the shot was for.
const REASON_M: f32 = 15.0;
/// A squad that just went out of sight is somewhere on its way: shots follow it, this much
/// further out for every second, for this long and up to this far.
const LEAD_M_PER_SEC: f32 = 3.0;
const LEAD_SECS: f32 = 20.0;
const LEAD_MAX_M: f32 = 45.0;
/// Nobody needs to see the enemy base to shell it.
const ENEMY_BASE_M: f32 = 40.0;
/// A dead squad's last position stops being a reason after two minutes: nobody told the player
/// that it died.
const DEAD_SIGHTING_TICKS: u64 = 120 * SECOND;
/// A blind shot this close to an earlier one is the same guess again.
const SAME_GUESS_M: f32 = 12.0;
/// Luck is measured on the ground this far around the aim, sampled in steps.
const LUCK_REACH_M: f32 = 40.0;
const LUCK_STEP_M: f32 = 5.0;
/// Players know where people hide: their guesses hit this much more often than a random point,
/// and never more seldom than one in twenty.
const LUCK_SKILL: f64 = 2.0;
const LUCK_FLOOR: f64 = 0.05;
/// Hits needed, and how unlikely they must be as luck, for each verdict.
const ADVISORY_HITS: u32 = 3;
const ADVISORY_LUCK: f64 = 0.02;
const SUSPICIOUS_HITS: u32 = 5;
const SUSPICIOUS_LUCK: f64 = 0.001;

/// What the audit makes of a player, mildest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FairPlayVerdict {
    /// Nothing that fair play does not explain.
    #[default]
    Clean,
    /// Worth a look by a person.
    Advisory,
    /// Hardly possible without seeing through the fog.
    Suspicious,
}

impl FairPlayVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "Clean",
            Self::Advisory => "Advisory",
            Self::Suspicious => "Suspicious",
        }
    }
}

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FairPlayKind {
    /// An attack order on a hidden squad or vehicle.
    FogAttack,
    /// A snare or weak point shot at a hidden vehicle.
    FogSnare,
    /// Another ability used on a hidden squad or vehicle.
    FogAbility,
    /// An attack order on a building, defence, mine or charge the team never found.
    FogStructure,
    /// Ground fire that landed on somebody unseen.
    BlindGroundFire,
    /// A barrage of guns on the map that did.
    BlindBarrage,
    /// An off-map strike that did.
    BlindStrike,
}

impl FairPlayKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::FogAttack => "attack order into the fog",
            Self::FogSnare => "snare into the fog",
            Self::FogAbility => "ability order into the fog",
            Self::FogStructure => "attack order on an undiscovered structure",
            Self::BlindGroundFire => "blind ground fire on target",
            Self::BlindBarrage => "blind barrage on target",
            Self::BlindStrike => "blind off-map strike on target",
        }
    }

    /// An order that names its target, rather than a shot at a place.
    pub fn is_direct(self) -> bool {
        matches!(self, Self::FogAttack | Self::FogSnare | Self::FogAbility | Self::FogStructure)
    }
}

/// One order that fair play does not explain on its own. A blind hit is listed even when the
/// player is [`FairPlayVerdict::Clean`]: luck happens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FairPlayFinding {
    pub tick: u64,
    /// `tick` in seconds of game time.
    pub time_secs: f64,
    pub player_id: PlayerId,
    pub kind: FairPlayKind,
    pub detail: String,
}

/// The audit of one player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerFairPlay {
    pub player_id: PlayerId,
    pub name: String,
    pub team: TeamId,
    pub faction: Faction,
    /// The seat was the computer's from the start.
    pub computer: bool,
    pub verdict: FairPlayVerdict,
    /// Orders that named an enemy the team could not see.
    pub direct_fog_orders: u32,
    /// Different places the player shot at without any known reason.
    pub blind_shots: u32,
    /// How many of them were on top of somebody unseen.
    pub blind_hits: u32,
    /// How likely that many hits are by luck alone, 0 to 1.
    pub blind_luck: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FairPlaySummary {
    pub clean: u32,
    pub advisory: u32,
    pub suspicious: u32,
    pub findings: u32,
}

/// What [`audit_replay`] found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FairPlayReport {
    pub map_name: String,
    /// The build that recorded the match, empty when unknown.
    pub build: String,
    pub total_ticks: u64,
    pub duration_secs: f64,
    pub summary: FairPlaySummary,
    /// By seat.
    pub players: Vec<PlayerFairPlay>,
    /// In the order they happened.
    pub findings: Vec<FairPlayFinding>,
    /// Why the audit may be wrong. Empty when nothing speaks against it.
    pub warnings: Vec<String>,
}

impl FairPlayReport {
    /// The worst verdict of all players.
    pub fn verdict(&self) -> FairPlayVerdict {
        self.players.iter().map(|p| p.verdict).max().unwrap_or_default()
    }

    /// The findings about one player.
    pub fn findings_of(&self, player: PlayerId) -> impl Iterator<Item = &FairPlayFinding> {
        self.findings.iter().filter(move |f| f.player_id == player)
    }

    /// The playback may not be the match that was played: note `why`, and accuse nobody of more
    /// than [`FairPlayVerdict::Advisory`].
    pub fn distrust_playback(&mut self, why: impl Into<String>) {
        self.warnings.push(why.into());
        for player in &mut self.players {
            player.verdict = player.verdict.min(FairPlayVerdict::Advisory);
        }
        self.count();
    }

    fn count(&mut self) {
        let of = |verdict| self.players.iter().filter(|p| p.verdict == verdict).count() as u32;
        self.summary = FairPlaySummary {
            clean: of(FairPlayVerdict::Clean),
            advisory: of(FairPlayVerdict::Advisory),
            suspicious: of(FairPlayVerdict::Suspicious),
            findings: self.findings.len() as u32,
        };
    }
}

/// Play `replay` on its map and audit every player. `vfs` is the installed game, which the
/// client reads its houses from: without it a replay made by the client drifts.
pub fn audit_replay(
    replay: &Oc2Replay,
    map: ScenarioMap,
    stats: ArmyStatsDb,
    vfs: Option<&Vfs>,
) -> Result<FairPlayReport, Oc2RecError> {
    let start = ReplayCheckpoint::from_bytes(&replay.to_bytes()?)
        .map_err(|e| Oc2RecError::Invalid(e.to_string()))?
        .world_at(0, map, stats, vfs);
    Ok(audit_replay_from(replay, start))
}

/// [`audit_replay`] for a caller that has the match's world at tick 0 already.
pub fn audit_replay_from(replay: &Oc2Replay, start: SimWorld) -> FairPlayReport {
    let mut world = start;
    // Players may have gone on after the end, and the recorded length says how long.
    world.continue_after_victory = true;
    let mut audit = Audit::new(&world);
    loop {
        let tick = world.tick;
        let from = replay.commands.partition_point(|c| c.0 < tick);
        let to = replay.commands.partition_point(|c| c.0 <= tick);
        // All orders of a tick were given on the sight of the tick before.
        for (_, player, command) in &replay.commands[from..to] {
            audit.order(&world, *player, command);
        }
        if tick >= replay.total_ticks {
            break;
        }
        give_tick_commands(&mut world, &replay.commands);
        world.step();
        audit.look(&world);
        if world.tick <= tick {
            break;
        }
    }
    audit.report(replay, &world)
}

/// Where a team last saw an enemy squad.
#[derive(Clone, Copy)]
struct Sighting {
    tick: u64,
    at: (f32, f32),
}

/// What one team knows of the enemy.
#[derive(Default)]
struct TeamSight {
    squads: BTreeMap<SquadId, Sighting>,
    charges: BTreeMap<u32, u64>,
    /// Dots a Kubelwagen's detection put on the minimap.
    dots: Vec<Sighting>,
}

/// Where fire was aimed: a point, or a line for a creeping barrage or a strafing run.
#[derive(Clone, Copy)]
struct Aim {
    from: (f32, f32),
    to: (f32, f32),
}

impl Aim {
    fn point(x: f32, z: f32) -> Self {
        Self { from: (x, z), to: (x, z) }
    }

    fn moved(self, dx: f32, dz: f32) -> Self {
        let by = |p: (f32, f32)| (p.0 + dx, p.1 + dz);
        Self { from: by(self.from), to: by(self.to) }
    }

    /// Metres from `p` to the nearest point of the aim.
    fn distance(self, p: (f32, f32)) -> f32 {
        let (dx, dz) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        let (px, pz) = (p.0 - self.from.0, p.1 - self.from.1);
        let len2 = dx * dx + dz * dz;
        let t = if len2 > 0.0 { ((px * dx + pz * dz) / len2).clamp(0.0, 1.0) } else { 0.0 };
        (px - t * dx).hypot(pz - t * dz)
    }

    fn is_finite(self) -> bool {
        [self.from.0, self.from.1, self.to.0, self.to.1].into_iter().all(f32::is_finite)
    }
}

/// What an order says about what its player knew.
enum Intent {
    /// It names an enemy.
    Target(FairPlayKind, Target),
    /// It is fire at a place.
    Fire(FairPlayKind, Aim),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Squad(SquadId),
    Building(u32),
    Defense(u32),
    Charge(u32),
}

#[derive(Default)]
struct Suspect {
    direct: u32,
    /// The last order on each hidden target.
    named: BTreeMap<Target, u64>,
    /// The places shot at blindly, with the chance that luck hits there.
    guesses: Vec<(Aim, f64)>,
    hits: u32,
}

struct Audit {
    /// By team.
    sight: Vec<TeamSight>,
    /// By seat.
    suspects: Vec<Suspect>,
    findings: Vec<FairPlayFinding>,
}

impl Audit {
    fn new(world: &SimWorld) -> Self {
        let teams = world.players.iter().map(|p| usize::from(p.team) + 1).max().unwrap_or(0);
        let mut audit = Self {
            sight: (0..teams).map(|_| TeamSight::default()).collect(),
            suspects: world.players.iter().map(|_| Suspect::default()).collect(),
            findings: Vec::new(),
        };
        audit.look(world);
        audit
    }

    /// Note what every team sees now.
    fn look(&mut self, world: &SimWorld) {
        let tick = world.tick;
        for (team, sight) in (0..).zip(&mut self.sight) {
            for s in world.squads.values().filter(|s| s.team != team && s.models > 0) {
                if world.is_squad_visible_to_team(s.id, team) {
                    sight.squads.insert(s.id, Sighting { tick, at: (s.x, s.z) });
                }
            }
            sight.squads.retain(|id, seen| {
                world.squads.get(id).is_some_and(|s| s.models > 0) || tick - seen.tick <= DEAD_SIGHTING_TICKS
            });
            for c in world.demo_charges.iter().filter(|c| c.team != team) {
                if world.is_demo_charge_visible_to_team(team, c) {
                    sight.charges.insert(c.id, tick);
                }
            }
            sight.dots.retain(|dot| tick - dot.tick <= LEAD_SECS as u64 * SECOND);
            for p in world.players.iter().filter(|p| p.team == team) {
                let dots = world.minimap_contacts(p.id);
                sight.dots.extend(dots.iter().map(|dot| Sighting { tick, at: (dot.x, dot.z) }));
            }
        }
    }

    fn order(&mut self, world: &SimWorld, player: PlayerId, command: &SimCommand) {
        let Some(team) = world.players.get(usize::from(player)).map(|p| p.team) else {
            return;
        };
        match intent(world, player, command) {
            Intent::Target(kind, target) => self.named(world, player, team, kind, target),
            Intent::Fire(kind, aim) if aim.is_finite() => self.fired(world, player, team, kind, aim),
            Intent::Fire(..) | Intent::Other => {}
        }
    }

    /// An order that names `target`.
    fn named(&mut self, world: &SimWorld, player: PlayerId, team: TeamId, kind: FairPlayKind, target: Target) {
        let Some(what) = self.hidden(world, team, target) else {
            return;
        };
        let suspect = &mut self.suspects[usize::from(player)];
        let again = suspect.named.insert(target, world.tick).is_some_and(|last| world.tick - last <= SAME_ORDER_TICKS);
        if !again {
            suspect.direct += 1;
            self.find(world.tick, player, kind, format!("ordered against {what}"));
        }
    }

    /// `target` in words when it is an enemy that `team` neither sees nor saw a moment ago.
    fn hidden(&self, world: &SimWorld, team: TeamId, target: Target) -> Option<String> {
        let sight = &self.sight[usize::from(team)];
        let enemy = |other: TeamId| other != team && world.players.iter().any(|p| p.team == other);
        let army = |owner: PlayerId| world.players.get(usize::from(owner)).map_or(Faction::Soviet, |p| p.faction);
        let place = |x: f32, z: f32| format!("at ({x:.0}, {z:.0})");
        let recent = |tick: u64| world.tick - tick <= GRACE_TICKS;
        match target {
            Target::Squad(id) => {
                let s = world.squads.get(&id).filter(|s| enemy(s.team) && s.models > 0)?;
                let seen = sight.squads.get(&id);
                if seen.is_some_and(|seen| recent(seen.tick)) {
                    return None;
                }
                let since = match seen {
                    Some(seen) => format!("last seen {:.1} s before", secs(world.tick - seen.tick)),
                    None => "never seen before".into(),
                };
                Some(format!("{} (squad {id}) {}, {since}", s.display_name, place(s.x, s.z)))
            }
            Target::Building(id) => {
                let b = world.buildings.iter().find(|b| b.id == id && enemy(b.team))?;
                // Everybody knows where the enemy starts.
                let base = world.players.iter().any(|p| p.team == b.team && dist((p.hq_x, p.hq_z), (b.x, b.z)) <= HIT_M);
                let hidden = matches!(
                    world.building_visibility_for_team(team, StructureId::Building(id)),
                    BuildingVisibility::Hidden
                );
                (hidden && !base)
                    .then(|| format!("a {} {} that was never scouted", building_display_name(army(b.owner), b.kind), place(b.x, b.z)))
            }
            Target::Defense(id) => {
                let d = world.field_defenses.iter().find(|d| d.id == id && !d.destroyed && enemy(d.team))?;
                let known = if d.kind.is_mine() {
                    world.is_mine_known_to_team(team, d)
                } else {
                    !matches!(
                        world.building_visibility_for_team(team, StructureId::Defense(id)),
                        BuildingVisibility::Hidden
                    )
                };
                (!known).then(|| {
                    format!("a {} {} that was never found", d.kind.display_name(d.faction), place(d.x, d.z))
                })
            }
            Target::Charge(id) => {
                let c = world.demo_charges.iter().find(|c| c.id == id && enemy(c.team))?;
                (!sight.charges.contains_key(&id))
                    .then(|| format!("a demolition charge {} that was never found", place(c.x, c.z)))
            }
        }
    }

    /// Fire at a place.
    fn fired(&mut self, world: &SimWorld, player: PlayerId, team: TeamId, kind: FairPlayKind, aim: Aim) {
        let earlier = &self.suspects[usize::from(player)].guesses;
        // Shooting on at the same place is no new guess.
        let same = |old: &Aim| {
            (old.distance(aim.from) <= SAME_GUESS_M && old.distance(aim.to) <= SAME_GUESS_M)
                || (aim.distance(old.from) <= SAME_GUESS_M && aim.distance(old.to) <= SAME_GUESS_M)
        };
        if earlier.iter().any(|(old, _)| same(old)) || self.has_reason(world, team, aim) {
            return;
        }
        let unseen = self.unseen(world, team);
        let hit = unseen
            .iter()
            .map(|(at, what)| (aim.distance(*at), what))
            .filter(|(off, _)| *off <= HIT_M)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let suspect = &mut self.suspects[usize::from(player)];
        suspect.guesses.push((aim, luck_of_a_hit(aim, &unseen)));
        if let Some((off, what)) = hit {
            suspect.hits += 1;
            let detail = format!(
                "aimed at ({:.0}, {:.0}), {off:.1} m from {what}, with nothing known there",
                aim.from.0, aim.from.1
            );
            self.find(world.tick, player, kind, detail);
        }
    }

    /// Whether `team` knew of anything at `aim` that is worth shooting at.
    fn has_reason(&self, world: &SimWorld, team: TeamId, aim: Aim) -> bool {
        let sight = &self.sight[usize::from(team)];
        let near = |x: f32, z: f32| aim.distance((x, z)) <= REASON_M;
        let seen = |seen: &Sighting| {
            let since = secs(world.tick - seen.tick) as f32;
            let lead = if since <= LEAD_SECS { (since * LEAD_M_PER_SEC).min(LEAD_MAX_M - REASON_M) } else { 0.0 };
            aim.distance(seen.at) <= REASON_M + lead
        };
        let known = |id| !matches!(world.building_visibility_for_team(team, id), BuildingVisibility::Hidden);
        sight.squads.values().any(seen)
            || sight.dots.iter().any(seen)
            || world.points.iter().any(|p| near(p.x, p.z))
            || world.players.iter().any(|p| p.team != team && aim.distance((p.hq_x, p.hq_z)) <= ENEMY_BASE_M)
            || world.buildings.iter().any(|b| b.team != team && near(b.x, b.z) && known(StructureId::Building(b.id)))
            || world.field_defenses.iter().any(|d| d.team != team && near(d.x, d.z) && known(StructureId::Defense(d.id)))
            || world.base_modules.iter().any(|m| m.team != team && near(m.x, m.z) && known(StructureId::Module(m.id)))
    }

    /// The enemy squads and defences `team` has no idea of, and what they are.
    fn unseen(&self, world: &SimWorld, team: TeamId) -> Vec<((f32, f32), String)> {
        let sight = &self.sight[usize::from(team)];
        let squads = world
            .squads
            .values()
            .filter(|s| s.team != team && s.models > 0 && s.boarded_in.is_none())
            .filter(|s| sight.squads.get(&s.id).is_none_or(|seen| world.tick - seen.tick > GRACE_TICKS))
            .map(|s| ((s.x, s.z), format!("unseen {} (squad {})", s.display_name, s.id)));
        let hidden = |id| matches!(world.building_visibility_for_team(team, id), BuildingVisibility::Hidden);
        let defences = world
            .field_defenses
            .iter()
            .filter(|d| d.team != team && !d.destroyed && !d.kind.is_mine() && hidden(StructureId::Defense(d.id)))
            .map(|d| ((d.x, d.z), format!("an unseen {}", d.kind.display_name(d.faction))));
        squads.chain(defences).collect()
    }

    fn find(&mut self, tick: u64, player_id: PlayerId, kind: FairPlayKind, detail: String) {
        self.findings.push(FairPlayFinding { tick, time_secs: secs(tick), player_id, kind, detail });
    }

    fn report(self, replay: &Oc2Replay, end: &SimWorld) -> FairPlayReport {
        let players = (0..)
            .zip(&self.suspects)
            .zip(&end.players)
            .map(|((player_id, suspect), seat)| {
                let blind_luck = chance_of(suspect.hits, suspect.guesses.iter().map(|(_, luck)| *luck));
                let name: String = replay
                    .player_names
                    .get(usize::from(player_id))
                    .map(|name| name.chars().filter(|c| !c.is_control()).collect())
                    .filter(|name: &String| !name.trim().is_empty())
                    .unwrap_or_else(|| format!("Player {}", player_id + 1));
                PlayerFairPlay {
                    player_id,
                    name,
                    team: seat.team,
                    faction: seat.faction,
                    computer: replay.computer_players.contains(&player_id),
                    verdict: verdict(suspect.direct, suspect.hits, blind_luck),
                    direct_fog_orders: suspect.direct,
                    blind_shots: suspect.guesses.len() as u32,
                    blind_hits: suspect.hits,
                    blind_luck,
                }
            })
            .collect();
        let mut report = FairPlayReport {
            map_name: replay.map_name.clone(),
            build: replay.build.clone(),
            total_ticks: end.tick,
            duration_secs: secs(end.tick),
            summary: FairPlaySummary::default(),
            players,
            findings: self.findings,
            warnings: Vec::new(),
        };
        report.count();
        if let (Some(recorded), Some(played)) = (replay.winner, end.winner_team)
            && recorded != played
        {
            report.distrust_playback(format!(
                "the playback drifted from the real match: team {} won it, and here team {} does",
                recorded + 1,
                played + 1
            ));
        }
        report
    }
}

fn verdict(direct: u32, hits: u32, luck: f64) -> FairPlayVerdict {
    if direct >= SUSPICIOUS_FOG_ORDERS || (hits >= SUSPICIOUS_HITS && luck < SUSPICIOUS_LUCK) {
        FairPlayVerdict::Suspicious
    } else if direct > 0 || (hits >= ADVISORY_HITS && luck < ADVISORY_LUCK) {
        FairPlayVerdict::Advisory
    } else {
        FairPlayVerdict::Clean
    }
}

fn secs(ticks: u64) -> f64 {
    ticks as f64 / f64::from(SIM_TICK_HZ)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// How likely a good guess around `aim` hits somebody unseen.
fn luck_of_a_hit(aim: Aim, unseen: &[((f32, f32), String)]) -> f64 {
    let steps = (LUCK_REACH_M / LUCK_STEP_M) as i32;
    let (mut all, mut hits) = (0u32, 0u32);
    for i in -steps..=steps {
        for j in -steps..=steps {
            let (dx, dz) = (i as f32 * LUCK_STEP_M, j as f32 * LUCK_STEP_M);
            if dx.hypot(dz) > LUCK_REACH_M {
                continue;
            }
            all += 1;
            let there = aim.moved(dx, dz);
            hits += u32::from(unseen.iter().any(|(at, _)| there.distance(*at) <= HIT_M));
        }
    }
    (LUCK_SKILL * f64::from(hits) / f64::from(all)).clamp(LUCK_FLOOR, 1.0)
}

/// The chance of at least `hits` successes when each try succeeds with its own chance.
fn chance_of(hits: u32, tries: impl Iterator<Item = f64>) -> f64 {
    let hits = hits as usize;
    if hits == 0 {
        return 1.0;
    }
    // `exactly[n]`: the chance of n successes so far; the last entry is "that many or more".
    let mut exactly = vec![0.0; hits + 1];
    exactly[0] = 1.0;
    for p in tries {
        exactly[hits] += exactly[hits - 1] * p;
        for n in (0..hits).rev() {
            exactly[n] = exactly[n] * (1.0 - p) + if n > 0 { exactly[n - 1] * p } else { 0.0 };
        }
    }
    exactly[hits].min(1.0)
}

fn intent(world: &SimWorld, player: PlayerId, command: &SimCommand) -> Intent {
    use FairPlayKind as K;
    use SimCommand as C;
    let mut command = command;
    while let C::Queued(inner) = command {
        command = inner;
    }
    let strike = |fires: bool, aim: Aim| if fires { Intent::Fire(K::BlindStrike, aim) } else { Intent::Other };
    match command {
        C::AttackSquad { target_id, .. } => Intent::Target(K::FogAttack, Target::Squad(*target_id)),
        C::TargetWeakPoint { target_id, .. } => Intent::Target(K::FogSnare, Target::Squad(*target_id)),
        C::AttackBuilding { building_id, .. } => Intent::Target(K::FogStructure, Target::Building(*building_id)),
        C::AttackFieldDefense { defense_id, .. } => Intent::Target(K::FogStructure, Target::Defense(*defense_id)),
        C::AttackDemoCharge { charge_id, .. } => Intent::Target(K::FogStructure, Target::Charge(*charge_id)),
        C::ActivateSquadAbility { squad_id, ability_stem, target_x, target_z, target_squad, end_x, end_z } => {
            let archetype = world
                .squads
                .get(squad_id)
                .and_then(|s| world.squad_kit(s)?.ability(ability_stem))
                .map(|ability| ability.archetype);
            if let Some(target) = target_squad {
                let kind = if archetype == Some(AbilityArchetype::AtGrenade) { K::FogSnare } else { K::FogAbility };
                return Intent::Target(kind, Target::Squad(*target));
            }
            let from = (*target_x, *target_z);
            let aim = Aim { from, to: end_x.zip(*end_z).unwrap_or(from) };
            if archetype.is_some_and(shells) { Intent::Fire(K::BlindBarrage, aim) } else { Intent::Other }
        }
        // It names a place, though it is meant for a vehicle.
        C::ThrowAtGrenade { x, z, .. } | C::AttackGround { x, z, .. } => {
            Intent::Fire(K::BlindGroundFire, Aim::point(*x, *z))
        }
        C::Barrage { x, z, .. } => Intent::Fire(K::BlindBarrage, Aim::point(*x, *z)),
        C::CreepingBarrage { start_x, start_z, end_x, end_z, .. } => {
            Intent::Fire(K::BlindBarrage, Aim { from: (*start_x, *start_z), to: (*end_x, *end_z) })
        }
        C::EmplacementAbility { ability, x, z, .. } => match ability {
            EmplacementAbility::MortarBarrage
            | EmplacementAbility::MortarHeavyBarrage
            | EmplacementAbility::MortarPhosphorusBarrage
            | EmplacementAbility::BoforsSuppressionBarrage => Intent::Fire(K::BlindBarrage, Aim::point(*x, *z)),
            EmplacementAbility::MortarSmokeBarrage | EmplacementAbility::PiercingShot => Intent::Other,
        },
        C::FireBaseArtillery { mode: BaseArtilleryMode::HighExplosive, x, z } => {
            Intent::Fire(K::BlindStrike, Aim::point(*x, *z))
        }
        C::UseCommanderAbility { ability, x, z } => strike(bombards(*ability), Aim::point(*x, *z)),
        C::UseRetailCommanderAbility { slot, x, z } | C::CallOffMapDirectional { slot, x, z, .. } => {
            strike(slot_bombards(world, player, *slot), Aim::point(*x, *z))
        }
        C::UseDirectionalCommanderAbility { slot, start_x, start_z, end_x, end_z } => strike(
            slot_bombards(world, player, *slot),
            Aim { from: (*start_x, *start_z), to: (*end_x, *end_z) },
        ),
        _ => Intent::Other,
    }
}

/// Barrages meant to hurt whoever is there, unlike smoke, flares and leaflets.
fn shells(archetype: AbilityArchetype) -> bool {
    use AbilityArchetype as A;
    matches!(
        archetype,
        A::BarrageHe
            | A::BarrageIncendiary
            | A::BarrageWhitePhosphorus
            | A::BarrageDelayedFuse
            | A::BarrageRocket
            | A::BarrageCreeping
            | A::Airburst
            | A::Offmap
    )
}

/// Off-map fire of the base-game commanders.
fn bombards(ability: CommanderAbilityKind) -> bool {
    use CommanderAbilityKind as A;
    matches!(
        ability,
        A::HeavyMortarBarrage
            | A::IncendiaryBarrage
            | A::Il2SturmovikRun
            | A::RailwayArtillery
            | A::SectorArtillery
            | A::P47RocketAttack
            | A::TimeOnTarget
            | A::Siege240mm
    )
}

/// Whether the ability in this slot of the player's commander is off-map fire.
fn slot_bombards(world: &SimWorld, player: PlayerId, slot: u8) -> bool {
    let row = world
        .players
        .get(usize::from(player))
        .and_then(|p| RetailCommander::by_server_id(p.active_retail_commander?))
        .and_then(|commander| commander.abilities.get(usize::from(slot)))
        .and_then(|ability| DoctrineAbility::by_path(ability.rgd_path));
    row.is_some_and(|row| {
        matches!(row.effect(), DoctrineEffect::Barrage { payload: StrikePayload::Blast | StrikePayload::Incendiary, .. })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo};
    use poz2_sim::{MatchRules, MatchSetup, PlayerController, SquadRole, TacticalAiController};

    /// Two bases at x = -90 and 90, three victory points on x = 0.
    fn map() -> ScenarioMap {
        let pt = |x: f32, y: f32, owner_id: i32, ebp: &str| MapPoint { x, y, owner_id, ebp_name: ebp.into() };
        ScenarioMap {
            vfs_base: "fair-play-test".into(),
            info: ScenarioInfo {
                scenario_name: "fair-play-test".into(),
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
            cover: CoverGrid { width: 64, height: 64, cells: vec![0; 64 * 64], objects: Vec::new() },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn setup() -> MatchSetup {
        MatchSetup { seed: 95, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] }
    }

    fn replay(total_ticks: u64, commands: Vec<(u64, PlayerId, SimCommand)>) -> Oc2Replay {
        Oc2Replay {
            version: crate::oc2rec::OC2REC_VERSION,
            name: "test".into(),
            is_autosave: false,
            timestamp_unix: 1_798_300_000,
            map_path: "data:scenarios\\mp\\fair-play-test".into(),
            map_name: "fair-play-test".into(),
            setup: (&setup()).into(),
            local_player_id: 0,
            total_ticks,
            build: String::new(),
            player_names: vec!["Ann".into(), "Bob\u{1b}[31m".into()],
            winner: None,
            player_loadouts: Vec::new(),
            rules: MatchRules::default(),
            computer_players: Vec::new(),
            commands,
        }
    }

    fn world() -> SimWorld {
        SimWorld::from_map_with_rules(map(), ArmyStatsDb::defaults(), &setup(), &MatchRules::default())
    }

    /// Put a squad for `player` at a place and leave it alone there.
    fn unit(world: &mut SimWorld, player: PlayerId, role: SquadRole, at: (f32, f32)) -> SquadId {
        let id = world.spawn_squad(player, role).expect("the unit exists");
        let s = world.squads.get_mut(&id).unwrap();
        (s.x, s.z) = at;
        s.target_pos = None;
        s.waypoints.clear();
        id
    }

    /// Corners far from the bases, the points and each other, where nobody of team 0 looks.
    const HIDEOUTS: [(f32, f32); 6] =
        [(50.0, 60.0), (50.0, -60.0), (20.0, 100.0), (20.0, -100.0), (90.0, 100.0), (90.0, -100.0)];

    /// Bob's squads in the [`HIDEOUTS`].
    fn hidden_army() -> (SimWorld, Vec<SquadId>) {
        let mut w = world();
        let ids = HIDEOUTS.map(|at| unit(&mut w, 1, SquadRole::MachineGun, at)).to_vec();
        assert!(ids.iter().all(|id| !w.is_squad_visible_to_team(*id, 0)));
        (w, ids)
    }

    /// The shooter is nobody: the audit judges the order, and nothing moves.
    const GUN: SquadId = 999_999;

    fn barrage(x: f32, z: f32) -> SimCommand {
        SimCommand::Barrage { squad_id: GUN, x, z }
    }

    fn attack(target_id: SquadId) -> SimCommand {
        SimCommand::AttackSquad { squad_id: GUN, target_id }
    }

    fn ann(report: &FairPlayReport) -> &PlayerFairPlay {
        let bob = &report.players[1];
        assert_eq!((bob.verdict, bob.blind_shots, bob.direct_fog_orders), (FairPlayVerdict::Clean, 0, 0));
        &report.players[0]
    }

    #[test]
    fn a_normal_match_is_clean() {
        let mut w = world();
        let mut ais: Vec<_> = (0..2).map(|i| TacticalAiController::new(format!("ai{i}"), 0.8)).collect();
        let mut commands = Vec::new();
        const TICKS: u64 = 2_400;
        while w.tick < TICKS {
            if w.tick.is_multiple_of(4) {
                let given: Vec<_> = (0u8..).zip(&mut ais).map(|(pid, ai)| (pid, ai.decide(&w.observe(pid)))).collect();
                for (pid, cmds) in given {
                    w.apply_commands(pid, &cmds);
                    commands.extend(cmds.into_iter().map(|c| (w.tick, pid, c)));
                }
            }
            w.step();
        }
        let attacks = commands.iter().filter(|c| matches!(c.2, SimCommand::AttackSquad { .. })).count();
        assert!(attacks > 5, "the armies met: {attacks} attack orders");
        let report = audit_replay(&replay(TICKS, commands), map(), ArmyStatsDb::defaults(), None).unwrap();
        assert_eq!(report.verdict(), FairPlayVerdict::Clean, "{:#?}", report.findings);
        assert_eq!(report.summary, FairPlaySummary { clean: 2, ..Default::default() });
        assert!(report.warnings.is_empty() && report.total_ticks == TICKS);
    }

    #[test]
    fn orders_on_enemies_in_the_fog_are_suspicious() {
        let (w, ids) = hidden_army();
        let orders = |targets: &[SquadId]| -> Vec<_> {
            // Each a group order of two squads, given twice.
            let at = |i: usize| 40 * (i as u64 + 1);
            let group = |(i, id): (usize, &SquadId)| [(at(i), 0, attack(*id)), (at(i), 0, attack(*id)), (at(i) + 5, 0, attack(*id))];
            targets.iter().enumerate().flat_map(group).collect()
        };
        let report = audit_replay_from(&replay(300, orders(&ids[..3])), w.clone());
        assert_eq!((ann(&report).verdict, ann(&report).direct_fog_orders), (FairPlayVerdict::Suspicious, 3));
        assert_eq!(report.verdict(), FairPlayVerdict::Suspicious);
        assert_eq!(report.summary, FairPlaySummary { clean: 1, advisory: 0, suspicious: 1, findings: 3 });
        let first = &report.findings[0];
        assert_eq!((first.tick, first.time_secs, first.player_id, first.kind), (40, 5.0, 0, FairPlayKind::FogAttack));
        assert!(first.detail.contains(&format!("squad {}", ids[0])) && first.detail.contains("never seen"), "{}", first.detail);
        assert_eq!(report.findings_of(0).count(), 3);
        assert_eq!((report.players[0].name.as_str(), report.players[1].name.as_str()), ("Ann", "Bob[31m"));

        // One is worth a look. Shift does not hide it, nor does naming it in an ability.
        let queued = SimCommand::Queued(Box::new(SimCommand::TargetWeakPoint { squad_id: GUN, target_id: ids[0] }));
        let report = audit_replay_from(&replay(300, vec![(40, 0, queued)]), w.clone());
        assert_eq!((ann(&report).verdict, report.findings[0].kind), (FairPlayVerdict::Advisory, FairPlayKind::FogSnare));
        let ability = |target_squad| SimCommand::ActivateSquadAbility {
            squad_id: GUN,
            ability_stem: "any".into(),
            target_x: 0.0,
            target_z: 0.0,
            target_squad,
            end_x: None,
            end_z: None,
        };
        let own = *w.squads.iter().find(|(_, s)| s.team == 0).unwrap().0;
        let commands = vec![(40, 0, ability(Some(ids[1]))), (41, 0, ability(Some(own))), (42, 0, ability(None))];
        let report = audit_replay_from(&replay(300, commands), w.clone());
        assert_eq!(report.findings.iter().map(|f| f.kind).collect::<Vec<_>>(), [FairPlayKind::FogAbility]);

        // Own squads, dead ones and nobody's are no enemies in the fog.
        let commands = vec![(40, 0, attack(own)), (41, 0, attack(888_888)), (42, 1, attack(ids[0]))];
        assert_eq!(audit_replay_from(&replay(300, commands), w).findings, []);
    }

    #[test]
    fn undiscovered_structures_are_no_targets() {
        let w = world();
        let building = |hq: bool| w.buildings.iter().find(|b| b.team == 1 && (dist((b.x, b.z), (90.0, 0.0)) <= HIT_M) == hq);
        let order = |building_id| vec![(8, 0, SimCommand::AttackBuilding { squad_id: GUN, building_id })];
        let hq = building(true).expect("a headquarters").id;
        assert_eq!(audit_replay_from(&replay(16, order(hq)), w.clone()).findings, [], "everybody knows where it is");
        if let Some(other) = building(false) {
            let report = audit_replay_from(&replay(16, order(other.id)), w.clone());
            assert_eq!(report.findings.iter().map(|f| f.kind).collect::<Vec<_>>(), [FairPlayKind::FogStructure]);
        }
    }

    #[test]
    fn reacting_to_a_squad_that_just_left_sight_is_fair() {
        let mut w = world();
        unit(&mut w, 0, SquadRole::Pioneer, (-40.0, -100.0));
        let runner = unit(&mut w, 1, SquadRole::Pioneer, (-15.0, -100.0));
        let run = (0, 1, SimCommand::Retreat { squad_id: runner });
        // When does it get out of sight for good?
        let mut probe = w.clone();
        probe.apply_commands(1, std::slice::from_ref(&run.2));
        let mut last_seen = 0;
        for _ in 0..240 {
            probe.step();
            if probe.is_squad_visible_to_team(runner, 0) {
                last_seen = probe.tick;
            }
        }
        assert!((1..200).contains(&last_seen) && probe.squads[&runner].models > 0, "{last_seen}");

        let after = |ticks: u64| {
            let commands = vec![run.clone(), (last_seen + ticks, 0, attack(runner))];
            audit_replay_from(&replay(300, commands), w.clone())
        };
        for ticks in [0, 1, GRACE_TICKS] {
            let report = after(ticks);
            assert_eq!((ann(&report).verdict, report.findings.len()), (FairPlayVerdict::Clean, 0), "{ticks}");
        }
        let late = after(GRACE_TICKS + 1);
        assert_eq!(ann(&late).verdict, FairPlayVerdict::Advisory);
        assert!(late.findings[0].detail.contains("last seen 2.6 s before"), "{}", late.findings[0].detail);

        // Shells after it, or on where it was last seen, are what anybody would do.
        let seen_at = {
            let mut probe = w.clone();
            probe.apply_commands(1, std::slice::from_ref(&run.2));
            while probe.tick < last_seen {
                probe.step();
            }
            (probe.squads[&runner].x, probe.squads[&runner].z)
        };
        let commands = vec![
            run.clone(),
            (last_seen + 24, 0, barrage(seen_at.0 + 10.0, seen_at.1)),
            (last_seen + 800, 0, barrage(seen_at.0, seen_at.1 + 5.0)),
        ];
        let report = audit_replay_from(&replay(last_seen + 801, commands), w);
        assert_eq!((ann(&report).blind_shots, ann(&report).verdict), (0, FairPlayVerdict::Clean));
    }

    #[test]
    fn lucky_blind_shots_are_clean_and_a_run_of_them_is_not() {
        let (w, _) = hidden_army();
        let shots = |n: usize| -> Vec<_> {
            let shoot = |(i, at): (usize, &(f32, f32))| (40 * (i as u64 + 1), 0, barrage(at.0 + 2.0, at.1 - 2.0));
            HIDEOUTS[..n].iter().enumerate().map(shoot).collect()
        };
        for (n, expected) in [
            (1, FairPlayVerdict::Clean),
            (2, FairPlayVerdict::Clean),
            (3, FairPlayVerdict::Advisory),
            (5, FairPlayVerdict::Suspicious),
            (6, FairPlayVerdict::Suspicious),
        ] {
            let report = audit_replay_from(&replay(300, shots(n)), w.clone());
            let ann = ann(&report);
            assert_eq!((ann.verdict, ann.blind_shots, ann.blind_hits), (expected, n as u32, n as u32), "{:?}", report.findings);
            assert!(report.findings.iter().all(|f| f.kind == FairPlayKind::BlindBarrage));
        }

        // Shelling one place all match long is one guess, however often it hits.
        let stubborn = (1..30).map(|i| (10 * i, 0, barrage(50.0, 60.0))).collect();
        let report = audit_replay_from(&replay(300, stubborn), w.clone());
        assert_eq!((ann(&report).blind_shots, ann(&report).verdict), (1, FairPlayVerdict::Clean));

        // Every kind of fire counts alike.
        let mix = vec![
            (10, 0, SimCommand::AttackGround { squad_id: GUN, x: 50.0, z: 60.0 }),
            (20, 0, SimCommand::UseCommanderAbility { ability: CommanderAbilityKind::RailwayArtillery, x: 50.0, z: -60.0 }),
            (30, 0, SimCommand::CreepingBarrage { squad_id: GUN, start_x: 10.0, start_z: 100.0, end_x: 30.0, end_z: 100.0 }),
            // Smoke and scouting are not fire.
            (40, 0, SimCommand::UseCommanderAbility { ability: CommanderAbilityKind::ReconPlane, x: 90.0, z: 100.0 }),
            (50, 0, SimCommand::FireBaseArtillery { mode: BaseArtilleryMode::Smoke, x: 90.0, z: 100.0 }),
        ];
        let report = audit_replay_from(&replay(300, mix), w);
        let kinds: Vec<_> = report.findings.iter().map(|f| f.kind).collect();
        assert_eq!(kinds, [FairPlayKind::BlindGroundFire, FairPlayKind::BlindStrike, FairPlayKind::BlindBarrage]);
    }

    #[test]
    fn many_guesses_with_a_few_hits_are_clean() {
        let (w, _) = hidden_army();
        // A player who shells all over the map, three times with success.
        let mut commands = Vec::new();
        for x in [-60.0f32, -40.0, -20.0, 20.0, 40.0] {
            for z in [-115.0f32, -80.0, -25.0, 25.0, 80.0, 115.0] {
                commands.push((commands.len() as u64 + 1, 0, barrage(x, z)));
            }
        }
        commands.extend(HIDEOUTS[..3].iter().map(|at| (200, 0, barrage(at.0, at.1))));
        let report = audit_replay_from(&replay(300, commands), w.clone());
        assert!(ann(&report).blind_hits == 3 && ann(&report).blind_shots > 20, "{:?}", ann(&report));
        assert_eq!(ann(&report).verdict, FairPlayVerdict::Clean);

        // Points and the enemy base are shelled on general principles.
        let mut w = w;
        for at in [(0.0, -50.0), (0.0, 0.0), (0.0, 50.0), (75.0, 10.0)] {
            unit(&mut w, 1, SquadRole::MachineGun, at);
        }
        let commands = [(0.0, -50.0), (0.0, 0.0), (0.0, 50.0), (75.0, 10.0)].map(|(x, z)| (1, 0, barrage(x, z))).to_vec();
        assert_eq!(ann(&audit_replay_from(&replay(300, commands), w)).blind_shots, 0);
    }

    #[test]
    fn a_playback_that_drifted_accuses_nobody() {
        let (mut w, ids) = hidden_army();
        w.winner_team = Some(1);
        let commands: Vec<_> = (0..).zip(&ids).map(|(i, id)| (i + 1, 0, attack(*id))).collect();
        let mut recording = replay(100, commands);
        recording.winner = Some(1);
        let mut report = audit_replay_from(&recording, w.clone());
        assert_eq!((report.verdict(), report.warnings.len()), (FairPlayVerdict::Suspicious, 0));
        report.distrust_playback("another build");
        assert_eq!((report.verdict(), report.summary.advisory, report.summary.suspicious), (FairPlayVerdict::Advisory, 1, 0));

        recording.winner = Some(0);
        let report = audit_replay_from(&recording, w);
        assert_eq!((report.verdict(), report.warnings.len()), (FairPlayVerdict::Advisory, 1));
    }

    #[test]
    fn a_report_goes_through_json() {
        let (w, ids) = hidden_army();
        let report = audit_replay_from(&replay(100, vec![(8, 0, attack(ids[0]))]), w);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["players"][0]["verdict"], "advisory");
        assert_eq!(json["findings"][0]["kind"], "fog_attack");
        assert_eq!((&json["findings"][0]["tick"], &json["findings"][0]["time_secs"]), (&8.into(), &1.0.into()));
        assert_eq!(json["summary"], serde_json::json!({ "clean": 1, "advisory": 1, "suspicious": 0, "findings": 1 }));
        assert_eq!(serde_json::from_value::<FairPlayReport>(json).unwrap(), report);
    }

    #[test]
    fn the_chance_of_hits_adds_up() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(chance_of(0, [0.5; 4].into_iter()), 1.0));
        assert!(close(chance_of(2, [0.5; 3].into_iter()), 0.5));
        assert!(close(chance_of(3, [0.1, 0.2, 0.3].into_iter()), 0.006));
        assert!(close(chance_of(1, [0.1, 0.2].into_iter()), 0.28));
    }
}
