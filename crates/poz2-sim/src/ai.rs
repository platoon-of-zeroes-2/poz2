use poz2_map::portable_math::PortableMath;
use std::path::{Path, PathBuf};

use poz2_map::CoverGrid;
use serde::Deserialize;

use crate::ai_team_lanes::LanePlan;
use crate::ai_objectives::Wishes;
use crate::ai_personas::AiPersona;
use crate::construction::okw_supply_trucks::{
    SWS_HEADQUARTERS, base_building_price, needs_truck_headquarters,
};
use crate::ai_tactics::{
    AiLevel, AiSkill, CounterNeeds, DANGER_HIGH, EnemyIntel, InfluenceMap, PushPhase, PushPlan,
    ThreatKind, cutoff_points, cutoff_points_severing, push_eligible, reconnect_points, role_power,
};
use crate::{
    BuildingKind, BuildingTech, CommanderAbilityKind, CommanderDirective, CommanderId, CoverLevel,
    Faction, FactionTech, PlayerController, PlayerObservation, PointKind, SimCommand, SimWorld,
    SquadRole, SquadUpgrade, TechUpgrade, UnitVariant,
    building_obstacle_radius, building_required_tech, dist_sq, faction_builds, placement_is_clear,
    role_cost,
};

/// Milestone 59: strategies and micro of ranks 16 to 20.
#[path = "ai_elite.rs"]
pub mod ai_elite;
/// What the AI makes of its teammates' pings and of the stance they ask for (#151).
#[path = "ai_team_calls.rs"]
pub(crate) mod ai_team_calls;
#[cfg(test)]
#[path = "ai_elite_tests.rs"]
mod ai_elite_tests;

/// No-cheat, fog-of-war-compliant tactical AI.
///
/// Tier 1 micro (cover, suppression flanks, tank standoff, squad preservation,
/// combined-arms production) optionally steered by a Tier 2 `CommanderDirective`.
/// A replay [`AiArchetype`] replaces the opening build with that player's order,
/// then hands economy back to the same tactical production.
#[derive(Debug, Clone)]
pub struct TacticalAiController {
    label: String,
    aggression: f32,
    directive: CommanderDirective,
    pub(crate) cover_cache: Option<(CoverGrid, f32, f32)>,
    /// The craters near its squads this think: cover the map does not know of.
    pub(crate) craters: Vec<crate::ai_observed_field::ObservedCrater>,
    /// `(squad id, ability kind, sim tick)` so grenades are not re-issued every decision.
    ability_used: Vec<(u32, u8, u64)>,
    commander_selected: bool,
    /// Tick it last asked for a commander.
    commander_asked: u64,
    /// The AI has set its options: its squads close in on attack targets
    /// ([`crate::combat::attack_stance::AttackStance::SmartCloseIn`], BUG-414; players keep the retail Classic)
    /// and climb low walls on their own (BUG-560).
    options_set: bool,
    last_elite_try: u64,
    last_strike_try: u64,
    last_heavy_try: u64,
    /// Last tick each retail doctrine slot was tried.
    doctrine_tries: [u64; 5],
    /// Replay opening to follow. `None` is the standard tactical AI.
    pub archetype: Option<AiArchetype>,
    opening_index: usize,
    opening_hold: Option<OpeningHold>,
    opening_rejects: u8,
    /// Base-building spots the sim refused (Milestone 29: builders could not reach them).
    failed_sites: Vec<(f32, f32)>,
    /// Last `BuildStructure` sent, waiting to show up as a build site: `(kind, x, z, tick)`.
    site_probe: Option<(BuildingKind, f32, f32, u64)>,
    /// Tick of the last resource-cache order.
    last_cache_try: u64,
    /// Full-strength wounded squads waiting at the HQ: (squad, best hp ratio, tick it last
    /// rose). Most HQs only reinforce, so a squad whose health stops rising goes back out.
    base_heal_watch: Vec<(u32, f32, u64)>,
    /// Milestone 45 skill level (1-20) and what it derives.
    level: AiLevel,
    skill: AiSkill,
    /// Paces itself to [`AiSkill::think_every_ticks`] and caps its unit orders per think.
    /// `new` leaves pacing to the caller (the pre-M45 behaviour); a level-built AI paces.
    paced: bool,
    last_think: Option<u64>,
    thinks: u64,
    /// MG / AT danger-arc memory (level 10+).
    influence: InfluenceMap,
    /// Scouted enemy composition for counter-picking (level 10+).
    intel: EnemyIntel,
    /// Combined-arms push under way (level 15+), and the tick the next may start.
    push: Option<PushPlan>,
    push_ready_at: u64,
    /// Vehicle health at the last think, to spot a sudden hit (snare, AT shot).
    pub(crate) vehicle_hp: Vec<(u32, f32)>,
    /// US vehicle crews outside, repairing.
    pub(crate) crew_repair: crate::ai_crew_repair::AiCrewRepair,
    last_garrison_try: u64,
    last_salvage_try: u64,
    /// Enemy cutoff point this think's free squads are steered at (level 15+).
    cutoff_focus: Option<u32>,
    /// M75 (BUG-402): this team's own cutoff to retake or hold, ahead of every other
    /// objective (every level).
    own_cutoff: Option<u32>,
    /// M75 (BUG-402): `(squad, point, tick)` sent to the own cutoff, so a squad on its
    /// way is not sent again.
    cutoff_sent: Vec<(u32, u32, u64)>,
    /// Own income per second (manpower, munitions, fuel), smoothed from the resources the
    /// observation shows think to think, and the last sample.
    income: [f32; 3],
    last_resources: Option<(u64, [f32; 3])>,
    /// Rank 16-20 strategy and micro state (Milestone 59); `None` below rank 16.
    elite: Option<ai_elite::EliteBrain>,
    /// Seed of the rank 16-20 strategy pick, when the host gave one.
    strategy_seed: Option<u64>,
    /// Milestone 60: mine clearing jobs and sandbag wire tries.
    m60: crate::ai_snares_and_mines::AiM60,
    /// Milestone 66: squads walking away from tanks.
    pub(crate) m66: crate::ai_danger_avoidance::AiM66,
    /// Milestone 68 (BUG-263): stalled cache sites.
    m68: crate::ai_construction::AiM68,
    /// Milestone 68b (BUG-271 .. BUG-274): wipe focus, crush runs, shoot-and-scoot, CAS.
    m68b: crate::ai_elite_micro::AiM68b,
    /// Milestone 71: this think's lanes (BUG-303) and the mine memory (BUG-304).
    lanes: LanePlan,
    m71: crate::ai_team_lanes::AiM71,
    /// Milestone 80 (BUG-458): captures seen through, no duels and no idling in the road.
    m80: crate::ai_capture_discipline::AiM80,
    /// Milestone 85 (BUG-527 ..): errands, and the ground as this think sees it.
    pub(crate) m85: crate::ai_objectives::AiM85,
    /// Milestone 86: the rule book of the level, and what its rules remember.
    pub m86: crate::ai_ladder::AiM86,
    /// The general this AI plays as. `None` is the Standard AI.
    persona: Option<&'static AiPersona>,
    /// The teammate's call it is acting on (#151).
    pub(crate) call: ai_team_calls::CallDuty,
}

/// The Milestone 45 name for the tactical AI: one controller, levels 1 to 20.
pub type AiController = TacticalAiController;

const ABILITY_GRENADE: u8 = 1;
const ABILITY_SMOKE: u8 = 2;
const ABILITY_OORAH: u8 = 3;
const ABILITY_AT_GRENADE: u8 = 4;
pub(crate) const ABILITY_VEHICLE_SMOKE: u8 = 5;
pub(crate) const ABILITY_BARRAGE: u8 = 6;
const ABILITY_REVERSE: u8 = 7;

/// A vehicle under this health ratio that is taking fire reverses home for repairs.
pub const AI_VEHICLE_REVERSE_HP: f32 = 0.5;
/// AT snares (RPG-43, Panzerfaust) go at vehicles this close (m).
pub const AI_SNARE_RANGE_M: f32 = 18.0;
/// Munitions an AT snare needs.
pub const AI_SNARE_MUN: f32 = 25.0;
/// Manpower kept back when the AI buys a resource cache. Only after the opening
/// ([`AI_CACHE_AFTER_SECS`]): a float the size of a squad starved caches entirely once the
/// AI spent its manpower properly (Milestone 29 soak: zero caches on all five maps).
pub const AI_CACHE_MP_FLOAT: f32 = 150.0;
/// No caches during the first minutes, while the army and its tech come first.
pub const AI_CACHE_AFTER_SECS: u64 = 240;
/// An off-map strike goes on enemies worth this much together
/// ([`crate::ai_objectives::AiM85::still_target`]): two rifle squads, or a gun and its cover.
const STRIKE_WORTH: f32 = 1.6;

/// Clearance the AI keeps from a house, shed or hedgerow footprint when picking cover (m).
pub const AI_SOLID_COVER_PAD_M: f32 = 0.8;
/// Aggression every level-built AI plays with, so a level-vs-level match differs only in
/// level.
pub const AI_LEVEL_AGGRESSION: f32 = 0.85;

impl TacticalAiController {
    pub fn new(label: impl Into<String>, aggression: f32) -> Self {
        let aggression = aggression.clamp(0.1, 1.0);
        Self {
            label: label.into(),
            aggression,
            directive: CommanderDirective {
                aggression,
                ..Default::default()
            },
            cover_cache: None,
            craters: Vec::new(),
            ability_used: Vec::new(),
            commander_selected: false,
            commander_asked: 0,
            options_set: false,
            last_elite_try: 0,
            last_strike_try: 0,
            last_heavy_try: 0,
            doctrine_tries: [0; 5],
            archetype: None,
            opening_index: 0,
            opening_hold: None,
            opening_rejects: 0,
            failed_sites: Vec::new(),
            base_heal_watch: Vec::new(),
            site_probe: None,
            last_cache_try: 0,
            level: AiLevel::default(),
            skill: AiLevel::default().skill(),
            paced: false,
            last_think: None,
            thinks: 0,
            influence: InfluenceMap::new(AiLevel::default().skill().threat_memory_ticks, false),
            intel: EnemyIntel::default(),
            push: None,
            push_ready_at: 0,
            vehicle_hp: Vec::new(),
            crew_repair: Default::default(),
            m60: crate::ai_snares_and_mines::AiM60::default(),
            m66: crate::ai_danger_avoidance::AiM66::default(),
            m68: crate::ai_construction::AiM68::default(),
            m68b: crate::ai_elite_micro::AiM68b::default(),
            lanes: LanePlan::default(),
            m71: crate::ai_team_lanes::AiM71::default(),
            m80: crate::ai_capture_discipline::AiM80::default(),
            last_garrison_try: 0,
            last_salvage_try: 0,
            cutoff_focus: None,
            own_cutoff: None,
            cutoff_sent: Vec::new(),
            income: [0.0; 3],
            last_resources: None,
            elite: None,
            strategy_seed: None,
            m85: crate::ai_objectives::AiM85::default(),
            m86: crate::ai_ladder::AiM86::default(),
            persona: None,
            call: Default::default(),
        }
    }

    /// A level `level` (1-20) AI for `player_id` that paces itself: it thinks every
    /// [`AiSkill::think_every_ticks`] however often [`PlayerController::decide`] is called,
    /// and gives at most [`AiSkill::orders_per_think`] unit orders per think. Every level
    /// gets the same resources, income, popcap, stats and fog of war as a human.
    pub fn new_with_level(player_id: u8, level: impl Into<AiLevel>) -> Self {
        let level = level.into();
        Self::new(
            format!("AI-{player_id} L{}", level.get()),
            AI_LEVEL_AGGRESSION,
        )
        .with_level(level)
    }

    /// Set the skill level (builder form). The AI paces itself from now on.
    pub fn with_level(mut self, level: impl Into<AiLevel>) -> Self {
        self.set_level(level);
        self
    }

    /// Set the skill level. The AI paces itself from now on.
    pub fn set_level(&mut self, level: impl Into<AiLevel>) {
        self.level = level.into();
        self.skill = self.level.skill();
        self.paced = true;
        self.influence =
            InfluenceMap::new(self.skill.threat_memory_ticks, self.skill.full_influence);
        self.elite = ai_elite::EliteTuning::for_level(self.level.get())
            .map(|tuning| ai_elite::EliteBrain::new(tuning, self.strategy_seed));
        self.m86.rules = crate::ai_ladder::RuleSet::for_level(self.level.get());
        self.m86.level = self.level.get();
        self.persona_tuning();
    }

    /// Play as `persona` (builder form): its commander, one of its build orders by match seed
    /// and seat, and its bias in the field. Level, income and sight stay as they are.
    pub fn with_persona(mut self, persona: &'static AiPersona, seed: u64, player: u8) -> Self {
        self.aggression = persona.aggression(self.aggression);
        self.directive.aggression = self.aggression;
        self.m86.commander = Some(persona.commander);
        self.m86.strategy = persona.pick_build(seed, player);
        self.persona = Some(persona);
        self.persona_tuning();
        self
    }

    /// The general this AI plays as (`None`: Standard AI).
    pub fn persona(&self) -> Option<&'static AiPersona> {
        self.persona
    }

    fn persona_tuning(&mut self) {
        if let (Some(p), Some(elite)) = (self.persona, self.elite.as_mut())
            && let Some(rank) = ai_elite::EliteTuning::for_level(self.level.get())
        {
            elite.tuning.raiders = rank.raiders + p.extra_flankers();
            // One round each side of the gun: there is no third side to send a squad to.
            elite.tuning.flankers = (rank.flankers + p.extra_flankers()).min(2);
        }
    }

    pub fn level(&self) -> AiLevel {
        self.level
    }

    pub fn skill(&self) -> AiSkill {
        self.skill
    }

    /// Whether a self-paced AI would think at `tick` (callers may skip building the
    /// observation otherwise). Always true for a caller-paced AI.
    pub fn thinks_at(&self, tick: u64) -> bool {
        !self.paced || self.regular_think_due(tick) || self.elite_reflex_due(tick)
    }

    fn regular_think_due(&self, tick: u64) -> bool {
        self.last_think
            .is_none_or(|last| tick >= last.saturating_add(self.skill.think_every_ticks))
    }

    /// Remembered enemy guns and the danger grid (read-only, for tests and overlays).
    pub fn influence(&self) -> &InfluenceMap {
        &self.influence
    }

    /// The combined-arms push being staged or fought (level 15+).
    pub fn active_push(&self) -> Option<&PushPlan> {
        self.push.as_ref()
    }

    /// Follow `archetype` for the opening, then the normal tactical build.
    pub fn with_archetype(mut self, archetype: AiArchetype) -> Self {
        self.set_archetype(Some(archetype));
        self
    }

    /// Replace the opening script. `None` restores the standard tactical build.
    /// The cursor restarts, so the same observation always yields the same commands.
    pub fn set_archetype(&mut self, archetype: Option<AiArchetype>) {
        self.archetype = archetype;
        self.opening_index = 0;
        self.opening_hold = None;
        self.opening_rejects = 0;
    }

    /// Give the AI read-only knowledge of the public map terrain cover (same map any human sees!).
    pub fn with_map_cover(mut self, cover: CoverGrid, playable_w: f32, playable_h: f32) -> Self {
        self.cover_cache = Some((cover, playable_w, playable_h));
        self
    }

    pub fn set_directive(&mut self, directive: CommanderDirective) {
        self.aggression = directive.aggression.clamp(0.2, 1.0);
        self.directive = directive;
    }

    pub fn directive(&self) -> &CommanderDirective {
        &self.directive
    }

    /// Light (1) or Heavy (2) cover of the map itself at `(x, z)`; 0 for none.
    fn map_cover_cell(&self, x: f32, z: f32) -> u8 {
        let Some((cover, pw, ph)) = self.cover_cache.as_ref() else {
            return 0;
        };
        let cell = cover.cover_at_world(x, z, *pw, *ph);
        if cell == 1 || cell == 2 { cell } else { 0 }
    }

    /// [`Self::map_cover_cell`], or that of the crater there when it is better.
    pub(crate) fn cover_cell(&self, x: f32, z: f32) -> u8 {
        let inside = |c: &&crate::ai_observed_field::ObservedCrater| {
            dist_sq(c.x, c.z, x, z) <= c.radius * c.radius
        };
        let crater = self.craters.iter().filter(inside).map(|c| c.level).max();
        self.map_cover_cell(x, z).max(crater.unwrap_or(0))
    }

    /// Heavy (2) or Light (1) ground near `(cx, cz)`. Open and negative/red cells are ignored.
    /// Best green/yellow cover within `radius_m`. When `sweet` is set, spots whose distance
    /// to that enemy sits in `[min, max]` outrank closer but worse-ranged spots.
    pub(crate) fn best_cover(
        &self,
        cx: f32,
        cz: f32,
        radius_m: f32,
        enemy: Option<(f32, f32)>,
        sweet: Option<(f32, f32)>,
        taken: &[(f32, f32)],
    ) -> Option<(f32, f32, u8)> {
        let objects = self.cover_cache.as_ref().map_or(&[][..], |c| &c.0.objects[..]);
        let cell_at = |x: f32, z: f32| self.map_cover_cell(x, z);
        let mut best: Option<(u8, u8, f32, f32, f32)> = None;
        // Houses, sheds and bocage are solid: their cover halo reaches into the footprint,
        // and a squad sent there piles up at the wall (several AI squads stuck in one
        // cottage). Only spots outside every solid footprint count.
        let reach = radius_m + 12.0;
        let solids: Vec<&poz2_map::CoverObject> = objects
            .iter()
            .filter(|o| {
                (!o.destructible || o.blocks_infantry) && dist_sq(o.x, o.z, cx, cz) <= reach * reach
            })
            .collect();
        let inside_solid = |x: f32, z: f32| {
            solids.iter().any(|o| {
                let (dx, dz) = (x - o.x, z - o.z);
                let along = (dx * o.tangent_x + dz * o.tangent_z).abs();
                let across = (dx * o.normal_x + dz * o.normal_z).abs();
                along <= o.half_len + AI_SOLID_COVER_PAD_M
                    && across <= o.half_depth + AI_SOLID_COVER_PAD_M
            })
        };
        let mut consider = |x: f32, z: f32, level: u8| {
            if level == 0 || inside_solid(x, z) {
                return;
            }
            let d_origin = dist_sq(cx, cz, x, z);
            if d_origin > radius_m * radius_m {
                return;
            }
            if taken
                .iter()
                .any(|&(tx, tz)| dist_sq(tx, tz, x, z) < 4.5 * 4.5)
            {
                return;
            }
            let sweet_ok = match (enemy, sweet) {
                (Some((ex, ez)), Some((lo, hi))) => {
                    let d = dist_sq(ex, ez, x, z).sqrt();
                    d >= lo && d <= hi
                }
                _ => true,
            };
            let sweet_rank = u8::from(sweet_ok);
            let better = match best {
                None => true,
                Some((bs, bl, bd, _, _)) => {
                    sweet_rank > bs
                        || (sweet_rank == bs && (level > bl || (level == bl && d_origin < bd)))
                }
            };
            if better {
                best = Some((sweet_rank, level, d_origin, x, z));
            }
        };

        // A crater covers from every side: its middle, where the whole squad fits in.
        for c in &self.craters {
            consider(c.x, c.z, self.cover_cell(c.x, c.z));
        }
        for obj in objects {
            if obj.level != 1 && obj.level != 2 {
                continue;
            }
            if dist_sq(obj.x, obj.z, cx, cz) > (radius_m + 2.0) * (radius_m + 2.0) {
                continue;
            }
            let (sx, sz) = if let Some((ex, ez)) = enemy {
                let dot = obj.normal_x * (ex - obj.x) + obj.normal_z * (ez - obj.z);
                let sign = if dot >= 0.0 { 1.0 } else { -1.0 };
                let pad = obj.half_depth + 0.85;
                (
                    obj.x + obj.normal_x * sign * pad,
                    obj.z + obj.normal_z * sign * pad,
                )
            } else {
                (
                    obj.x + obj.normal_x * (obj.half_depth + 0.85),
                    obj.z + obj.normal_z * (obj.half_depth + 0.85),
                )
            };
            consider(sx, sz, obj.level);
        }

        let steps = 12u32;
        let radii = [3.5f32, 6.5, 10.0, radius_m];
        for step in 0..steps {
            let ang = (step as f32) * std::f32::consts::TAU / steps as f32;
            for &r in &radii {
                let r = r.min(radius_m);
                if r < 1.0 {
                    continue;
                }
                let x = cx + ang.pcos() * r;
                let z = cz + ang.psin() * r;
                consider(x, z, cell_at(x, z));
            }
        }
        consider(cx, cz, cell_at(cx, cz));
        best.map(|(_, level, _, x, z)| (x, z, level))
    }

    /// BUG-458 (M80): the spot behind the nearest thing a rifleman at `enemy` cannot shoot
    /// through (a house, a hedge, a clump of trees) within `reach` of `sq`.
    pub(crate) fn m80_behind_sight_blocker(
        &self,
        sq: &crate::ObservedSquad,
        enemy: (f32, f32),
        reach: f32,
    ) -> Option<(f32, f32)> {
        let (grid, pw, ph) = self.cover_cache.as_ref()?;
        grid.objects
            .iter()
            .filter(|o| !o.destructible && o.half_len >= 1.5)
            .filter_map(|o| {
                let (dx, dz) = (o.x - enemy.0, o.z - enemy.1);
                let d = dx.phypot(dz);
                if d < 1.0 {
                    return None;
                }
                let (ux, uz) = (dx / d, dz / d);
                // How far the box reaches along the line of sight.
                let half = o.half_len * (ux * o.tangent_x + uz * o.tangent_z).abs()
                    + o.half_depth * (ux * o.normal_x + uz * o.normal_z).abs();
                let at = (o.x + ux * (half + 2.0), o.z + uz * (half + 2.0));
                let walk = dist_sq(sq.x, sq.z, at.0, at.1);
                (walk <= reach * reach && at.0.abs() < pw * 0.48 && at.1.abs() < ph * 0.48)
                    .then_some((walk, o.entity_id, at))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|b| b.2)
    }

    /// The point idle `sq` takes when every point is already somebody's errand.
    pub(crate) fn m80_point_to_take<'a>(
        &self,
        obs: &'a PlayerObservation,
        sq: &crate::ObservedSquad,
    ) -> Option<&'a crate::ObservedPoint> {
        let p = self
            .m85
            .objective(obs, sq, Wishes::default(), &self.lanes)?;
        let held = p.owner_team == Some(obs.team) && p.capture_progress >= 0.999;
        (!held).then_some(p)
    }

    fn faction_hint(&self) -> Option<Faction> {
        parse_faction(&self.label).or_else(|| parse_faction(&self.directive.plan_summary))
    }

    pub(crate) fn ability_ready(&self, squad: u32, kind: u8, tick: u64) -> bool {
        let secs = match kind {
            ABILITY_REVERSE => 20,
            _ => self.skill.ability_cooldown_secs,
        };
        let wait = u64::from(crate::SIM_TICK_HZ) * secs;
        self.ability_used
            .iter()
            .find(|row| row.0 == squad && row.1 == kind)
            .map(|row| tick.saturating_sub(row.2) >= wait)
            .unwrap_or(true)
    }

    pub(crate) fn mark_ability(&mut self, squad: u32, kind: u8, tick: u64) {
        if let Some(row) = self
            .ability_used
            .iter_mut()
            .find(|row| row.0 == squad && row.1 == kind)
        {
            row.2 = tick;
        } else {
            self.ability_used.push((squad, kind, tick));
        }
        if self.ability_used.len() > 64 {
            self.ability_used.sort_by_key(|row| row.2);
            let drop_n = self.ability_used.len() - 48;
            self.ability_used.drain(0..drop_n);
        }
    }
}

impl PlayerController for TacticalAiController {
    fn name(&self) -> &str {
        &self.label
    }

    fn decide(&mut self, obs: &PlayerObservation) -> Vec<SimCommand> {
        // BUG-457 (M80): a human's army is always played at the top level.
        if obs.m80.ai_takeover && self.level.get() < crate::ai_capture_discipline::AI_TAKEOVER_LEVEL {
            self.set_level(crate::ai_capture_discipline::AI_TAKEOVER_LEVEL);
        }
        // Milestone 45: a level-built AI thinks only on its own cadence (its reaction time).
        if !self.thinks_at(obs.tick) {
            return Vec::new();
        }
        // Up to level 17 nobody dodges by the sound of a gun.
        let unheard = self.m86.without_unheard(obs);
        let obs = unheard.as_ref().unwrap_or(obs);
        // Milestone 59: a rank 16+ dodge that falls due between two thinks is a reflex: the
        // squads in the blast step out, and nothing else is decided.
        if self.paced && self.elite.is_some() && !self.regular_think_due(obs.tick) {
            let mut cmds = Vec::new();
            let mut handled = Vec::new();
            self.elite_dodge(obs, &mut cmds, &mut handled);
            return cmds;
        }
        self.last_think = Some(obs.tick);
        self.thinks += 1;
        self.craters.clone_from(&obs.m60.craters);
        // sWS trucks on their way to unpack drive themselves; ordering one about keeps it
        // from ever reaching its site (the OKW Motor Pool never went up).
        let without_trucks;
        let obs = if obs.sws_in_transit.is_empty() {
            obs
        } else {
            let mut o = obs.clone();
            o.own_squads
                .retain(|s| !obs.sws_in_transit.iter().any(|(t, _)| *t == s.id));
            without_trucks = o;
            &without_trucks
        };
        // US crews mend their own vehicles; until they are back in they are no squads to send.
        let mut crew_orders = self.crew_repairs(obs);
        let without_crews;
        let obs = if crew_orders.crews.is_empty() {
            obs
        } else {
            let mut o = obs.clone();
            o.own_squads.retain(|s| !crew_orders.crews.contains(&s.id));
            without_crews = o;
            &without_crews
        };
        // BUG-620 (M85): a weapon is paid for at the rack. What a squad on its way there will
        // pay is spent: three squads used to walk for one Bren.
        let without_bills;
        let obs = if obs.m85.fetching.is_empty() {
            obs
        } else {
            let mut o = obs.clone();
            let bills: f32 = o.m85.fetching.iter().map(|f| f.1).sum();
            o.resources.munitions = (o.resources.munitions - bills).max(0.0);
            without_bills = o;
            &without_bills
        };
        let skill = self.skill;
        if skill.avoids_mg_arcs {
            self.influence.update(obs);
        }
        if skill.counter_picks {
            self.intel.update(obs);
        }
        self.track_income(obs);
        let elite = self.elite.is_some();
        if elite {
            self.elite_begin(obs);
        }
        // BUG-303 (M71): which points are this player's to care for in a big team.
        self.lanes = LanePlan::new(obs);
        self.m71.watch(obs);
        self.cutoff_focus = if skill.full_influence {
            cutoff_raid_target(obs, &self.lanes)
        } else {
            None
        };
        self.own_cutoff = own_cutoff_target(obs, &self.lanes);
        self.m86.survey(obs);
        self.m86.survey_yard(obs);
        self.m85.dots = self.m86.settled_dots();
        self.m85.gone = self.m86.gone_home();
        self.m85.clock = self.m86.clock(obs);
        // v0.88.0: what is in the bank when the last ticket goes was no use.
        let last_stand =
            self.m86.has(crate::ai_ladder::Rule::LastStand) && self.m85.clock.take > 1.5;
        self.m85.guns_want_company = self.m86.has(crate::ai_ladder::Rule::GunScreen);
        self.m85.gun_points = self.m86.gun_points(obs);
        self.m85.late_men = self.m86.has(crate::ai_ladder::Rule::LateMerge)
            && obs.tick >= crate::ai_salvage_crew::LATE_SECS * u64::from(crate::SIM_TICK_HZ);
        self.m85.officers = self.m86.has(crate::ai_ladder::Rule::Officers);
        self.m85.opening = if self.m86.has(crate::ai_ladder::Rule::GroundFirst) {
            crate::ai_objectives::AiM85::opening_left(obs.tick)
        } else {
            0.0
        };
        self.m85.in_passing = self.m86.has(crate::ai_ladder::Rule::OnTheWay);
        self.m85.armour_out = self.m86.has(crate::ai_ladder::Rule::ArmourOut)
            && !obs.m71.allies.is_empty()
            && obs.own_squads.iter().any(|s| ARMOR_ROLES.contains(&s.role));
        self.m86.think_it_over(obs);
        self.m85.leans.clone_from(&self.m86.brain.advice.sectors);
        self.m85.posture = self.m86.brain.advice.posture;
        self.take_stance(obs);
        self.m85.survey(obs);
        self.base_heal_watch.retain(|w| {
            obs.own_squads.iter().any(|s| {
                s.id == w.0
                    && s.hp_ratio < 0.88
                    && dist_sq(s.x, s.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0
            })
        });
        let mut cmds = Vec::new();
        if !self.options_set {
            cmds.push(SimCommand::SetAttackStance {
                stance: crate::combat::attack_stance::AttackStance::SmartCloseIn,
            });
            // BUG-560 (M85): its men climb the low walls they used to walk round. On Red Ball
            // Express that is 230 m to the southern victory point instead of 380.
            cmds.push(SimCommand::SetAutoVault { enabled: true });
            self.options_set = true;
        }
        // BUG-631: what it brings is on the card from the next think on. A commander picked in
        // this one came from the loadout before, and the sim refused it.
        let mut packing = false;
        if self.archetype.is_none() {
            let build = self.strategy().map(|s| s.key);
            let loadout = self.m86.loadout(obs, self.obs_faction(obs), build);
            packing = loadout.is_some();
            cmds.extend(loadout);
        }
        cmds.append(&mut crew_orders.cmds);
        let mut handled: Vec<u32> = crew_orders.busy.clone();
        // Who walks to a weapon rack has his errand.
        let mut reserved: Vec<u32> = obs.m85.fetching.iter().map(|f| f.0).collect();
        reserved.extend(crew_orders.busy);
        let order = squad_order(obs);
        self.resolve_site_probe(obs);

        // BUG-304 (M71): an engineer seen or shot at drops the mine it is laying.
        let runs_home = |s: &crate::ObservedSquad| should_retreat(s, obs, skill.preserves_squads);
        if !self.m86.overlooks(obs) {
            self.m71.abort_seen(obs, runs_home, &mut cmds, &mut handled);
        }

        // 0. Level 10+ (BUG-543, M85): sprint out of a visible grenade, satchel or shell, and
        // off burning ground, before anything else.
        let (had_orders, had_handled) = (cmds.len(), handled.len());
        if elite {
            // Rank 16+: on a human reaction time, by the shortest way out, vehicles too.
            self.elite_dodge(obs, &mut cmds, &mut handled);
        }
        if skill.dodges_grenades {
            self.m85_dodge(obs, &mut cmds, &mut handled, elite);
        }

        let mut dodging: Vec<u32> = handled[had_handled..].to_vec();
        let steps: Vec<SimCommand> = cmds[had_orders..].to_vec();

        // 1. Abilities first so a retreating squad can still pop smoke / Oorah! this tick.
        self.issue_squad_abilities(obs, &order, &mut cmds, &handled);

        // 1a. Rank 16+: snipers kite behind their screen.
        if elite {
            self.elite_snipers(obs, &mut cmds, &mut handled);
        }
        // A tank that is ramming drives on; the rule below would call it back.
        handled.extend(self.m86.ramming(obs));
        // 1b. BUG-546 (M85), level 10+: a hurt vehicle goes home, keeps off riflemen and guns,
        // and never drives out alone.
        if skill.counter_picks {
            // v0.88.0: out of the enemy's overwatch circles, and no battery is overrun.
            self.leave_overwatch(obs, &mut cmds, &mut handled);
            self.guard_batteries(obs, &mut cmds, &mut handled);
            self.m85_vehicles(obs, &mut cmds, &mut handled);
            self.armor_first(obs, &mut cmds);
        }
        self.vehicle_hp = obs
            .own_squads
            .iter()
            .filter(|s| s.role.is_vehicle())
            .map(|s| (s.id, s.hp_ratio))
            .collect();

        // 2. Squad preservation: reinforce at HQ, retreat before a wipe. From here on every
        // purchase finds the bank as the orders before it leave it (BUG-159; BUG-553, M85).
        let army = self.obs_faction(obs);
        let mut purse = crate::ai_spending::Purse::new(obs, army);
        // BUG-719: what Anti-Tank Overwatch costs is not there for anything else.
        let watch = if last_stand { 0.0 } else { self.overwatch_price(obs) };
        purse.left.resources.munitions -= watch;
        let turn = self.m86.refill_turn(obs, purse.after(&cmds).resources.manpower);
        for &idx in &order {
            let sq = &obs.own_squads[idx];
            if sq.retreating {
                handled.push(sq.id);
                continue;
            }
            if handled.contains(&sq.id) {
                continue;
            }
            let at_base = dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0;
            let wounded = sq.hp_ratio < 0.88;
            if at_base && wounded && self.hold_at_base(sq, obs.tick) {
                // BUG-539 (M85): up to full strength, also while saving for the next tier or
                // tank. It was half strength, and a squad short of men stays at home: on
                // Langreskaya a US army of six squads, three men each, stood in its yard for
                // a minute and more with 240 manpower in the bank for the next officer, while
                // the enemy took every point.
                let man = (obs.m85.refills.iter())
                    .find(|r| r.squad == sq.id)
                    .filter(|_| turn.as_ref().is_none_or(|t| t.contains(&sq.id)))
                    .filter(|_| !self.m86.skeleton(obs, sq))
                    .filter(|man| purse.after(&cmds).resources.manpower >= man.price);
                let out = self.m86.skeleton(obs, sq)
                    || self.m86.leaves_short(obs, sq, man.is_some());
                if man.is_some() {
                    cmds.push(SimCommand::Reinforce { squad_id: sq.id });
                }
                if !out {
                    handled.push(sq.id);
                }
                continue;
            }
            let runs = should_retreat_at(sq, obs, skill.preserves_squads, self.m85.posture.careful)
                || self.elite_overrun(sq, obs)
                || (skill.preserves_squads && self.m85.breaks_off(obs, sq));
            if self.m86.sees_too_late(obs, sq.id, runs) {
                continue;
            }
            if runs && self.m86.smokes_its_way_out(obs, sq, &mut cmds) {
                handled.push(sq.id);
                continue;
            }
            if runs {
                cmds.push(SimCommand::Retreat { squad_id: sq.id });
                handled.push(sq.id);
                continue;
            }
            // A hurt vehicle under fire backs off toward the HQ, nose to the enemy, and an
            // engineer meets it there (`assign_engineers`).
            if let Some(cmd) = self.reverse_damaged_vehicle(sq, obs) {
                cmds.push(cmd);
                handled.push(sq.id);
            }
        }

        // 2b. HQ in ruins with no engineer left: call the emergency engineers (Milestone 26).
        if obs.can_call_emergency_engineers {
            cmds.push(SimCommand::CallInEmergencyEngineers);
        }

        // 2c. #151: what a teammate called for, with the squads the rules above left free.
        self.answer_team_call(obs, &mut cmds, &handled, &mut reserved);

        // 3-4. Opening script, or the standard ladder once that script is finished.
        // One structure or one unit per decision, same as the unscripted AI.
        // Engineers stay on the new site this tick so a move order cannot cancel it.
        let scripted = self.script_opening(obs, &mut cmds, &mut reserved);
        // Milestone 86: a beginner forgets the base for a while, and the money piles up.
        if !scripted && !self.m86.forgets_base(obs) {
            // BUG-545 (M85): a light vehicle comes before the next tier.
            if elite {
                self.elite_census(obs);
                self.m85.path = self.elite_path(obs, army);
                self.m85.light = self.elite_light(obs);
            } else {
                let lean = self.m86.has(crate::ai_ladder::Rule::LeanTech);
                self.m85.path = (lean.then(|| crate::ai_spending::lean_path(army)).flatten())
                    .or_else(|| self.okw_guns_first(army));
            }
            if self.m86.has(crate::ai_ladder::Rule::EarlyArmour)
                && let Some(light) = crate::ai_vehicle_tactics::early_light(obs, army)
            {
                self.m85.light = Some(light);
            }
            let light = if skill.counter_picks {
                self.m85.light_vehicle(purse.after(&cmds), army)
            } else {
                None
            };
            if let Some(crate::ai_vehicle_tactics::Light::Order(cmd)) = &light {
                cmds.push(cmd.clone());
            }
            if light.is_none() {
                self.queue_structure(purse.after(&cmds), &mut cmds);
            }
            let bank = purse.after(&cmds);
            let no_carrier = self.m86.has(crate::ai_ladder::Rule::EarlyCarrier)
                && crate::ai_meta::no_carrier(obs, army);
            let mut plan = ProductionPlan {
                counters: skill.counter_picks.then(|| self.intel.needs()),
                goal: if skill.counter_picks {
                    self.forecast_goal(bank)
                } else {
                    savings_goal(bank)
                },
                smart_macro: skill.counter_picks,
                extra_infantry: usize::from(skill.combined_arms),
                matchup: if self.m86.has(crate::ai_ladder::Rule::ModeStrategy) {
                    crate::ai_meta::matchup(
                        bank,
                        army,
                        &self.m86.wishes,
                        self.m86.has(crate::ai_ladder::Rule::FreshBooks),
                        self.m86.has(crate::ai_ladder::Rule::KubelScout),
                    )
                } else {
                    Vec::new()
                },
                hold_mp: self.mp_held_for_goal(bank).is_some()
                    && obs
                        .own_squads
                        .iter()
                        .filter(|s| !s.role.is_vehicle())
                        .count()
                        >= 5,
                no_carrier,
            };
            if let Some(p) = self.persona.filter(|p| obs.faction == Some(p.faction)) {
                plan.matchup.extend(p.wishes(|role| count_with_queue(obs, role)));
            }
            plan.matchup
                .retain(|m| !(no_carrier && m.0 == SquadRole::ScoutVehicle));
            let flak = self.prepare_for_rivals(bank, army, &mut plan);
            if last_stand {
                plan.goal = (0.0, 0.0, 0.0);
                plan.hold_mp = false;
                self.m86.count(crate::ai_ladder::Rule::LastStand);
            }
            // BUG-538 (M85): medics before the next squad.
            let aid = if skill.counter_picks {
                self.m85.healing(purse.after(&cmds), army)
            } else {
                None
            };
            if let Some(crate::ai_healing::Aid::Order(cmd)) = &aid {
                reserved.extend(cmd.squad_id());
                cmds.push(cmd.clone());
            }
            if aid.is_none() && matches!(light, None | Some(crate::ai_vehicle_tactics::Light::SaveFuel)) {
                let bank = purse.after(&cmds);
                let (goal, hold_mp) = (plan.goal, plan.hold_mp);
                let pick = choose_production_with(bank, &self.directive, plan);
                // Rank 16+ (BUG-552, M85): with the units of its strategy in between.
                let own = if flak.is_some() {
                    flak
                } else {
                    let own = if elite {
                        self.elite_pick(bank, pick, goal, hold_mp)
                    } else {
                        pick.map(|role| SimCommand::Produce { role })
                    };
                    let spoken_for = hold_mp || own.is_none() && self.elite_saving() > 0.0;
                    self.m86.mix(bank, army, self.intel.needs(), own, spoken_for, goal.2)
                };
                cmds.extend(own);
                if elite {
                    purse.keep(self.elite_saving());
                }
            }
            // BUG-533 (M85): weapon racks and Soviet grenades come early.
            if skill.counter_picks {
                cmds.extend(self.m85.side_tech(purse.after(&cmds), army));
            }
            // Base-building side research and commander squad upgrades, from spare income.
            cmds.extend(self.base_tech_research(purse.after(&cmds)));
            cmds.extend(commander_upgrade_purchase(self, purse.after(&cmds)));
            // Level 10+: banked munitions become LMGs and AT launchers on the line squads.
            if skill.counter_picks {
                let armor = self.intel.needs().armor();
                let busy = |id: u32| {
                    handled.contains(&id)
                        || reserved.contains(&id)
                        || self.m66.evading(id)
                        || self.push.as_ref().is_some_and(|p| p.members.contains(&id))
                };
                if let Some((order, walks)) = self.m85.arm(purse.after(&cmds), armor, &busy) {
                    // BUG-620: one that walks to the rack for it gets no other errand.
                    reserved.extend(order.squad_id().filter(|_| walks));
                    cmds.push(order);
                }
            }
        }

        if last_stand {
            self.m85.spend_all();
        }
        // 5. Finish abandoned buildings, then weld tanks that are falling back.
        self.assign_engineers(obs, &order, &mut cmds, &handled, &mut reserved);
        // 5b. Spare manpower goes into fuel / munitions caches on safe strategic points.
        self.issue_cache(purse.after(&cmds), &mut cmds, &mut reserved);
        // BUG-263 (M68): a half-built cache is finished, or cancelled after 120 s alone.
        crate::ai_construction::ai_finish_or_cancel_caches(&mut self.m68, obs, &mut cmds, &mut reserved);
        // 5b''. The named rules of Milestone 86.
        {
            let left = purse.after(&cmds);
            let mut desk = crate::ai_ladder_tactics::Desk {
                munitions: (left.resources.munitions - self.m85.saving()).max(0.0),
                manpower: left.resources.manpower,
                cmds: &mut cmds,
                handled: &mut handled,
                reserved: &mut reserved,
            };
            let before = (desk.manpower, desk.munitions);
            self.m86.tactics(obs, &mut self.m85, &mut desk);
            let spent = (before.0 - desk.manpower, before.1 - desk.munitions);
            purse.settle(spent.0, spent.1, &cmds);
        }
        // 5b'. Rank 16+ (M68b): finish retreating wipes (focus fire, lead grenades), crush
        // runs, shoot-and-scoot and priority barrages, and the recon + strafe combo.
        if let Some(level) = self.elite_tuning().map(|t| t.level) {
            let left = purse.after(&cmds).clone();
            self.m68b.cas_beside = self.m86.has(crate::ai_ladder::Rule::CasOffset);
            let last_cas = self.m68b.last_cas;
            crate::ai_elite_micro::micro(
                &mut self.m68b,
                &left,
                level,
                &mut cmds,
                &mut handled,
                &mut reserved,
            );
            if self.m68b.cas_beside && self.m68b.last_cas != last_cas {
                self.m86.count(crate::ai_ladder::Rule::CasOffset);
            }
        }
        // 5c. Mortars and rocket artillery shell MGs, garrisons and AT guns.
        self.issue_barrages(obs, &order, &mut cmds, &handled, &mut reserved);
        // 5d. Level 10+: houses on the points, mines on the approaches, sandbags on open
        // flags; level 15+ salvages wrecks and recrews abandoned guns.
        if skill.garrisons || skill.fieldcraft || skill.salvages {
            // BUG-533 (M85): nor laid as mines. BUG-620: out of what this think has left.
            let mut left = purse.after(&cmds).clone();
            left.resources.munitions = (left.resources.munitions - self.m85.saving()).max(0.0);
            self.issue_fieldcraft(&left, &order, &mut cmds, &handled, &mut reserved);
        }
        // 5e. Level 15+: one synchronized combined-arms push at a time.
        if skill.combined_arms {
            self.run_push(obs, &mut cmds, &handled, &mut reserved);
        }
        // 5f. Rank 16+: own guns face the real threat, squads leave MG arcs sideways, two
        // flankers go round a pinning gun; fresh squads raid enemy points nobody guards.
        if elite {
            self.elite_team_weapons(obs, &mut cmds, &mut handled, &reserved);
            self.elite_raids(obs, &mut cmds, &handled, &mut reserved);
        }

        // 5g. M75 (BUG-402): the team's own cut-off supply line pulls the nearest squads.
        self.hold_own_cutoff(obs, &mut cmds, &mut handled, &reserved);

        // 5h. v0.88.0: somebody looks into the circle the off-map guns watch.
        self.overwatch_eyes(obs, &mut cmds, &handled, &mut reserved);

        // 6. Idle combat squads: focus fire, flanks, cover, points.
        let mut taken: Vec<(f32, f32)> = Vec::new();
        let mut claimed: Vec<u32> = Vec::new();
        let mg_contact = if skill.smoke_flanks {
            pinning_mg(obs)
        } else {
            None
        };
        let flanker = mg_contact.and_then(|pin| choose_flanker(obs, pin, &handled, &reserved));
        // Points covered by a remembered MG arc are not walked onto head first.
        let covered: Vec<u32> = if skill.avoids_mg_arcs {
            // Victory and fuel points are still contested, only routed around the arc.
            obs.points
                .iter()
                .filter(|p| p.owner_team != Some(obs.team))
                .filter(|p| !matches!(p.kind, PointKind::Victory | PointKind::Fuel))
                .filter(|p| self.influence.infantry_danger(p.x, p.z) >= DANGER_HIGH)
                .map(|p| p.id)
                .collect()
        } else {
            Vec::new()
        };

        for &idx in &order {
            let sq = &obs.own_squads[idx];
            if sq.retreating || handled.contains(&sq.id) || reserved.contains(&sq.id) {
                continue;
            }
            if self.m86.forgets_squad(obs, sq.id) {
                continue;
            }
            // BUG-534 (M85): and one that stands there fights on from there.
            if sq.idle
                && let Some(order) = self.m85.gun_in_contact(obs, sq)
            {
                cmds.extend(order);
                continue;
            }
            // BUG-454 (M79): an HMG that meets enemies on the march sets up where it stands.
            if let Some(cmd) = hmg_setup_on_contact(sq, obs) {
                cmds.push(cmd);
                continue;
            }
            // An ambulance never fights (BUG-454, M79); it stands at home (BUG-538, M85).
            if sq.ambulance {
                continue;
            }
            let reacting = !sq.idle && sq.suppression >= 0.20 && mg_contact.is_some();
            // Rank 16+ (BUG-552, M85): a squad on its way somewhere it is no longer wanted.
            let turns_off = !sq.idle
                && !sq.in_combat
                && !sq.garrisoned
                && matches!(sq.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                && self.elite_tuning().is_some_and(|t| {
                    self.m85
                        .second_thoughts(obs, sq, &covered, &self.lanes, t.second_thoughts)
                });
            if !sq.idle && !reacting && !turns_off {
                continue;
            }

            // v0.88.0: a crew with nothing to do takes the empty point beside it.
            if sq.idle
                && let Some(cmd) = self.idle_recap(obs, sq, &mut claimed)
            {
                cmds.push(cmd);
                continue;
            }
            if sq.role == SquadRole::AtGun && sq.idle {
                let cmd = position_at_gun(sq, obs, &self.lanes);
                let (cmd, raid) = match self.m86.rak_post(obs, sq, &cmd) {
                    Some(None) => continue,
                    Some(Some(closer)) => (closer, true),
                    None => (cmd, false),
                };
                if !self.m85.on_post(obs, sq, &cmd) {
                    cmds.push(cmd);
                    if raid {
                        self.m86.count(crate::ai_ladder::Rule::RakRaids);
                    }
                }
                continue;
            }
            // Every combat vehicle fights like a tank (standoff from AT, armor first); rocket
            // trucks and mortars hold back with the MGs between barrages.
            if sq.role.is_vehicle() && sq.role != SquadRole::RocketArtillery {
                if sq.idle
                    && let Some(cmd) = self.command_tank(sq, obs, &mut taken)
                {
                    cmds.push(cmd);
                }
                continue;
            }
            if matches!(
                sq.role,
                SquadRole::MachineGun | SquadRole::Mortar | SquadRole::RocketArtillery
            ) {
                if sq.idle
                    && let Some(cmd) = self.command_mg(sq, obs, &mut taken)
                    && !self.m85.on_post(obs, sq, &cmd)
                {
                    cmds.push(cmd);
                }
                continue;
            }
            if !matches!(
                sq.role,
                SquadRole::LineInfantry
                    | SquadRole::Pioneer
                    | SquadRole::EliteInfantry
                    | SquadRole::Sniper
            ) {
                continue;
            }

            if sq.idle
                && let Some((x, z)) = crate::ai_late_game::commissar_post(self, obs, sq)
            {
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: None,
                });
                continue;
            }
            cmds.extend(self.command_infantry(
                sq,
                obs,
                mg_contact,
                flanker,
                &covered,
                &mut taken,
                &mut claimed,
            ));
        }

        if !packing {
            purse.after(&cmds);
            purse.left.resources.munitions += watch;
            self.issue_commander(purse.after(&cmds), &mut cmds);
        }
        self.note_site_probe(obs, &cmds);
        if self.paced {
            cmds = self.cap_unit_orders(cmds);
        }
        // Milestone 60: AT snares, remembered mines and sandbag wire, after the order cap
        // so a snare on a tank is never the order that was cut.
        crate::ai_snares_and_mines::orders(&mut self.m60, obs, true, &mut cmds);
        // Milestone 80 (BUG-458), before the rules that keep a squad alive: those still win.
        handled.extend(reserved.iter().copied());
        let mut m80 = std::mem::take(&mut self.m80);
        crate::ai_capture_discipline::orders(&mut m80, self, obs, &handled, &mut cmds);
        self.m80 = m80;
        crate::ai_healing::park_ambulances(obs, &mut cmds);
        if skill.dodges_grenades {
            crate::ai_infantry_contact::keep_off_fires(obs, &mut cmds);
        }
        let planned = cmds.clone();
        // BUG-608 (M85): a gun with enemy infantry before it and nobody to hold them off.
        if skill.counter_picks {
            let deep = self.m86.has(crate::ai_ladder::Rule::GunDepth);
            self.m85.guns_step_back(obs, &mut cmds, deep);
        }
        self.m86.keep_crews_small(obs, &mut cmds);
        // Milestone 66: bare infantry keep off enemy tanks (BUG-246) and everyone walks
        // out of a seen artillery strike (BUG-241), last so no other rule turns them back.
        crate::ai_danger_avoidance::orders(&mut self.m66, obs, &mut cmds, |id| self.m68b.escaping(id));
        // Milestone 68b (BUG-274): artillery and hurt tanks leave a strafe lane sideways.
        if let Some(level) = self.elite_tuning().map(|t| t.level) {
            crate::ai_elite_micro::late_orders(&mut self.m68b, obs, level, &mut cmds);
        }
        // BUG-312 (M71): nobody walks two steps each toward two goals in turn. What the late
        // rules above added keeps a squad alive and always goes.
        self.m71
            .hold_course(obs, &mut cmds, |c| !planned.contains(c));
        // BUG-550 and BUG-551 (M85): the same for men who crawl, and for any two rules that
        // disagree. A step out of a blast is the last word (BUG-543).
        let m66 = &self.m66;
        let escaping = |id: u32| m66.evading(id) || dodging.contains(&id);
        if skill.dodges_grenades {
            crate::ai_infantry_contact::crawl_on(&mut self.m85, obs, &mut cmds, escaping);
        }
        crate::ai_route_memory::settle(&self.m85, obs, &mut cmds, escaping);
        crate::ai_infantry_contact::let_them_throw(obs, &mut cmds, escaping);
        dodging.retain(|id| !self.m66.evading(*id));
        crate::ai_infantry_contact::keep_dodging(&dodging, &steps, &mut cmds);
        // BUG-622: after every rule that may still drop an order.
        crate::ai_route_memory::keep_the_way_round(&mut self.m85, obs, &mut cmds, |id| {
            dodging.contains(&id) || self.m66.evading(id)
        });
        self.m86.nets_off(obs, &mut cmds);
        self.keep_out_of_overwatch(obs, &mut cmds);
        self.m85.guns_finish_turning(obs, &mut cmds);
        self.m85.note(obs, &cmds);
        cmds
    }
}

impl TacticalAiController {
    fn issue_squad_abilities(
        &mut self,
        obs: &PlayerObservation,
        order: &[usize],
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
    ) {
        let mut mun = obs.resources.munitions;
        // BUG-533 (M85): what is saved for a squad's weapon is not thrown away before.
        let keep = self.m85.saving();
        let tick = obs.tick;
        for &idx in order {
            let sq = &obs.own_squads[idx];
            if (sq.retreating && sq.suppression < 0.25) || handled.contains(&sq.id) {
                continue;
            }
            // Panzer Tactician: a hurt Wehrmacht vehicle in contact smokes itself (the sim
            // refuses it without the commander, so this costs nothing to try).
            if obs.faction == Some(Faction::Wehrmacht)
                && sq.role.is_vehicle()
                && !sq.role.is_team_weapon()
                && sq.hp_ratio < 0.5
                && nearest_enemy(obs, sq.x, sq.z, 45.0, 16, None).is_some()
                && self.ability_ready(sq.id, ABILITY_VEHICLE_SMOKE, tick)
            {
                cmds.push(SimCommand::PopVehicleSmoke { squad_id: sq.id });
                self.mark_ability(sq.id, ABILITY_VEHICLE_SMOKE, tick);
                continue;
            }
            if !matches!(
                sq.role,
                SquadRole::LineInfantry | SquadRole::Pioneer | SquadRole::EliteInfantry
            ) {
                continue;
            }
            // AT snare on any vehicle diving the squad (RPG-43 / Panzerfaust).
            if self.skill.uses_snares
                && sq.can_snare
                && mun >= AI_SNARE_MUN
                && let Some(veh) = snare_target(obs, sq.x, sq.z)
                && self.ability_ready(sq.id, ABILITY_AT_GRENADE, tick)
            {
                cmds.push(SimCommand::ThrowAtGrenade {
                    squad_id: sq.id,
                    x: veh.x,
                    z: veh.z,
                });
                self.mark_ability(sq.id, ABILITY_AT_GRENADE, tick);
                mun -= AI_SNARE_MUN;
                continue;
            }
            let pinned_friend = obs.own_squads.iter().find(|other| {
                other.suppression >= 0.70 && dist_sq(other.x, other.z, sq.x, sq.z) <= 30.0 * 30.0
            });
            // Smoke the gap to an HMG or a garrisoned house that has a friend pinned.
            if let Some(mg) = suppressor_near(obs, sq.x, sq.z, 25.0, 24)
                && self.skill.smoke_flanks
                && pinned_friend.is_some()
                && mun >= 15.0
                && self.ability_ready(sq.id, ABILITY_SMOKE, tick)
            {
                let sx = (mg.x + sq.x) * 0.5;
                let sz = (mg.z + sq.z) * 0.5;
                cmds.push(SimCommand::ThrowSmoke {
                    squad_id: sq.id,
                    x: sx,
                    z: sz,
                });
                self.mark_ability(sq.id, ABILITY_SMOKE, tick);
                mun -= 15.0;
            }
            // BUG-555 (M85): only what the squad can reach from where it stands.
            if let Some(throw) = obs.m85.throws.iter().find(|t| t.squad == sq.id)
                && mun >= throw.munitions + keep
                && self.ability_ready(sq.id, ABILITY_GRENADE, tick)
                && !self.m86.raiding(sq.id)
                && let lead = self.lead_throw(obs, sq, throw)
                && let Some(target) = lead.or_else(|| grenade_target(self, obs, sq, throw))
            {
                if lead.is_some() {
                    self.m86.count(crate::ai_ladder::Rule::LeadThrow);
                }
                cmds.push(SimCommand::ThrowGrenade {
                    squad_id: sq.id,
                    x: target.0,
                    z: target.1,
                });
                self.mark_ability(sq.id, ABILITY_GRENADE, tick);
                mun -= throw.munitions;
            }
            if sq.role == SquadRole::LineInfantry
                && sq.suppression >= 0.25
                && sq.suppression < 0.70
                && mun >= 15.0 + keep
                && self.ability_ready(sq.id, ABILITY_OORAH, tick)
            {
                cmds.push(SimCommand::ActivateOorah { squad_id: sq.id });
                self.mark_ability(sq.id, ABILITY_OORAH, tick);
                mun -= 15.0;
            }
        }
    }

    /// One tech step per decision along the army's retail tech path ([`tech_path`]): place
    /// the next tier building, or research the HQ tech that unlocks it (Wehrmacht Battle
    /// Phases, US Forces Grenade Package and Weapon Racks, British command posts).
    fn queue_structure(&mut self, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
        let has = |kind: BuildingKind| obs.built_structures.contains(&kind);
        let pending = |kind: BuildingKind| {
            obs.build_sites.iter().any(|s| s.kind == kind)
                || obs.sws_in_transit.iter().any(|(_, k)| *k == kind)
        };
        let faction = self.obs_faction(obs);
        let late_ok = obs.own_squads.len() >= 2;
        // Level 10+: the first vehicle comes before the next tier (the Wehrmacht AI went on to
        // Battle Phase 3 with the StuG's fuel and fielded no armor all game).
        if self.skill.counter_picks && armor_awaited(obs) {
            return;
        }
        let path = if self.skill.counter_picks {
            self.m85.tech_path(faction)
        } else {
            tech_path(faction)
        };
        for step in path {
            match step {
                TechStep::Build(kind) => {
                    if has(kind) {
                        continue;
                    }
                    if pending(kind) {
                        return;
                    }
                    if matches!(kind, BuildingKind::MotorPool | BuildingKind::TankDepot) && !late_ok
                    {
                        return;
                    }
                    if faction == Faction::British {
                        // British tech is researched at the HQ, never placed by engineers.
                        if let Some(cmd) = british_post_research(obs, kind) {
                            cmds.push(cmd);
                        }
                        return;
                    }
                    if faction == Faction::UsForces {
                        // US Forces posts are activated at the HQ, never placed by engineers.
                        if let Some(cmd) = usf_post_research(obs, kind) {
                            cmds.push(cmd);
                        }
                        return;
                    }
                    // BUG-553 (M85): with nobody left to build it, the engineers come first.
                    if !obs.own_squads.iter().any(|s| s.role == SquadRole::Pioneer) {
                        return;
                    }
                    // One sWS truck at a time.
                    if !obs.sws_in_transit.is_empty() {
                        return;
                    }
                    let (mp, fuel) = base_building_price(faction, kind);
                    if obs.resources.manpower >= mp
                        && obs.resources.fuel >= fuel
                        && let Some((x, z)) = self
                            .m86
                            .truck_site(obs, kind, &self.failed_sites)
                            .or_else(|| structure_site_avoiding(obs, kind, &self.failed_sites))
                    {
                        cmds.push(SimCommand::BuildStructure { kind, x, z });
                    }
                    return;
                }
                TechStep::Research(tech) => {
                    if obs.faction_techs.contains(&tech) {
                        continue;
                    }
                    if !obs.faction_techs_researching.is_empty() {
                        return;
                    }
                    let (mp, mun, fuel) = tech.cost();
                    // Keep a little manpower back for reinforcements.
                    if can_afford(obs, mp + 40.0, mun, fuel) {
                        cmds.push(SimCommand::ResearchFactionTech { tech });
                    }
                    return;
                }
            }
        }
    }

    /// One base-building research ([`BuildingTech`]) per decision, by the army's priority
    /// ([`base_tech_priority`]), when the sim offers it and a manpower reserve stays back.
    /// Battle Phases, US Forces HQ techs and British command posts stay on the tech path.
    fn base_tech_research(&self, obs: &PlayerObservation) -> Option<SimCommand> {
        if !obs.building_techs_researching.is_empty() {
            return None;
        }
        let faction = self.obs_faction(obs);
        let tech = base_tech_priority(faction, self.aggression)
            .into_iter()
            .find(|t| obs.building_techs_available.contains(t) && self.elite_side_tech_ok(*t))?;
        let (mp, mun, fuel) = tech.cost();
        self.keeps_goal(obs, mp + 120.0, mun, fuel + 10.0)
            .then_some(SimCommand::ResearchBuildingTech { tech })
    }

    /// The observing army: from the observation, else the controller's label, else Soviet.
    fn obs_faction(&self, obs: &PlayerObservation) -> Faction {
        obs.faction
            .or_else(|| self.faction_hint())
            .unwrap_or(Faction::Soviet)
    }

    fn assign_engineers(
        &self,
        obs: &PlayerObservation,
        order: &[usize],
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let mut engineers: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&idx| {
                let s = &obs.own_squads[idx];
                s.idle
                    && !s.retreating
                    && s.role == SquadRole::Pioneer
                    && s.hp_ratio > 0.45
                    && !reserved.contains(&s.id)
            })
            .collect();
        // Engineers on a plain move or capture (not building, repairing or fighting) can be
        // pulled off it for a stalled site or a burning vehicle.
        let mut free: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&idx| {
                let s = &obs.own_squads[idx];
                !s.idle
                    && !s.retreating
                    && !s.garrisoned
                    && !s.in_combat
                    && s.role == SquadRole::Pioneer
                    && s.hp_ratio > 0.45
                    && matches!(s.order, crate::OrderKind::None)
                    && !reserved.contains(&s.id)
            })
            .collect();

        let mut tanks: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&idx| {
                let s = &obs.own_squads[idx];
                s.role.is_vehicle() && !s.retreating && s.hp_ratio < 0.95
            })
            .collect();
        tanks.sort_by(|&a, &b| {
            obs.own_squads[a]
                .hp_ratio
                .total_cmp(&obs.own_squads[b].hp_ratio)
                .then(obs.own_squads[a].id.cmp(&obs.own_squads[b].id))
        });

        // Critical tanks get the welder before a half-built structure does.
        if !self.skill.repairs_vehicles {
            tanks.clear();
        }
        // v0.88.0: so does every vehicle that waits for him, and one a few hit points short of
        // standing another shot.
        let mend_first = self.m86.has(crate::ai_ladder::Rule::MendFirst);
        let urgent =
            |s: &crate::ObservedSquad| s.hp_ratio < 0.45 || mend_first && self.m85.mends(s.id);
        if tanks.iter().any(|&idx| urgent(&obs.own_squads[idx])) {
            repair_pass(obs, &mut engineers, &tanks, cmds, reserved, &urgent);
            repair_pass(obs, &mut free, &tanks, cmds, reserved, &urgent);
        }
        if !tanks.is_empty() && self.m86.has(crate::ai_ladder::Rule::TouchRepair) {
            for pool in [&mut engineers, &mut free] {
                self.touch_repair(obs, pool, &tanks, cmds, reserved);
            }
        }

        // A site nobody works (its builder died or wandered off) gets a free engineer, so a
        // half-built structure is never left standing.
        let worked = |id: u32| {
            obs.own_squads
                .iter()
                .any(|s| s.order == crate::OrderKind::ConstructBuilding(id) && !s.retreating)
        };
        for site in obs.build_sites.iter().filter(|site| !worked(site.id)) {
            if !engineers.is_empty() {
                continue;
            }
            let Some(i) = nearest_of(obs, &free, site.x, site.z) else {
                break;
            };
            let idx = free.remove(i);
            let eng = &obs.own_squads[idx];
            reserved.push(eng.id);
            cmds.push(SimCommand::ConstructBuilding {
                squad_id: eng.id,
                building_id: site.id,
            });
        }
        let defense_worked = |id: u32| {
            obs.own_squads
                .iter()
                .any(|s| s.order == crate::OrderKind::ConstructDefense(id) && !s.retreating)
        };
        for site in obs.defense_sites.iter().filter(|d| !defense_worked(d.id)) {
            let pool = if engineers.is_empty() {
                &mut free
            } else {
                &mut engineers
            };
            let Some(i) = nearest_of(obs, pool, site.x, site.z) else {
                continue;
            };
            let idx = pool.remove(i);
            let eng = &obs.own_squads[idx];
            reserved.push(eng.id);
            cmds.push(SimCommand::ConstructDefense {
                squad_id: eng.id,
                defense_id: site.id,
            });
        }
        // No engineer left at all and no manpower for one: take the refund on sites that
        // have barely started.
        let any_engineer = obs.own_squads.iter().any(|s| s.role == SquadRole::Pioneer);
        if !any_engineer && obs.resources.manpower < 200.0 {
            for site in obs
                .build_sites
                .iter()
                .filter(|b| b.progress < 0.05 && !worked(b.id))
            {
                cmds.push(SimCommand::CancelBuilding {
                    building_id: site.id,
                });
            }
        }

        for site in &obs.build_sites {
            if engineers.is_empty() {
                break;
            }
            let best = engineers
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let da = dist_sq(obs.own_squads[**a].x, obs.own_squads[**a].z, site.x, site.z);
                    let db = dist_sq(obs.own_squads[**b].x, obs.own_squads[**b].z, site.x, site.z);
                    da.total_cmp(&db)
                        .then(obs.own_squads[**a].id.cmp(&obs.own_squads[**b].id))
                })
                .map(|(i, _)| i);
            if let Some(i) = best {
                let idx = engineers.remove(i);
                let eng = &obs.own_squads[idx];
                reserved.push(eng.id);
                cmds.push(SimCommand::ConstructBuilding {
                    squad_id: eng.id,
                    building_id: site.id,
                });
            }
        }

        repair_pass(obs, &mut engineers, &tanks, cmds, reserved, &|_| true);
        if mend_first {
            let mended: Vec<usize> = tanks
                .iter()
                .copied()
                .filter(|&idx| self.m85.mends(obs.own_squads[idx].id))
                .collect();
            crate::ai_armor::second_welder(obs, &mut engineers, &mended, cmds, reserved);
        }

        for &idx in &tanks {
            let tank = &obs.own_squads[idx];
            let ordered = cmds.iter().any(|c| c.squad_id() == Some(tank.id));
            // BUG-194: a tank an earlier rule owns this think (the rank 16+ repair rule
            // orders it only every 2.5 s, so most thinks it carries no command) is left
            // to that rule. Backing it toward the HQ here while that rule drives it to
            // its engineer made it shuttle between the two for the rest of the match.
            if tank.hp_ratio >= 0.45
                || reserved.contains(&tank.id)
                || ordered
                || handled.contains(&tank.id)
            {
                continue;
            }
            let armor_near = enemy_is(obs, tank.x, tank.z, 48.0, 40, is_anti_tank);
            if !armor_near && dist_sq(tank.x, tank.z, obs.hq.0, obs.hq.1) > 24.0 * 24.0 {
                continue;
            }
            if dist_sq(tank.x, tank.z, obs.hq.0, obs.hq.1) <= 22.0 * 22.0 {
                reserved.push(tank.id);
                continue;
            }
            let (x, z) = fallback_toward_hq(tank.x, tank.z, obs.hq.0, obs.hq.1, 16.0);
            reserved.push(tank.id);
            cmds.push(self.fall_back(tank.id, x, z));
        }
    }

    fn command_tank(
        &self,
        sq: &crate::ObservedSquad,
        obs: &PlayerObservation,
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<SimCommand> {
        if sq.hp_ratio < AI_VEHICLE_REVERSE_HP && self.skill.repairs_vehicles {
            let armor_near = enemy_is(obs, sq.x, sq.z, 48.0, 40, is_anti_tank);
            if armor_near || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 36.0 * 36.0 {
                if dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 22.0 * 22.0 {
                    return None;
                }
                let (x, z) = fallback_toward_hq(sq.x, sq.z, obs.hq.0, obs.hq.1, 16.0);
                return Some(self.fall_back(sq.id, x, z));
            }
        }
        let enemy = lane_enemy(obs, &self.lanes, sq.x, sq.z);
        if let Some(enemy) = enemy {
            if !self.skill.seeks_cover {
                // Below level 5 a tank just drives at the enemy.
                return Some(SimCommand::AttackMove {
                    squad_id: sq.id,
                    x: enemy.x,
                    z: enemy.z,
                });
            }
            let want = tank_range(enemy.role);
            // It has a good shot from here, and its gun is no good on the move.
            let far_enough = dist_sq(sq.x, sq.z, enemy.x, enemy.z) >= (want - 7.0).powi(2);
            if far_enough && self.halts_to_fire(obs, sq.id, enemy.squad_id, enemy.role) {
                taken.push((sq.x, sq.z));
                return None;
            }
            let (x, z) = standoff_point(sq, enemy.x, enemy.z, want, taken);
            let (x, z) = self.abreast(obs, sq, (x, z), Some((enemy.x, enemy.z)));
            taken.push((x, z));
            // Level 15+: backing off to the standoff ring is done in reverse, so the front
            // armor never turns away from the gun it is backing away from.
            let backing =
                dist_sq(x, z, enemy.x, enemy.z) > dist_sq(sq.x, sq.z, enemy.x, enemy.z) + 4.0;
            if self.skill.strict_front_armor && backing && is_anti_tank(enemy.role) {
                return Some(SimCommand::ReverseMove {
                    squad_id: sq.id,
                    x,
                    z,
                });
            }
            return Some(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: Some((enemy.x - x).patan2(enemy.z - z)),
            });
        }
        if let Some(pt) = best_point(
            obs,
            sq.x,
            sq.z,
            self.aggression,
            self.directive.priority_point_id,
            &[],
            &self.lanes,
            true,
        ) {
            // Tanks heading for the same flag hold their own spots around it.
            let (x, z) = crate::fan_out_slot(pt.x, pt.z, sq.id, 8.0);
            taken.push((x, z));
            if self.skill.strict_front_armor
                && crate::ai_attack_move::contact_on_route(obs, sq.x, sq.z, x, z)
            {
                return Some(SimCommand::AttackMove {
                    squad_id: sq.id,
                    x,
                    z,
                });
            }
            return Some(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: None,
            });
        }
        None
    }

    fn command_mg(
        &mut self,
        sq: &crate::ObservedSquad,
        obs: &PlayerObservation,
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<SimCommand> {
        let pt = best_mg_point(
            obs,
            sq.x,
            sq.z,
            self.directive.priority_point_id,
            &self.lanes,
        )?;
        let (ax, az) = approach_dir(obs, pt.x, pt.z);
        self.m86.note_post(sq, pt);
        // BUG-454 (M79): indirect fire holds well behind the point it covers, MGs 12 m.
        let indirect = matches!(sq.role, SquadRole::Mortar | SquadRole::RocketArtillery);
        let (behind, gap) = (self.m86.gun_depth(obs, sq))
            .unwrap_or((INDIRECT_STANDOFF_M, INDIRECT_MIN_ENEMY_GAP_M));
        let back = if indirect { behind } else { 12.0 };
        let (anchor_x, anchor_z) = if indirect {
            indirect_anchor(obs, pt.x - ax * back, pt.z - az * back, gap)
        } else {
            (pt.x - ax * back, pt.z - az * back)
        };
        let (x, z) = self
            .best_cover(
                anchor_x,
                anchor_z,
                14.0,
                Some((pt.x + ax * 20.0, pt.z + az * 20.0)),
                Some((16.0, 40.0)),
                taken,
            )
            .map(|(x, z, _)| (x, z))
            .unwrap_or((anchor_x, anchor_z));
        let (x, z) = if taken
            .iter()
            .any(|&(tx, tz)| dist_sq(tx, tz, x, z) < 4.5 * 4.5)
        {
            (x + az * 4.0, z - ax * 4.0)
        } else {
            (x, z)
        };
        taken.push((x, z));
        let face = ax.patan2(az);
        Some(move_facing(sq, x, z, face))
    }

    #[allow(clippy::too_many_arguments)]
    fn command_infantry(
        &self,
        sq: &crate::ObservedSquad,
        obs: &PlayerObservation,
        mg_contact: Option<MgPin>,
        flanker: Option<u32>,
        covered: &[u32],
        taken: &mut Vec<(f32, f32)>,
        claimed: &mut Vec<u32>,
    ) -> Vec<SimCommand> {
        if flanker == Some(sq.id)
            && let Some(pin) = mg_contact
        {
            // Level 10+: flank from outside the MG's remembered firing arc, along the
            // safest route; below, the plain side step.
            let mark = self
                .skill
                .avoids_mg_arcs
                .then(|| {
                    self.influence.nearest_threat(
                        pin.mx,
                        pin.mz,
                        6.0,
                        &[ThreatKind::MachineGun, ThreatKind::Garrison],
                    )
                })
                .flatten();
            let (x, z) = match mark {
                Some(t) => self.influence.flank_spot(t, sq.x, sq.z, 16.0),
                None => flank_point(pin.mx, pin.mz, pin.ax, pin.az, sq.x, sq.z),
            };
            taken.push((x, z));
            let attack = SimCommand::AttackMove {
                squad_id: sq.id,
                x,
                z,
            };
            return self.routed(sq, x, z, attack);
        }

        if let Some(enemy) = focus_enemy(obs, sq.x, sq.z, TargetBias::Infantry, 40) {
            let dist = dist_sq(sq.x, sq.z, enemy.x, enemy.z).sqrt();
            if dist <= 38.0 {
                if !self.skill.seeks_cover {
                    // Below level 5: straight at them, no cover.
                    return vec![SimCommand::AttackMove {
                        squad_id: sq.id,
                        x: enemy.x,
                        z: enemy.z,
                    }];
                }
                return self
                    .fight_in_cover(sq, enemy.x, enemy.z, taken)
                    .into_iter()
                    .collect();
            }
        }

        // BUG-458 (M80): a squad taking a point has its errand. It stands there idle (a plain
        // move into cover brought it), and used to be sent on to the next flag half-way.
        if let Some(&(_, point)) = crate::ai_capture_discipline::holders(obs).iter().find(|h| h.0 == sq.id) {
            claimed.push(point);
            return Vec::new();
        }

        // M75 (BUG-402): retaking or holding the team's own supply line comes first.
        let priority = self
            .own_cutoff
            .or(self.directive.priority_point_id)
            .or(self.cutoff_focus);
        // Rank 17+: the first squads race for the victory points nobody holds yet.
        let race = self.elite_tuning().map_or(0.0, |t| t.race_for(sq.id));
        let wishes = Wishes {
            claimed,
            covered,
            priority,
            race,
        };
        let pick = self.m85.objective(obs, sq, wishes, &self.lanes);
        if let Some(pt) = pick {
            claimed.push(pt.id);
            // BUG-528 (M85): the cover by a flag may have its places on the far side, out of
            // the circle. The squad stood there, nobody took the point, and the same walk was
            // ordered again every think. A squad that is there and takes nothing goes onto
            // the flag itself.
            if !(pt.owner_team == Some(obs.team) && pt.capture_progress >= 0.999)
                && dist_sq(sq.x, sq.z, pt.x, pt.z) <= 14.0 * 14.0
                && !obs.m80.capturing.iter().any(|c| c.squad == sq.id)
            {
                return vec![SimCommand::Capture {
                    squad_id: sq.id,
                    point_id: pt.id,
                }];
            }
            // Cover already picked by another squad this tick is off the table, so several
            // squads sent at one flag spread over its cover instead of stacking on one spot.
            if self.skill.seeks_cover
                && let Some((cx, cz, _)) = self.best_cover(pt.x, pt.z, 8.5, None, None, taken)
            {
                let face = (pt.x - cx).patan2(pt.z - cz);
                taken.push((cx, cz));
                // Milestone 57 (BUG-133): level 15+ attack-moves to cover by a contested
                // flag, so it stops and fights what it meets on the way.
                if self.skill.strict_front_armor
                    && crate::ai_attack_move::contact_on_route(obs, sq.x, sq.z, cx, cz)
                {
                    return vec![SimCommand::AttackMove {
                        squad_id: sq.id,
                        x: cx,
                        z: cz,
                    }];
                }
                let go = SimCommand::Move {
                    squad_id: sq.id,
                    x: cx,
                    z: cz,
                    facing: Some(face),
                };
                return self.routed(sq, cx, cz, go);
            }
            taken.push(crate::fan_out_slot(
                pt.x,
                pt.z,
                sq.id,
                crate::CAPTURE_FAN_RADIUS_M,
            ));
            let cap = SimCommand::Capture {
                squad_id: sq.id,
                point_id: pt.id,
            };
            // Milestone 57 (BUG-133): level 15+ never walks past a seen enemy on its way:
            // it attack-moves to the flag (halting to fight what it meets) and captures once
            // there.
            if self.skill.strict_front_armor
                && crate::ai_attack_move::contact_on_route(obs, sq.x, sq.z, pt.x, pt.z)
            {
                return vec![
                    SimCommand::AttackMove {
                        squad_id: sq.id,
                        x: pt.x,
                        z: pt.z,
                    },
                    SimCommand::Queued(Box::new(cap)),
                ];
            }
            return self.routed(sq, pt.x, pt.z, cap);
        }
        Vec::new()
    }

    /// `order` for `sq` heading to `(x, z)`, preceded (level 10+) by a move to a waypoint
    /// around remembered MG arcs when the straight walk crosses one; the order itself runs
    /// shift-queued after the waypoint.
    fn routed(
        &self,
        sq: &crate::ObservedSquad,
        x: f32,
        z: f32,
        order: SimCommand,
    ) -> Vec<SimCommand> {
        if self.skill.avoids_mg_arcs
            && let Some((wx, wz)) = self.influence.safe_waypoint(sq.x, sq.z, x, z, false)
            && dist_sq(sq.x, sq.z, wx, wz) > crate::ai_route_memory::ROUND_DONE_M.powi(2)
            && !self.m85.gone_round(sq.id, (wx, wz), (x, z))
        {
            return vec![
                SimCommand::Move {
                    squad_id: sq.id,
                    x: wx,
                    z: wz,
                    facing: None,
                },
                SimCommand::Queued(Box::new(order)),
            ];
        }
        vec![order]
    }

    /// Move into green or yellow cover that stays inside rifle range. Never hold open ground
    /// when a better cell is within 14 m.
    pub(crate) fn fight_in_cover(
        &self,
        sq: &crate::ObservedSquad,
        ex: f32,
        ez: f32,
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<SimCommand> {
        let dist = dist_sq(sq.x, sq.z, ex, ez).sqrt().max(0.1);
        let (ox, oz) = if dist > 34.0 {
            let dx = sq.x - ex;
            let dz = sq.z - ez;
            (ex + dx / dist * 24.0, ez + dz / dist * 24.0)
        } else {
            (sq.x, sq.z)
        };
        let sweet = Some((18.0, 32.0));
        let picked = self
            .best_cover(ox, oz, 14.0, Some((ex, ez)), sweet, taken)
            .or_else(|| self.best_cover(sq.x, sq.z, 14.0, Some((ex, ez)), None, taken));
        let face = (ex - sq.x).patan2(ez - sq.z);
        if let Some((x, z, level)) = picked {
            let better = match sq.cover {
                CoverLevel::Heavy => dist < 12.0 || dist > 35.0,
                CoverLevel::Light => level >= 2 || dist < 12.0 || dist > 35.0,
                CoverLevel::Open => true,
            };
            if better && dist_sq(sq.x, sq.z, x, z) > 3.5 * 3.5 {
                taken.push((x, z));
                return Some(SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: Some((ex - x).patan2(ez - z)),
                });
            }
        } else if sq.cover == CoverLevel::Open && (dist < 16.0 || dist > 34.0) {
            let (x, z) = standoff_point(sq, ex, ez, 24.0, taken);
            taken.push((x, z));
            return Some(SimCommand::AttackMove {
                squad_id: sq.id,
                x,
                z,
            });
        }
        // Milestone 52 (BUG-077): a squad already holding cover, or already shooting, keeps
        // its seats. Re-ordering it onto its own spot with a facing every think re-solved its
        // formation each time, so its men rubberbanded between seats mid-fight; the sim
        // turns idle infantry onto their target on its own.
        if sq.idle && (sq.cover != CoverLevel::Open || sq.in_combat) {
            return None;
        }
        Some(SimCommand::Move {
            squad_id: sq.id,
            x: sq.x,
            z: sq.z,
            facing: Some(face),
        })
    }

    /// [`crate::ai_ladder::Rule::CounterCommander`]: what the commanders of the enemy call for.
    /// Returns the order for an anti-aircraft vehicle when one is due and paid for.
    fn prepare_for_rivals(
        &mut self,
        obs: &PlayerObservation,
        army: Faction,
        plan: &mut ProductionPlan,
    ) -> Option<SimCommand> {
        const RULE: crate::ai_ladder::Rule = crate::ai_ladder::Rule::CounterCommander;
        if !self.m86.has(RULE) || !self.skill.counter_picks {
            return None;
        }
        let line = count_with_queue(obs, SquadRole::LineInfantry);
        if line >= 3
            && count_with_queue(obs, SquadRole::MachineGun) < 2
            && crate::ai_counter::second_gun(obs)
        {
            plan.matchup.push((SquadRole::MachineGun, false));
        }
        if crate::ai_counter::heavies_ahead(obs)
            && let Some(needs) = plan.counters.as_mut()
        {
            needs.heavy_armor = needs.heavy_armor.max(1);
        }
        let unit = crate::ai_counter::flak(obs, army).filter(|_| line >= 3 && !plan.hold_mp)?;
        let (mp, mun, fuel) = unit.cost(obs);
        let r = &obs.resources;
        let pays = r.manpower >= mp + 20.0 && r.munitions >= mun && r.fuel >= fuel;
        (pays && pop_ok(obs, unit.role())).then(|| {
            self.m86.count(RULE);
            unit.command()
        })
    }

    /// BUG-719: munitions to keep for Anti-Tank Overwatch: the commander has the card, it is
    /// earned and recharged, and enemy armour was seen. Two hundred munitions never came
    /// together while mines, grenades and shells took them thirty at a time.
    fn overwatch_price(&mut self, obs: &PlayerObservation) -> f32 {
        const RULE: crate::ai_ladder::Rule = crate::ai_ladder::Rule::OverwatchFirst;
        if !self.m86.has(RULE) || self.intel.needs().armor() < 1 {
            return 0.0;
        }
        let Some(row) = (obs.active_retail_commander)
            .and_then(crate::RetailCommander::by_server_id)
        else {
            return 0.0;
        };
        let cards = row.doctrine();
        let Some((slot, card)) = (cards.iter().enumerate())
            .find(|(_, a)| a.key() == "anti_tank_overwatch" && obs.command_points >= a.cp)
        else {
            return 0.0;
        };
        let last = self.doctrine_tries.get(slot).copied().unwrap_or(0);
        let since = obs.tick.saturating_sub(last) as f32 / crate::SIM_TICK_HZ as f32;
        if last > 0 && since < card.recharge * 0.6 {
            return 0.0;
        }
        self.m86.count(RULE);
        card.mun
    }

    fn issue_commander(&mut self, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
        // Milestone 53 (BUG-083): an army the AI took over picks no commander before the
        // takeover has run 300 s; with none locked in there is nothing else to do here.
        if obs.commander_pick_locked && obs.active_retail_commander.is_none() {
            return;
        }
        if let Some(server_id) = self.archetype.as_ref().and_then(|a| a.commander) {
            self.issue_retail_commander(server_id, obs, cmds);
            return;
        }
        if self.m86.waits_for_rivals(obs) {
            return;
        }
        // Rank 16+ picks the commander that fits its strategy: none before it has one.
        if self.elite.is_some()
            && self.strategy().is_none()
            && obs.active_retail_commander.is_none()
        {
            return;
        }
        // Milestone 29: every AI locks in one of its army's retail commanders (the one with
        // the most call-ins and strikes) and spends command points through its doctrine.
        // Before, an AI whose label named no army (the headless `AI-0`) never picked one.
        let faction = obs.faction.or_else(|| self.faction_hint());
        // BUG-631: the sim takes none but the three the army brought.
        let brought = &obs.m85.m86.loadout;
        let may = |id: &u32| brought.is_empty() || brought.contains(id);
        let pick = obs.active_retail_commander.or_else(|| {
            let f = faction?;
            self.m86
                .pick_commander(obs, f)
                .or_else(|| self.elite_commander(f))
                .filter(may)
                .or_else(|| pick_retail_commander(f).filter(may))
                .or_else(|| brought.first().copied())
        });
        if let Some(server_id) = pick {
            self.issue_retail_commander(server_id, obs, cmds);
            return;
        }
        let Some(faction) = faction else {
            return;
        };
        let doctrine = doctrine_for(faction);
        if !self.commander_selected {
            cmds.push(SimCommand::SelectCommander {
                commander: doctrine.commander,
            });
            self.commander_selected = true;
        }
        let (tx, tz) = strike_xy(obs);
        let tick = obs.tick;
        let gap = u64::from(crate::SIM_TICK_HZ);
        let line = count_role(obs, SquadRole::LineInfantry);
        let tanks = count_role(obs, SquadRole::LightTank);
        if line >= 2
            && tick.saturating_sub(self.last_elite_try) >= gap * 75
            && self.keeps_goal(
                obs,
                doctrine.elite_mp + 80.0,
                doctrine.elite_mun,
                doctrine.elite_fuel,
            )
        {
            cmds.push(SimCommand::UseCommanderAbility {
                ability: doctrine.elite,
                x: tx,
                z: tz,
            });
            self.last_elite_try = tick;
        }
        let enemies = obs.enemies.iter().any(|e| e.ticks_since_seen <= 40);
        if enemies
            && tick.saturating_sub(self.last_strike_try) >= gap * 50
            && obs.resources.manpower >= doctrine.strike_mp
            && obs.resources.munitions >= doctrine.strike_mun + 10.0
            && obs.resources.fuel >= doctrine.strike_fuel
        {
            cmds.push(SimCommand::UseCommanderAbility {
                ability: doctrine.strike,
                x: tx,
                z: tz,
            });
            self.last_strike_try = tick;
        }
        if tanks >= 1
            && tick.saturating_sub(self.last_heavy_try) >= gap * 40
            && self.keeps_goal(obs, doctrine.heavy_mp, 0.0, doctrine.heavy_fuel)
        {
            cmds.push(SimCommand::UseCommanderAbility {
                ability: doctrine.heavy,
                x: obs.hq.0,
                z: obs.hq.1,
            });
            self.last_heavy_try = tick;
        }
    }
}

impl TacticalAiController {
    /// The replay player's own commander: lock it in, then use its five doctrine slots by
    /// kind. Call-ins come home to the HQ when manpower allows, strikes and recon go where
    /// enemies were last seen, timed buffs fire in a fight, and upgrades are bought.
    fn issue_retail_commander(
        &mut self,
        server_id: u32,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
    ) {
        use crate::doctrine::{DoctrineEffect, DoctrineKind as K};
        let Some(row) = crate::RetailCommander::by_server_id(server_id) else {
            return;
        };
        let gap = u64::from(crate::SIM_TICK_HZ);
        let tick = obs.tick;
        // BUG-631: one that was refused is asked for again; an army used to play on without.
        let refused = obs.active_retail_commander.is_none()
            && tick.saturating_sub(self.commander_asked) >= gap * 10;
        if !self.commander_selected || refused {
            cmds.push(SimCommand::SelectRetailCommander { server_id });
            self.commander_selected = true;
            self.commander_asked = tick;
            return;
        }
        let enemies = obs.enemies.iter().any(|e| e.ticks_since_seen <= 40);
        let front = strike_xy(obs);
        let r = &obs.resources;
        // BUG-536 (M85): shells take seconds to fall, so they go on enemies that stand; smoke
        // goes on the gun that pins a squad, never on the enemies one's own men shoot at; a
        // rousing order is given in a fight; and weapons come before all of them.
        let keep = self.m85.saving();
        let worst = pinning_mg(obs).filter(|p| {
            obs.own_squads
                .iter()
                .any(|s| s.id == p.anchor && s.suppression >= 0.5)
        });
        let strike = self
            .m85
            .still_target(obs, 12.0)
            .filter(|s| s.2 >= STRIKE_WORTH)
            .map(|s| (s.0, s.1));
        let men = self
            .m85
            .still_infantry(obs, 12.0)
            .filter(|s| s.2 >= STRIKE_WORTH)
            .map(|s| (s.0, s.1));
        let fighting = obs
            .own_squads
            .iter()
            .filter(|s| s.in_combat && !s.retreating);
        let fighting = fighting.count();
        // Call-ins and emplacements wait until the tech step (or tank) being saved for
        // stays affordable after them; strikes spend munitions, which tech never needs.
        let goal = if self.skill.counter_picks {
            self.forecast_goal(obs)
        } else {
            savings_goal(obs)
        };
        let smart = self.skill.counter_picks;
        let pays = |mp: f32, fuel: f32| {
            if smart {
                // Level 10+: only the resources the call-in spends must leave the goal whole.
                can_afford(obs, mp, 0.0, fuel)
                    && (mp <= 0.0 || r.manpower >= mp + goal.0)
                    && (fuel <= 0.0 || r.fuel >= fuel + goal.2)
            } else {
                can_afford(obs, mp + goal.0, goal.1, fuel + goal.2)
            }
        };
        // BUG-719: the second card spent what Anti-Tank Overwatch costs before it could be
        // played. With enemy armour about, the others leave its price in the bank.
        let watch = (row.doctrine().iter())
            .find(|a| a.key() == "anti_tank_overwatch")
            .filter(|_| self.m86.has(crate::ai_ladder::Rule::OverwatchFirst))
            .filter(|_| self.intel.needs().armor() >= 1)
            .map_or(0.0, |a| a.mun);
        self.m86.raids.price = (row.doctrine().iter())
            .filter(|a| a.play_kind() == K::CallIn && obs.command_points >= a.cp)
            .find(|a| self.m86.wants_raiders(obs, a.squads))
            .map(|a| a.mp);
        for (slot, ability) in row.doctrine().iter().enumerate() {
            if watch > 0.0
                && ability.mun > 0.0
                && ability.key() != "anti_tank_overwatch"
                && r.munitions < ability.mun + watch
            {
                self.m86.count(crate::ai_ladder::Rule::OverwatchFirst);
                continue;
            }
            // What these find are dots on the minimap: below its rule the AI reads none, and it
            // never acts on those of vehicles.
            let reads_dots = self.m86.has(crate::ai_ladder::Rule::MapContacts);
            if ability.key() == "tank_detection" || ability.key() == "spy_network" && !reads_dots {
                continue;
            }
            // BUG-278 (M69): a card that unlocks a base-building unit calls nothing in; the
            // AI queues the unit there, which the sim refuses until every gate is met.
            let units = crate::commander_row_units(ability);
            if self.m86.leaves_heavy(obs, ability.key()) {
                continue;
            }
            if !units.is_empty() {
                let unit = units[(tick / (gap * 30)) as usize % units.len()];
                let elefant = ability.key() == crate::ai_unorthodox::ELEFANT_CARD;
                // The fuel was kept for it: no other goal comes first.
                let kept = elefant
                    && self.m86.saves_for_heavy(obs)
                    && can_afford(obs, unit.manpower, 0.0, unit.fuel);
                if (kept || pays(unit.manpower + 120.0, unit.fuel))
                    && r.munitions >= unit.munitions
                    && tick.saturating_sub(self.doctrine_tries[slot]) >= gap * 30
                {
                    if kept {
                        self.m86.count(crate::ai_ladder::Rule::HeavyPick);
                    }
                    cmds.push(SimCommand::ProduceRetail {
                        sbps: unit.sbps.to_string(),
                    });
                    self.doctrine_tries[slot] = tick;
                }
                continue;
            }
            // Milestone 86: the Airborne Company dropped a machine gun every half minute, for
            // as long as it had the munitions, and had no riflemen left to stand before them.
            if self.m86.has(crate::ai_ladder::Rule::ReadyCards)
                && crate::ai_ladder::gun_too_many(obs, ability.squads)
            {
                continue;
            }
            let pays_now = pays(ability.mp, ability.fuel);
            let (wait_secs, aim, wanted) = match ability.play_kind() {
                K::Passive => (10, obs.hq, true),
                K::CallIn => {
                    let raiders = self.m86.wants_raiders(obs, ability.squads)
                        && can_afford(obs, ability.mp, ability.mun, ability.fuel);
                    (30, obs.hq, raiders || pays(ability.mp + 120.0, ability.fuel))
                }
                K::Buff if ability.effect() == DoctrineEffect::MarkTarget => (40, front, enemies),
                K::Buff => (
                    60,
                    obs.hq,
                    fighting >= 2 && r.munitions >= ability.mun + keep + 10.0,
                ),
                K::Airdrop | K::Emplacement | K::Trap => (90, obs.hq, pays_now),
                K::Strike | K::Overwatch if crate::ai_spending::only_smoke(ability) => (
                    30,
                    worst.map_or(front, |p| (p.mx, p.mz)),
                    worst.is_some() && r.munitions >= ability.mun,
                ),
                // v0.88.0: this one shoots at vehicles alone, and at those somebody sees.
                K::Overwatch
                    if ability.key() == "anti_tank_overwatch"
                        && self.m86.has(crate::ai_ladder::Rule::AtOverwatch) =>
                {
                    let spot = self.overwatch_spot(obs);
                    (
                        45,
                        spot.unwrap_or(front),
                        spot.is_some() && r.munitions >= ability.mun,
                    )
                }
                // PT-20: propaganda is for men on foot; a tank takes no notice of it.
                K::Strike if ability.key() == "fear_propaganda" => (
                    45,
                    men.unwrap_or(front),
                    men.is_some() && r.munitions >= ability.mun + keep + 10.0,
                ),
                K::Strike | K::Overwatch => (
                    45,
                    strike.unwrap_or(front),
                    strike.is_some() && r.munitions >= ability.mun + keep + 10.0,
                ),
                K::Recon => (
                    45,
                    self.overwatch_recon(obs).unwrap_or(front),
                    enemies && r.munitions >= ability.mun + 10.0,
                ),
            };
            // Milestone 72: two cards are aimed at something of the player's own.
            let (aim, wanted) = match ability.key() {
                "command_vehicle" => match obs.own_squads.iter().find(|s| s.role.is_vehicle()) {
                    Some(v) => ((v.x, v.z), wanted),
                    None => (aim, false),
                },
                "air_drop_resources" => {
                    let mine = obs.points.iter().find(|p| {
                        p.owner_team == Some(obs.team)
                            && matches!(p.kind, crate::PointKind::Fuel | crate::PointKind::Munition)
                    });
                    mine.map_or((aim, false), |p| ((p.x, p.z), wanted))
                }
                _ => (aim, wanted),
            };
            // Milestone 86: the card itself says when it can be played. One tried too early
            // used to wait half a minute for its next turn, ready or not.
            let ready = if self.m86.has(crate::ai_ladder::Rule::ReadyCards) {
                obs.m85
                    .m86
                    .slots
                    .iter()
                    .find(|s| usize::from(s.slot) == slot)
                    .map(|s| s.ready)
            } else {
                None
            };
            let since = tick.saturating_sub(self.doctrine_tries[slot]);
            let due = match ready {
                Some(ready) => ready && since >= gap * 4,
                None => since >= gap * wait_secs,
            };
            if wanted && due {
                if ready.is_some() {
                    self.m86.count(crate::ai_ladder::Rule::ReadyCards);
                }
                cmds.push(SimCommand::UseRetailCommanderAbility {
                    slot: slot as u8,
                    x: aim.0,
                    z: aim.1,
                });
                self.doctrine_tries[slot] = tick;
            }
        }
    }
}

impl TacticalAiController {
    /// Settle the last `BuildStructure`: it either became a build site, or the sim refused
    /// the spot (unreachable for the builders) and the AI never tries it again.
    /// Whether a wounded squad at the HQ should stay there. A squad short of models stays to
    /// reinforce. A full-strength squad stays only while its health is still rising (HQ
    /// medics, an ambulance, a medical bunker); retail HQs alone never heal, and the M29 soak
    /// caught British sections parked at a medic-less HQ for the rest of the match.
    fn hold_at_base(&mut self, sq: &crate::ObservedSquad, tick: u64) -> bool {
        const NO_HEAL_TICKS: u64 = crate::SIM_TICK_HZ as u64 * 8;
        if sq.models < sq.max_models {
            return true;
        }
        match self.base_heal_watch.iter_mut().find(|w| w.0 == sq.id) {
            None => {
                self.base_heal_watch.push((sq.id, sq.hp_ratio, tick));
                true
            }
            Some(w) => {
                if sq.hp_ratio > w.1 + 0.005 {
                    w.1 = sq.hp_ratio;
                    w.2 = tick;
                }
                tick.saturating_sub(w.2) < NO_HEAL_TICKS
            }
        }
    }

    fn resolve_site_probe(&mut self, obs: &PlayerObservation) {
        let Some((kind, x, z, tick)) = self.site_probe else {
            return;
        };
        let landed = obs.build_sites.iter().any(|s| s.kind == kind)
            || obs.built_structures.contains(&kind)
            || obs.sws_in_transit.iter().any(|(_, k)| *k == kind);
        if landed {
            self.site_probe = None;
        } else if obs.tick >= tick + 8 {
            self.site_probe = None;
            if self.failed_sites.len() < 64 {
                self.failed_sites.push((x, z));
            }
        }
    }

    fn note_site_probe(&mut self, obs: &PlayerObservation, cmds: &[SimCommand]) {
        if self.site_probe.is_some() {
            return;
        }
        if let Some(&SimCommand::BuildStructure { kind, x, z }) = cmds
            .iter()
            .find(|c| matches!(c, SimCommand::BuildStructure { .. }))
        {
            self.site_probe = Some((kind, x, z, obs.tick));
        }
    }

    /// A vehicle under [`AI_VEHICLE_REVERSE_HP`] that is taking fire (or has armor / AT in
    /// range) reverses toward the HQ, keeping its front armor to the threat.
    fn reverse_damaged_vehicle(
        &mut self,
        sq: &crate::ObservedSquad,
        obs: &PlayerObservation,
    ) -> Option<SimCommand> {
        if !sq.role.is_vehicle()
            || sq.hp_ratio >= AI_VEHICLE_REVERSE_HP
            || !self.skill.repairs_vehicles
        {
            return None;
        }
        // Milestone 57 (BUG-133): level 15+ backs a tank under 45% nose-first to its nearest
        // engineers (who come to meet it), under fire or not.
        if self.skill.strict_front_armor
            && let Some((x, z)) = crate::ai_attack_move::wounded_tank_retreat_spot(sq, obs)
        {
            if !self.ability_ready(sq.id, ABILITY_REVERSE, obs.tick) {
                return None;
            }
            self.mark_ability(sq.id, ABILITY_REVERSE, obs.tick);
            return Some(self.fall_back(sq.id, x, z));
        }
        let threat = sq.in_combat || enemy_is(obs, sq.x, sq.z, 48.0, 40, is_anti_tank);
        if !threat || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0 {
            return None;
        }
        // One reverse order per 20 s: a reverse that stalled (the sim halts it) must not be
        // re-issued every think, or the vehicle never takes any other order.
        if !self.ability_ready(sq.id, ABILITY_REVERSE, obs.tick) {
            return None;
        }
        let (x, z) = fallback_toward_hq(sq.x, sq.z, obs.hq.0, obs.hq.1, 22.0);
        self.mark_ability(sq.id, ABILITY_REVERSE, obs.tick);
        Some(self.fall_back(sq.id, x, z))
    }

    /// A vehicle pulling back: nose-first reverse from level 10, a plain turn-and-drive
    /// (rear armor to the enemy) below.
    fn fall_back(&self, squad_id: u32, x: f32, z: f32) -> SimCommand {
        if self.skill.reverse_kites {
            SimCommand::ReverseMove { squad_id, x, z }
        } else {
            SimCommand::Move {
                squad_id,
                x,
                z,
                facing: None,
            }
        }
    }

    /// Whether spending `(mp, mun, fuel)` on a side purchase (side research, call-ins,
    /// commander upgrades) keeps the savings goal whole. Level 10+ saves for its own goal
    /// ([`Self::forecast_goal`]: the first vehicle once armor is unlocked); lower levels for
    /// the next tech step ([`savings_goal`]).
    fn keeps_goal(&self, obs: &PlayerObservation, mp: f32, mun: f32, fuel: f32) -> bool {
        if !self.skill.counter_picks {
            let (gm, gu, gf) = savings_goal(obs);
            return can_afford(obs, mp + gm, mun + gu, fuel + gf);
        }
        // Level 10+: only the resources this purchase spends must leave the goal whole.
        let (gm, gu, gf) = self.forecast_goal(obs);
        let r = &obs.resources;
        can_afford(obs, mp, mun, fuel)
            && (mp <= 0.0 || r.manpower >= mp + gm)
            && (mun <= 0.0 || r.munitions >= mun + gu)
            && (fuel <= 0.0 || r.fuel >= fuel + gf)
    }

    /// Level 10+: the manpower to keep in the bank once the savings goal's fuel is (nearly)
    /// in and only its manpower is short: the next tier or the first tank comes out instead
    /// of melting into reinforcements and extra squads.
    fn mp_held_for_goal(&self, obs: &PlayerObservation) -> Option<f32> {
        if !self.skill.counter_picks {
            return None;
        }
        let (gm, _, gf) = self.forecast_goal(obs);
        (gm > 0.0
            && gf > 0.0
            && obs.resources.fuel >= gf * 0.85
            && obs.resources.manpower < gm + 20.0)
            .then_some(gm + 20.0)
    }

    /// One fuel or munitions cache at a time on a safe friendly strategic point, when the
    /// army floats manpower and has a squad that builds caches.
    fn issue_cache(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        reserved: &mut Vec<u32>,
    ) {
        let Some(faction) = obs.faction else {
            return;
        };
        let gap = u64::from(crate::SIM_TICK_HZ) * 20;
        if obs.tick < u64::from(crate::SIM_TICK_HZ) * AI_CACHE_AFTER_SECS
            || obs.tick.saturating_sub(self.last_cache_try) < gap
            || obs.caches_owned >= 3
            || !can_afford(
                obs,
                crate::RESOURCE_CACHE_COST_MP + AI_CACHE_MP_FLOAT,
                0.0,
                0.0,
            )
            || (self.skill.counter_picks
                && !self.keeps_goal(obs, crate::RESOURCE_CACHE_COST_MP, 0.0, 0.0))
            || obs.defense_sites.iter().any(|d| d.kind.is_resource_cache())
        {
            return;
        }
        let safe = obs
            .cache_spots
            .iter()
            .filter(|&&(_, x, z)| !enemy_is(obs, x, z, 45.0, 80, |_| true));
        let Some(&(_, x, z)) = safe.min_by(|a, b| {
            dist_sq(a.1, a.2, obs.hq.0, obs.hq.1)
                .total_cmp(&dist_sq(b.1, b.2, obs.hq.0, obs.hq.1))
                .then(a.0.cmp(&b.0))
        }) else {
            return;
        };
        let builder = obs
            .own_squads
            .iter()
            .filter(|s| {
                crate::FieldDefenseKind::builds_resource_caches(faction, s.role)
                    && !s.retreating
                    && !s.garrisoned
                    && !s.in_combat
                    && s.hp_ratio > 0.5
                    && !reserved.contains(&s.id)
                    && (s.idle || matches!(s.order, crate::OrderKind::None))
            })
            .min_by(|a, b| {
                dist_sq(a.x, a.z, x, z)
                    .total_cmp(&dist_sq(b.x, b.z, x, z))
                    .then(a.id.cmp(&b.id))
            });
        let Some(builder) = builder else {
            return;
        };
        let kind = if obs.resources.fuel < obs.resources.munitions {
            crate::FieldDefenseKind::FuelCache
        } else {
            crate::FieldDefenseKind::MunitionsCache
        };
        reserved.push(builder.id);
        self.last_cache_try = obs.tick;
        cmds.push(SimCommand::BuildFieldDefense {
            squad_id: builder.id,
            kind,
            x,
            z,
            yaw: 0.0,
        });
    }

    /// BUG-547 (M85): mortars, howitzers, rocket artillery and the ZiS-3 shell what
    /// [`crate::ai_objectives::AiM85::shell_target`] picks, the gun that pins a friend first; so do
    /// the British 25-pounders at the base.
    fn issue_barrages(
        &mut self,
        obs: &PlayerObservation,
        order: &[usize],
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let pinned = pinning_mg(obs).map(|p| (p.mx, p.mz));
        // Milestone 86: guns that fire in the same moment shell the same spot. Whoever steps
        // out of the first shells is hit by those of the second gun, and nobody waits there
        // for a third.
        let together = self.m86.has(crate::ai_ladder::Rule::TimeOnTarget);
        let mut fell: Vec<(f32, f32)> = Vec::new();
        for &idx in order {
            let sq = &obs.own_squads[idx];
            let Some(b) = obs.m85.batteries.iter().find(|b| b.squad == sq.id) else {
                continue;
            };
            if sq.retreating
                || handled.contains(&sq.id)
                || reserved.contains(&sq.id)
                || !self.ability_ready(sq.id, ABILITY_BARRAGE, obs.tick)
            {
                continue;
            }
            let rockets = sq.role == SquadRole::RocketArtillery;
            let paid = b.munitions > 0.0;
            if paid && obs.resources.munitions < b.munitions + self.m85.saving() + 30.0 {
                continue;
            }
            let min = b.min.max(12.0);
            let reach = |x: f32, z: f32| {
                let d2 = dist_sq(sq.x, sq.z, x, z);
                d2 <= b.range * b.range && d2 >= min * min
            };
            let spread = if rockets { 14.0 } else { 7.0 };
            let target = self.m85.shell_target(obs, &reach, spread, pinned);
            // v0.89.0: a shell is on its way to a crew: the barrage goes there with it.
            let double = self.m86.has(crate::ai_ladder::Rule::DoubleShell);
            let follow = Some(())
                .filter(|()| double)
                .and_then(|()| self.m86.follows_own_shell(obs, sq))
                .filter(|at| reach(at.0, at.1))
                .filter(|at| self.m85.worth_following(obs.tick, *at, target));
            let target = match follow {
                Some(at) => {
                    self.m86.count(crate::ai_ladder::Rule::DoubleShell);
                    Some((at.0, at.1, target.map_or(1.0, |t| t.2).max(1.0)))
                }
                None => target,
            };
            let Some((x, z, sum)) = target else {
                continue;
            };
            if sum < if paid { 1.9 } else { 1.0 } {
                continue;
            }
            if together && sum < 3.0 && self.m86.waits_for_partner(obs, sq, (x, z)) {
                continue;
            }
            if double && follow.is_none() && self.m86.waits_for_own_shell(obs, sq, (x, z)) {
                continue;
            }
            self.mark_ability(sq.id, ABILITY_BARRAGE, obs.tick);
            if together {
                fell.push((x, z));
            } else {
                self.m85.note_shelled(obs.tick, x, z);
            }
            reserved.push(sq.id);
            cmds.push(SimCommand::Barrage {
                squad_id: sq.id,
                x,
                z,
            });
        }
        if fell.len() > 1 {
            self.m86.count(crate::ai_ladder::Rule::TimeOnTarget);
        }
        for (x, z) in fell {
            self.m85.note_shelled(obs.tick, x, z);
        }
        cmds.extend(self.m85.base_barrage(obs));
    }
}

/// Milestone 45 tactics: front-armor kiting, fieldcraft, combined-arms pushes, APM.
impl TacticalAiController {
    /// Level 10+: garrison a house overlooking a held point, mine the approach to a held
    /// fuel or victory point, sandbag an open victory point. Level 15+: salvage visible
    /// wrecks with idle engineers and recrew abandoned team weapons nobody guards.
    /// Milestone 47 test hook: the fieldcraft orders (garrison, mines, sandbags and their
    /// wire) this AI gives for `obs` with every own squad free.
    #[cfg(test)]
    pub(crate) fn fieldcraft_orders_for_test(
        &mut self,
        obs: &PlayerObservation,
    ) -> Vec<SimCommand> {
        let order: Vec<usize> = (0..obs.own_squads.len()).collect();
        let mut cmds = Vec::new();
        let mut reserved = Vec::new();
        self.issue_fieldcraft(obs, &order, &mut cmds, &[], &mut reserved);
        cmds
    }

    fn issue_fieldcraft(
        &mut self,
        obs: &PlayerObservation,
        order: &[usize],
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let sec = u64::from(crate::SIM_TICK_HZ);
        let tick = obs.tick;
        let faction = self.obs_faction(obs);
        let free = |s: &crate::ObservedSquad, reserved: &[u32]| {
            s.idle
                && !s.retreating
                && !s.garrisoned
                && !s.in_combat
                && s.hp_ratio > 0.6
                && !handled.contains(&s.id)
                && !reserved.contains(&s.id)
        };
        let key_points: Vec<&crate::ObservedPoint> = obs
            .points
            .iter()
            .filter(|p| {
                p.owner_team == Some(obs.team)
                    && matches!(p.kind, PointKind::Victory | PointKind::Fuel)
            })
            .collect();
        // Garrison: one house per held key point, two houses in all (three from level 15).
        let cap = self
            .elite_field_caps()
            .map_or(if self.skill.full_influence { 3 } else { 2 }, |c| c.1);
        let cap = self.persona.map_or(cap, |p| p.field_cap(cap));
        let garrisoned = obs.own_squads.iter().filter(|s| s.garrisoned).count();
        if self.skill.garrisons
            && garrisoned < cap
            && tick.saturating_sub(self.last_garrison_try) >= sec * 20
        {
            'points: for pt in &key_points {
                let held = obs
                    .garrison_spots
                    .iter()
                    .any(|g| g.friendly && dist_sq(g.x, g.z, pt.x, pt.z) <= 32.0 * 32.0);
                if held {
                    continue;
                }
                let Some(house) = obs
                    .garrison_spots
                    .iter()
                    .filter(|g| {
                        !g.occupied
                            && g.squad_slots > 0
                            && !self.m86.sealed(g.building_id)
                            && dist_sq(g.x, g.z, pt.x, pt.z) <= 26.0 * 26.0
                    })
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, pt.x, pt.z)
                            .total_cmp(&dist_sq(b.x, b.z, pt.x, pt.z))
                            .then(a.building_id.cmp(&b.building_id))
                    })
                else {
                    continue;
                };
                // An MG first, else a line squad, already near the point.
                for role in [SquadRole::MachineGun, SquadRole::LineInfantry] {
                    let pick = order
                        .iter()
                        .map(|&i| &obs.own_squads[i])
                        .filter(|s| s.role == role && free(s, reserved))
                        .filter(|s| dist_sq(s.x, s.z, house.x, house.z) <= 45.0 * 45.0)
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, house.x, house.z)
                                .total_cmp(&dist_sq(b.x, b.z, house.x, house.z))
                                .then(a.id.cmp(&b.id))
                        });
                    if let Some(s) = pick {
                        cmds.push(SimCommand::Garrison {
                            squad_id: s.id,
                            building_id: house.building_id,
                        });
                        reserved.push(s.id);
                        self.last_garrison_try = tick;
                        break 'points;
                    }
                }
            }
        }

        if self.skill.fieldcraft && tick >= sec * 180 {
            // BUG-469 (M82): held cutoffs, then victory and fuel points, dug in facing the
            // enemy: the wall just inside the capture circle, wire outside it, and on a
            // cutoff a mine field and a tripwire flare further out. Before the road mines
            // so the builders string the point's wire first.
            let squads: Vec<&crate::ObservedSquad> =
                order.iter().map(|&i| &obs.own_squads[i]).collect();
            let mut m82 = std::mem::take(&mut self.m80.m82);
            crate::ai_fortify::fortify(
                &mut m82,
                obs,
                faction,
                &squads,
                |x, z| self.cover_cell(x, z) == 0,
                |s| free(s, &[]),
                reserved,
                cmds,
            );
            self.m80.m82 = m82;
            // BUG-304 (M71): mines on the roads the enemy uses, out of his sight.
            let cap = self.elite_field_caps().map_or(3, |c| c.0);
            let cap = self.persona.map_or(cap, |p| p.field_cap(cap));
            if let Some(cmd) = self.m71.lay(obs, &self.lanes, cap, |s| free(s, reserved)) {
                reserved.extend(cmd.squad_id());
                cmds.push(cmd);
            }
        }

        if self.skill.salvages && tick.saturating_sub(self.last_salvage_try) >= sec * 30 {
            // Recrew an unguarded abandoned gun, else salvage an unguarded wreck.
            // Not before a player could have seen it fall.
            let recrew = obs.abandoned_weapons.iter().find_map(|w| {
                if w.age_ticks < crate::combat::weapon_pickups::PICKUP_REACTION_TICKS {
                    return None;
                }
                if enemy_is(obs, w.x, w.z, 28.0, 24, |_| true) {
                    return None;
                }
                order
                    .iter()
                    .map(|&i| &obs.own_squads[i])
                    .filter(|s| {
                        matches!(s.role, SquadRole::LineInfantry | SquadRole::Pioneer)
                            && free(s, reserved)
                    })
                    .filter(|s| dist_sq(s.x, s.z, w.x, w.z) <= 50.0 * 50.0)
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, w.x, w.z)
                            .total_cmp(&dist_sq(b.x, b.z, w.x, w.z))
                            .then(a.id.cmp(&b.id))
                    })
                    .map(|s| (s.id, w.id))
            });
            if let Some((squad_id, drop_id)) = recrew {
                cmds.push(SimCommand::RecrewWeapon { squad_id, drop_id });
                reserved.push(squad_id);
                self.last_salvage_try = tick;
            } else {
                let salvage = obs.wrecks.iter().find_map(|w| {
                    if enemy_is(obs, w.x, w.z, 32.0, 24, |_| true) {
                        return None;
                    }
                    order
                        .iter()
                        .map(|&i| &obs.own_squads[i])
                        .filter(|s| s.role == SquadRole::Pioneer && free(s, reserved))
                        .filter(|s| dist_sq(s.x, s.z, w.x, w.z) <= 70.0 * 70.0)
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, w.x, w.z)
                                .total_cmp(&dist_sq(b.x, b.z, w.x, w.z))
                                .then(a.id.cmp(&b.id))
                        })
                        .map(|s| (s.id, w.id))
                });
                if let Some((squad_id, wreck_id)) = salvage {
                    cmds.push(SimCommand::SalvageWreck { squad_id, wreck_id });
                    reserved.push(squad_id);
                    self.last_salvage_try = tick;
                }
            }
        }
    }

    /// Level 15+: one combined-arms push at a time. Pick an enemy-held victory or fuel
    /// point (or the enemy cutoff), stage infantry, AT and armor together behind it out of
    /// remembered fire, then smoke the MG covering it and send everyone in at once. Members
    /// are reserved so the ordinary idle logic never trickles them in one by one.
    fn run_push(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let sec = u64::from(crate::SIM_TICK_HZ);
        let tick = obs.tick;
        // Keep the plan's members honest: alive, not retreating, not hurt.
        if let Some(plan) = self.push.as_mut() {
            plan.members.retain(|id| {
                obs.own_squads.iter().any(|s| {
                    s.id == *id && !s.retreating && s.hp_ratio > 0.3 && !handled.contains(&s.id)
                })
            });
        }
        let finished = self.push.as_ref().is_some_and(|plan| {
            let won = obs
                .points
                .iter()
                .any(|p| p.id == plan.point_id && p.owner_team == Some(obs.team))
                && !enemy_is(obs, plan.target.0, plan.target.1, 30.0, 16, |_| true);
            let dwindled = plan.members.len() < 2;
            let stale = plan.phase == PushPhase::Assault
                && tick.saturating_sub(plan.assault_started) > sec * 80;
            won || dwindled || stale
        });
        if finished {
            self.push = None;
            self.push_ready_at = tick + sec * 15;
        }
        if self.push.is_none() && tick >= self.push_ready_at && tick >= sec * 120 {
            self.push = self.plan_push(obs, handled, reserved);
            if self.push.is_none() {
                self.push_ready_at = tick + sec * 5;
            }
        }
        let Some(mut plan) = self.push.take() else {
            return;
        };
        reserved.extend(plan.members.iter().copied());
        let members: Vec<&crate::ObservedSquad> = obs
            .own_squads
            .iter()
            .filter(|s| plan.members.contains(&s.id))
            .collect();
        let (tx, tz) = plan.target;
        let (gx, gz) = plan.stage;
        if plan.phase == PushPhase::Staging {
            let gathered = members
                .iter()
                .filter(|s| dist_sq(s.x, s.z, gx, gz) <= 20.0 * 20.0)
                .count();
            // BUG-552 (M85): nobody stands about for the last man longer than this.
            let ready = gathered * 4 >= members.len() * 3
                || tick.saturating_sub(plan.started) > sec * PUSH_STAGING_SECS;
            if ready {
                plan.phase = PushPhase::Assault;
                plan.assault_started = tick;
                // Blind the gun covering the point first.
                let mg = obs.enemies.iter().find(|e| {
                    e.ticks_since_seen <= 80
                        && (e.role == SquadRole::MachineGun || e.garrisoned)
                        && dist_sq(e.x, e.z, tx, tz) <= 45.0 * 45.0
                });
                if let Some(mg) = mg
                    && obs.resources.munitions >= 15.0
                    && let Some(thrower) = members.iter().find(|s| {
                        matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                            && dist_sq(s.x, s.z, mg.x, mg.z) <= 40.0 * 40.0
                    })
                {
                    let (sx, sz) = ((mg.x + thrower.x) * 0.5, (mg.z + thrower.z) * 0.5);
                    cmds.push(SimCommand::ThrowSmoke {
                        squad_id: thrower.id,
                        x: sx,
                        z: sz,
                    });
                }
                for s in &members {
                    let (x, z) = if s.role.is_vehicle() {
                        // Armor supports from just behind the infantry.
                        let (bx, bz) = toward(tx, tz, gx, gz, 14.0);
                        crate::fan_out_slot(bx, bz, s.id, 7.0)
                    } else {
                        crate::fan_out_slot(tx, tz, s.id, crate::CAPTURE_FAN_RADIUS_M)
                    };
                    cmds.push(SimCommand::AttackMove {
                        squad_id: s.id,
                        x,
                        z,
                    });
                }
            } else {
                for s in members
                    .iter()
                    .filter(|s| s.idle && dist_sq(s.x, s.z, gx, gz) > 12.0 * 12.0)
                {
                    let (x, z) = crate::fan_out_slot(gx, gz, s.id, 9.0);
                    cmds.push(SimCommand::Move {
                        squad_id: s.id,
                        x,
                        z,
                        facing: Some((tx - x).patan2(tz - z)),
                    });
                }
            }
        } else {
            let mut taken: Vec<(f32, f32)> = Vec::new();
            for s in members.iter().filter(|s| s.idle) {
                if s.role.is_vehicle() {
                    if let Some(cmd) = self.command_tank(s, obs, &mut taken) {
                        cmds.push(cmd);
                    }
                    continue;
                }
                if let Some(e) = focus_enemy(obs, s.x, s.z, TargetBias::Infantry, 24)
                    .filter(|e| dist_sq(e.x, e.z, s.x, s.z) <= 36.0 * 36.0)
                {
                    cmds.extend(self.fight_in_cover(s, e.x, e.z, &mut taken));
                } else if dist_sq(s.x, s.z, tx, tz) <= 25.0 * 25.0 {
                    cmds.push(SimCommand::Capture {
                        squad_id: s.id,
                        point_id: plan.point_id,
                    });
                } else {
                    let (x, z) = crate::fan_out_slot(tx, tz, s.id, crate::CAPTURE_FAN_RADIUS_M);
                    cmds.push(SimCommand::AttackMove {
                        squad_id: s.id,
                        x,
                        z,
                    });
                }
            }
        }
        self.push = Some(plan);
    }

    /// The next push: the best enemy-held victory / fuel point (or enemy cutoff) that the
    /// free combat squads outgun, with a staging spot 38 m short of it out of remembered
    /// fire. `None` when no push is worth it yet.
    fn plan_push(
        &self,
        obs: &PlayerObservation,
        handled: &[u32],
        reserved: &[u32],
    ) -> Option<PushPlan> {
        let pool: Vec<&crate::ObservedSquad> = obs
            .own_squads
            .iter()
            .filter(|s| {
                push_eligible(s)
                    && (!handled.contains(&s.id) || self.m85.escorts.contains(&s.id))
                    && !reserved.contains(&s.id)
            })
            .collect();
        if pool.len() < 3 {
            return None;
        }
        let cx = pool.iter().map(|s| s.x).sum::<f32>() / pool.len() as f32;
        let cz = pool.iter().map(|s| s.z).sum::<f32>() / pool.len() as f32;
        let cutoffs = cutoff_points(obs);
        let target = obs
            .points
            .iter()
            .filter(|p| p.owner_team.is_some() && p.owner_team != Some(obs.team))
            .filter(|p| {
                matches!(p.kind, PointKind::Victory | PointKind::Fuel)
                    || cutoffs.iter().any(|c| c.point_id == p.id)
            })
            .map(|p| {
                let value = match p.kind {
                    PointKind::Victory => {
                        if obs.own_vp <= obs.enemy_vp {
                            130.0
                        } else {
                            95.0
                        }
                    }
                    PointKind::Fuel => 90.0,
                    _ => 40.0,
                } + cutoffs
                    .iter()
                    .find(|c| c.point_id == p.id)
                    .map_or(0.0, |c| 35.0 * c.severs as f32);
                let score = value
                    - dist_sq(cx, cz, p.x, p.z).sqrt() * 0.35
                    - self.lanes.penalty(p.id, true)
                    + ai_team_calls::push_bonus(obs, p);
                (score, p)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.id.cmp(&a.1.id)))
            .map(|(_, p)| p)?;
        // Our group must outgun what was last seen around the target.
        let defense: f32 = obs
            .enemies
            .iter()
            .filter(|e| {
                e.ticks_since_seen <= 240 && dist_sq(e.x, e.z, target.x, target.z) <= 45.0 * 45.0
            })
            .map(|e| role_power(e.role))
            .sum();
        // Up to two thirds of the free army goes; the rest keeps holding points.
        let mut members: Vec<&crate::ObservedSquad> = pool.clone();
        members.sort_by(|a, b| {
            dist_sq(a.x, a.z, target.x, target.z)
                .total_cmp(&dist_sq(b.x, b.z, target.x, target.z))
                .then(a.id.cmp(&b.id))
        });
        let take = (pool.len() * 2).div_ceil(3).max(3).min(pool.len());
        // Combined arms: the nearest free vehicle always rides with the infantry.
        let armor = members
            .iter()
            .skip(take)
            .find(|s| s.role.is_vehicle())
            .copied();
        members.truncate(take);
        if let Some(v) = armor.filter(|_| !members.iter().any(|s| s.role.is_vehicle())) {
            members.push(v);
        }
        // BUG-552: riflemen alone take ground better squad by squad.
        if !members.iter().any(|s| s.role.is_vehicle()) {
            return None;
        }
        let power: f32 = members
            .iter()
            .map(|s| role_power(s.role) * s.hp_ratio)
            .sum();
        let caution = self.elite_push_caution()
            * self.persona.map_or(1.0, |p| p.push_caution())
            * ai_team_calls::push_caution(obs.team_orders.stance);
        if power < defense * PUSH_ODDS * caution + 1.0 {
            return None;
        }
        // Staging spot: short of the target on our side, nudged out of remembered fire.
        let (sx, sz) = toward(target.x, target.z, cx, cz, 38.0);
        let stage = if self.influence.infantry_danger(sx, sz) >= DANGER_HIGH * 0.5 {
            (0..12)
                .map(|k| {
                    let a = k as f32 * std::f32::consts::TAU / 12.0;
                    (sx + a.psin() * 14.0, sz + a.pcos() * 14.0)
                })
                .min_by(|a, b| {
                    self.influence
                        .infantry_danger(a.0, a.1)
                        .total_cmp(&self.influence.infantry_danger(b.0, b.1))
                })
                .unwrap_or((sx, sz))
        } else {
            (sx, sz)
        };
        let stage = self
            .best_cover(
                stage.0,
                stage.1,
                10.0,
                Some((target.x, target.z)),
                None,
                &[],
            )
            .map_or(stage, |(x, z, _)| (x, z));
        Some(PushPlan {
            point_id: target.id,
            target: (target.x, target.z),
            stage,
            members: members.iter().map(|s| s.id).collect(),
            phase: PushPhase::Staging,
            started: obs.tick,
            assault_started: 0,
        })
    }

    /// Smooth own income from think-to-think resource changes. Only rises are samples (a
    /// drop means something was bought), so this is the observer's own ledger, nothing more.
    fn track_income(&mut self, obs: &PlayerObservation) {
        let now = [
            obs.resources.manpower,
            obs.resources.munitions,
            obs.resources.fuel,
        ];
        if let Some((tick, before)) = self.last_resources {
            let dt = obs.tick.saturating_sub(tick) as f32 / crate::SIM_TICK_HZ as f32;
            if dt > 0.0 {
                for k in 0..3 {
                    let delta = now[k] - before[k];
                    if delta >= 0.0 {
                        let rate = delta / dt;
                        self.income[k] = if self.income[k] == 0.0 {
                            rate
                        } else {
                            self.income[k] * 0.9 + rate * 0.1
                        };
                    }
                }
            }
        }
        self.last_resources = Some((obs.tick, now));
    }

    /// The savings goal (level 10+), discounted by the manpower and munitions that will flow
    /// in anyway while the fuel for it is still coming: no sense sitting on 400 manpower for
    /// five minutes while 120 fuel trickles in.
    fn forecast_goal(&self, obs: &PlayerObservation) -> (f32, f32, f32) {
        let (gm, gu, gf) = match obs.faction {
            Some(army) => savings_goal_on(obs, self.m85.tech_path(army)),
            None => savings_goal(obs),
        };
        // Level 10+: with armor unlocked and none out, the first vehicle is the goal.
        if armor_awaited(obs)
            && let Some(role) = first_armor_role(obs)
        {
            let (mp, mun, fuel) = unit_cost(obs, role);
            return (mp + 20.0, mun, fuel);
        }
        let fuel_short = (gf - obs.resources.fuel).max(0.0);
        if fuel_short <= 0.0 {
            return (gm, gu, gf);
        }
        let eta = fuel_short / self.income[2].max(0.02);
        let mp_soon = self.income[0] * eta * 0.8;
        let mun_soon = self.income[1] * eta * 0.8;
        ((gm - mp_soon).max(0.0), (gu - mun_soon).max(0.0), gf)
    }

    /// The AI's APM: at most [`AiSkill::orders_per_think`] unit orders this think. Macro
    /// orders (production, research, engineers building, reinforcing) are free; when the
    /// cap bites, the window rotates every think so no squad is starved for ever.
    pub(crate) fn cap_unit_orders(&mut self, cmds: Vec<SimCommand>) -> Vec<SimCommand> {
        let micro = |c: &SimCommand| {
            c.squad_id().is_some()
                && !matches!(
                    c,
                    SimCommand::ConstructBuilding { .. }
                        | SimCommand::ConstructDefense { .. }
                        | SimCommand::Reinforce { .. }
                        | SimCommand::Queued(_)
                        // BUG-261: a barrage already started its AI cooldown; never cut it.
                        | SimCommand::Barrage { .. }
                        // BUG-304: a mine already started its gap; never cut it.
                        | SimCommand::BuildRetailConstruction { .. }
                        // BUG-611: so did a medical bunker, a weapon upgrade and whatever a
                        // squad throws or uses, and all are billed.
                        | SimCommand::BuildFieldDefense { .. }
                        | SimCommand::UpgradeSquad { .. }
                        | SimCommand::ThrowGrenade { .. }
                        | SimCommand::ThrowAtGrenade { .. }
                        | SimCommand::ThrowSmoke { .. }
                        | SimCommand::ActivateOorah { .. }
                        | SimCommand::PopVehicleSmoke { .. }
                        // A crew outside climbs back in at once when an enemy comes.
                        | SimCommand::DismountVehicleCrew { .. }
                        | SimCommand::RecrewVehicle { .. }
                        | SimCommand::ActivateSquadAbility { .. }
                        | SimCommand::ToggleHoldFire { .. }
                )
        };
        let total = cmds.iter().filter(|c| micro(c)).count();
        let cap = self.skill.orders_per_think;
        if total <= cap {
            return cmds;
        }
        let offset = (self.thinks as usize).wrapping_mul(cap) % total;
        let mut kept_squads: Vec<u32> = Vec::new();
        let mut k = 0usize;
        let mut out = Vec::with_capacity(cmds.len());
        for c in cmds {
            if micro(&c) {
                let slot = (k + total - offset) % total;
                k += 1;
                if slot < cap {
                    if let Some(id) = c.squad_id() {
                        kept_squads.push(id);
                    }
                    out.push(c);
                }
                continue;
            }
            // A shift-queued order only rides along with its squad's kept order.
            if let SimCommand::Queued(inner) = &c
                && inner
                    .squad_id()
                    .is_some_and(|id| !kept_squads.contains(&id))
            {
                continue;
            }
            out.push(c);
        }
        out
    }
}

/// The enemy cutoff point that severs the most enemy sectors (ties: lower id), when this
/// player is at least as strong around it as the enemy it can see there (M75, BUG-402).
pub(crate) fn cutoff_raid_target(obs: &PlayerObservation, lanes: &LanePlan) -> Option<u32> {
    cutoff_points(obs)
        .into_iter()
        .filter(|c| c.owner.is_some() && c.owner != Some(obs.team))
        // BUG-303 (M71): the cutoff pulls in the player whose lane it is in, not the team.
        .filter(|c| lanes.owns(c.point_id))
        .filter(|c| cutoff_raid_pays(obs, c.point_id))
        .max_by(|a, b| a.severs.cmp(&b.severs).then(b.point_id.cmp(&a.point_id)))
        .map(|c| c.point_id)
}

/// M75 (BUG-402): squads the AI keeps on (or sends to) its own cutoff point.
const CUTOFF_HOLDERS: usize = 2;
/// M75 (BUG-402): metres from its cutoff point a squad counts as holding it.
const CUTOFF_HOLD_RADIUS_M: f32 = 25.0;
/// A push of level 15+ outguns what was last seen around its target this many times
/// (BUG-552, M85: at 1.25 it lost more than it took).
const PUSH_ODDS: f32 = 2.0;
/// ... and waits this long (s) for its stragglers.
const PUSH_STAGING_SECS: u64 = 15;
/// M75 (BUG-402): seconds a squad sent to the cutoff counts as on its way.
const CUTOFF_SENT_SECS: u64 = 30;

impl TacticalAiController {
    /// M75 (BUG-402): send the nearest free squads (not retreating, not under fire, not a
    /// team weapon) to the team's own cutoff ([`own_cutoff_target`]) until
    /// [`CUTOFF_HOLDERS`] hold it or are on their way: capture it if lost, attack-move onto
    /// it if threatened.
    fn hold_own_cutoff(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
        reserved: &[u32],
    ) {
        let tick = obs.tick;
        let window = CUTOFF_SENT_SECS * u64::from(crate::SIM_TICK_HZ);
        self.cutoff_sent
            .retain(|s| tick.saturating_sub(s.2) < window && Some(s.1) == self.own_cutoff);
        let Some(pid) = self.own_cutoff else {
            return;
        };
        let Some(p) = obs.points.iter().find(|p| p.id == pid) else {
            return;
        };
        let alive = |id: u32| obs.own_squads.iter().any(|s| s.id == id && !s.retreating);
        self.cutoff_sent.retain(|s| alive(s.0));
        let r2 = CUTOFF_HOLD_RADIUS_M * CUTOFF_HOLD_RADIUS_M;
        let holding = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && dist_sq(s.x, s.z, p.x, p.z) <= r2)
            .filter(|s| !self.cutoff_sent.iter().any(|c| c.0 == s.id))
            .count()
            + self.cutoff_sent.len();
        let mut free: Vec<&crate::ObservedSquad> = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.models > 0
                    && !s.retreating
                    && !s.in_combat
                    && !s.garrisoned
                    && !s.role.is_team_weapon()
                    && s.role != SquadRole::RocketArtillery
                    && s.role != SquadRole::Sniper
                    && s.role != SquadRole::Pioneer
                    && !handled.contains(&s.id)
                    && !reserved.contains(&s.id)
                    && dist_sq(s.x, s.z, p.x, p.z) > r2
                    && !self.cutoff_sent.iter().any(|c| c.0 == s.id)
            })
            .collect();
        free.sort_by(|a, b| {
            dist_sq(a.x, a.z, p.x, p.z)
                .total_cmp(&dist_sq(b.x, b.z, p.x, p.z))
                .then(a.id.cmp(&b.id))
        });
        let lost = p.owner_team != Some(obs.team);
        for sq in free
            .into_iter()
            .take(CUTOFF_HOLDERS.saturating_sub(holding))
        {
            cmds.push(if lost {
                SimCommand::Capture {
                    squad_id: sq.id,
                    point_id: pid,
                }
            } else {
                SimCommand::AttackMove {
                    squad_id: sq.id,
                    x: p.x,
                    z: p.z,
                }
            });
            handled.push(sq.id);
            self.cutoff_sent.push((sq.id, pid, tick));
        }
    }
}

/// M75 (BUG-402): metres around a cutoff point the AI counts the two sides' squads in.
const CUTOFF_STRENGTH_RADIUS_M: f32 = 60.0;
/// M75 (BUG-402): metres within which a seen enemy threatens one of the AI's own cutoffs.
const CUTOFF_THREAT_RADIUS_M: f32 = 40.0;
/// M75 (BUG-402): ticks an enemy sighting counts as current near a cutoff.
const CUTOFF_SIGHTING_TICKS: u64 = 10 * crate::SIM_TICK_HZ as u64;

/// Own and seen enemy fighting strength ([`role_power`]) within `r` metres of `(x, z)`.
fn strength_near(obs: &PlayerObservation, x: f32, z: f32, r: f32) -> (f32, f32) {
    let own = obs
        .own_squads
        .iter()
        .filter(|s| s.models > 0 && !s.retreating && dist_sq(s.x, s.z, x, z) <= r * r)
        .map(|s| role_power(s.role))
        .sum();
    let foe = obs
        .enemies
        .iter()
        .filter(|e| e.ticks_since_seen <= CUTOFF_SIGHTING_TICKS && dist_sq(e.x, e.z, x, z) <= r * r)
        .map(|e| role_power(e.role))
        .sum();
    (own, foe)
}

/// M75 (BUG-402): whether raiding the enemy cutoff `point_id` pays: this player has at least
/// the strength the enemy shows around it.
fn cutoff_raid_pays(obs: &PlayerObservation, point_id: u32) -> bool {
    let Some(p) = obs.points.iter().find(|p| p.id == point_id) else {
        return false;
    };
    let (own, foe) = strength_near(obs, p.x, p.z, CUTOFF_STRENGTH_RADIUS_M);
    foe <= 0.0 || own >= foe
}

/// M75 (BUG-402): this team's own cutoff that needs squads now: first the point whose
/// capture puts the most of its cut-off sectors back in supply, then a held cutoff point
/// (one whose loss severs a sector) with enemies seen near it (ties: lower id). Only
/// points in this player's lane in a team game.
pub(crate) fn own_cutoff_target(obs: &PlayerObservation, lanes: &LanePlan) -> Option<u32> {
    let retake = reconnect_points(obs, obs.team)
        .into_iter()
        .filter(|(id, _)| lanes.owns(*id))
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(id, _)| id);
    retake.or_else(|| {
        cutoff_points_severing(obs, 1)
            .into_iter()
            .filter(|c| c.owner == Some(obs.team) && lanes.owns(c.point_id))
            .filter_map(|c| {
                let p = obs.points.iter().find(|p| p.id == c.point_id)?;
                let (_, foe) = strength_near(obs, p.x, p.z, CUTOFF_THREAT_RADIUS_M);
                (foe > 0.0).then_some(c)
            })
            .max_by(|a, b| a.severs.cmp(&b.severs).then(b.point_id.cmp(&a.point_id)))
            .map(|c| c.point_id)
    })
}

/// `dist` metres from `(x, z)` toward `(tx, tz)`.
fn toward(x: f32, z: f32, tx: f32, tz: f32, dist: f32) -> (f32, f32) {
    let (dx, dz) = (tx - x, tz - z);
    let l = (dx * dx + dz * dz).sqrt();
    if l < 0.1 {
        (x, z)
    } else {
        let d = dist.min(l);
        (x + dx / l * d, z + dz / l * d)
    }
}

/// The army's default retail commander with the most call-ins and strikes (ties: the first).
fn pick_retail_commander(faction: Faction) -> Option<u32> {
    use crate::doctrine::DoctrineKind as K;
    faction
        .default_retail_commanders()
        .into_iter()
        .filter_map(|id| crate::RetailCommander::by_server_id(id).map(|row| (id, row)))
        .max_by_key(|(id, row)| {
            let score: u32 = row
                .doctrine()
                .iter()
                .map(|d| match d.kind {
                    K::CallIn => 3,
                    K::Strike | K::Overwatch => 2,
                    K::Passive | K::Buff => 1,
                    _ => 0,
                })
                .sum();
            (score, std::cmp::Reverse(*id))
        })
        .map(|(id, _)| id)
}

/// Nearest fresh enemy vehicle within [`AI_SNARE_RANGE_M`].
fn snare_target(obs: &PlayerObservation, x: f32, z: f32) -> Option<&crate::ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= 8
                && e.role.is_vehicle()
                && dist_sq(x, z, e.x, e.z) <= AI_SNARE_RANGE_M * AI_SNARE_RANGE_M
        })
        .min_by(|a, b| {
            dist_sq(x, z, a.x, a.z)
                .total_cmp(&dist_sq(x, z, b.x, b.z))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

/// Nearest enemy that suppresses from a fixed spot: an HMG team or a garrisoned house.
fn suppressor_near(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    radius: f32,
    max_age: u64,
) -> Option<&crate::ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= max_age
                && (e.role == SquadRole::MachineGun || e.garrisoned)
                && dist_sq(x, z, e.x, e.z) <= radius * radius
        })
        .min_by(|a, b| {
            dist_sq(x, z, a.x, a.z)
                .total_cmp(&dist_sq(x, z, b.x, b.z))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

/// Enemy roles that kill vehicles.
fn is_anti_tank(role: SquadRole) -> bool {
    matches!(
        role,
        SquadRole::LightTank | SquadRole::AtGun | SquadRole::TankDestroyer | SquadRole::AssaultGun
    )
}

/// Index into `pool` of the squad nearest `(x, z)` (ties: lower id).
fn nearest_of(obs: &PlayerObservation, pool: &[usize], x: f32, z: f32) -> Option<usize> {
    pool.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let (a, b) = (&obs.own_squads[**a], &obs.own_squads[**b]);
            dist_sq(a.x, a.z, x, z)
                .total_cmp(&dist_sq(b.x, b.z, x, z))
                .then(a.id.cmp(&b.id))
        })
        .map(|(i, _)| i)
}

struct Doctrine {
    commander: CommanderId,
    elite: CommanderAbilityKind,
    elite_mp: f32,
    elite_mun: f32,
    elite_fuel: f32,
    strike: CommanderAbilityKind,
    strike_mp: f32,
    strike_mun: f32,
    strike_fuel: f32,
    heavy: CommanderAbilityKind,
    heavy_mp: f32,
    heavy_fuel: f32,
}

fn doctrine_for(faction: Faction) -> Doctrine {
    match faction {
        Faction::Soviet => Doctrine {
            commander: CommanderId::ShockRifle,
            elite: CommanderAbilityKind::CallInShocks,
            elite_mp: 360.0,
            elite_mun: 0.0,
            elite_fuel: 0.0,
            strike: CommanderAbilityKind::IncendiaryBarrage,
            strike_mp: 0.0,
            strike_mun: 120.0,
            strike_fuel: 0.0,
            heavy: CommanderAbilityKind::CallInIs2,
            heavy_mp: 640.0,
            heavy_fuel: 230.0,
        },
        Faction::Wehrmacht => Doctrine {
            commander: CommanderId::JaegerArmor,
            elite: CommanderAbilityKind::MobileObservation,
            elite_mp: 260.0,
            elite_mun: 0.0,
            elite_fuel: 20.0,
            strike: CommanderAbilityKind::ReconPlane,
            strike_mp: 0.0,
            strike_mun: 60.0,
            strike_fuel: 0.0,
            heavy: CommanderAbilityKind::CallInTiger,
            heavy_mp: 640.0,
            heavy_fuel: 230.0,
        },
        Faction::UsForces => Doctrine {
            commander: CommanderId::ArmorCompany,
            elite: CommanderAbilityKind::AssaultEngineers,
            elite_mp: 280.0,
            elite_mun: 0.0,
            elite_fuel: 0.0,
            strike: CommanderAbilityKind::Siege240mm,
            strike_mp: 0.0,
            strike_mun: 220.0,
            strike_fuel: 0.0,
            heavy: CommanderAbilityKind::CallInPershing,
            heavy_mp: 680.0,
            heavy_fuel: 200.0,
        },
        Faction::Okw => Doctrine {
            commander: CommanderId::Breakthrough,
            elite: CommanderAbilityKind::PanzerfusilierDispatch,
            elite_mp: 340.0,
            elite_mun: 0.0,
            elite_fuel: 0.0,
            strike: CommanderAbilityKind::AssaultArtillery,
            strike_mp: 0.0,
            strike_mun: 140.0,
            strike_fuel: 0.0,
            heavy: CommanderAbilityKind::CallInKingTiger,
            heavy_mp: 720.0,
            heavy_fuel: 220.0,
        },
        Faction::British => Doctrine {
            commander: CommanderId::RoyalEngineer,
            elite: CommanderAbilityKind::FieldRecovery,
            elite_mp: 0.0,
            elite_mun: 50.0,
            elite_fuel: 0.0,
            strike: CommanderAbilityKind::MortarFireArtillery,
            strike_mp: 0.0,
            strike_mun: 110.0,
            strike_fuel: 0.0,
            heavy: CommanderAbilityKind::CallInChurchill,
            heavy_mp: 440.0,
            heavy_fuel: 145.0,
        },
    }
}

fn parse_faction(text: &str) -> Option<Faction> {
    let blob = text.to_ascii_lowercase();
    if blob.contains("west_german") || blob.contains("okw") || blob.contains("oberkommando") {
        return Some(Faction::Okw);
    }
    if blob.contains("soviet") {
        return Some(Faction::Soviet);
    }
    if blob.contains("wehrmacht") || blob.contains("german") {
        return Some(Faction::Wehrmacht);
    }
    if blob.contains("aef") || blob.contains("us forces") || blob.contains("american") {
        return Some(Faction::UsForces);
    }
    if blob.contains("british") {
        return Some(Faction::British);
    }
    None
}

#[derive(Clone, Copy)]
enum TargetBias {
    Armor,
    Infantry,
}

fn squad_order(obs: &PlayerObservation) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..obs.own_squads.len()).collect();
    idx.sort_by(|&a, &b| obs.own_squads[a].id.cmp(&obs.own_squads[b].id));
    idx
}

fn count_role(obs: &PlayerObservation, role: SquadRole) -> usize {
    obs.own_squads.iter().filter(|s| s.role == role).count()
}

pub(crate) fn should_retreat(
    sq: &crate::ObservedSquad,
    obs: &PlayerObservation,
    preserve: bool,
) -> bool {
    should_retreat_at(sq, obs, preserve, 1.0)
}

/// An army that thinks this little of its health leaves nobody but the last man go home.
const DARING: f32 = 0.7;

/// [`should_retreat`] for an army that goes home at `careful` times the usual health
/// ([`crate::ai_decision_model::Posture::careful`]).
fn should_retreat_at(
    sq: &crate::ObservedSquad,
    obs: &PlayerObservation,
    preserve: bool,
    careful: f32,
) -> bool {
    if sq.role.is_vehicle() {
        return false;
    }
    if dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0 {
        return false;
    }
    // Below level 5 the AI notices a dying squad late: only the last man, or a squad all
    // but dead, goes home.
    if !preserve {
        return sq.role != SquadRole::AtGun
            && ((sq.max_models >= 2 && sq.models <= 1) || sq.hp_ratio < 0.15);
    }
    // AT guns hold their ground (they cannot outrun armor); other foot squads of four or
    // more fall back at two men left, crews and small squads at one.
    if sq.role == SquadRole::AtGun {
        return false;
    }
    let model_risk = match sq.max_models {
        4.. if !sq.role.is_team_weapon() => sq.models <= if careful < DARING { 1 } else { 2 },
        2.. => sq.models <= 1,
        _ => false,
    };
    let under_fire = sq.suppression > 0.05 || enemy_is(obs, sq.x, sq.z, 38.0, 24, |_| true);
    let low_hp = sq.hp_ratio < 0.32 * careful && under_fire;
    let pinned = sq.suppression >= 0.70;
    let hmg = enemy_is(obs, sq.x, sq.z, 42.0, 40, |role| {
        role == SquadRole::MachineGun
    });
    let supported = obs.own_squads.iter().any(|other| {
        other.id != sq.id
            && !other.retreating
            && other.suppression < 0.70
            && other.hp_ratio > 0.45
            && dist_sq(other.x, other.z, sq.x, sq.z) <= 18.0 * 18.0
    });
    let pinned_and_hurt = pinned && sq.hp_ratio < 0.45 && under_fire;
    model_risk
        || low_hp
        || pinned_and_hurt
        || (pinned && hmg && !supported)
        || (pinned && sq.hp_ratio < 0.68 * careful.min(1.0))
}

fn enemy_is(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    radius: f32,
    max_age: u64,
    pred: impl Fn(SquadRole) -> bool,
) -> bool {
    obs.enemies.iter().any(|e| {
        e.ticks_since_seen <= max_age && pred(e.role) && dist_sq(x, z, e.x, e.z) <= radius * radius
    })
}

fn nearest_enemy(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    radius: f32,
    max_age: u64,
    role: Option<SquadRole>,
) -> Option<&crate::ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= max_age
                && role.map(|r| e.role == r).unwrap_or(true)
                && dist_sq(x, z, e.x, e.z) <= radius * radius
        })
        .min_by(|a, b| {
            dist_sq(x, z, a.x, a.z)
                .total_cmp(&dist_sq(x, z, b.x, b.z))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

fn focus_enemy(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    bias: TargetBias,
    max_age: u64,
) -> Option<&crate::ObservedEnemy> {
    focus_enemy_where(obs, x, z, bias, max_age, |_| true)
}

fn focus_enemy_where(
    obs: &PlayerObservation,
    x: f32,
    z: f32,
    bias: TargetBias,
    max_age: u64,
    ok: impl Fn(&crate::ObservedEnemy) -> bool,
) -> Option<&crate::ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(|e| e.ticks_since_seen <= max_age && ok(e))
        .min_by(|a, b| {
            target_rank(a.role, bias)
                .cmp(&target_rank(b.role, bias))
                .then(
                    dist_sq(x, z, a.x, a.z)
                        .total_cmp(&dist_sq(x, z, b.x, b.z))
                        .then(a.squad_id.cmp(&b.squad_id)),
                )
        })
}

fn target_rank(role: SquadRole, bias: TargetBias) -> u8 {
    match bias {
        TargetBias::Armor => match role {
            SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun => 0,
            SquadRole::Halftrack | SquadRole::ScoutVehicle | SquadRole::RocketArtillery => 1,
            SquadRole::AtGun => 2,
            SquadRole::MachineGun | SquadRole::Mortar => 3,
            SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Sniper => 4,
            SquadRole::Pioneer => 5,
        },
        TargetBias::Infantry => match role {
            SquadRole::Sniper | SquadRole::MachineGun | SquadRole::Mortar => 0,
            SquadRole::EliteInfantry | SquadRole::LineInfantry => 1,
            SquadRole::Pioneer => 2,
            SquadRole::AtGun | SquadRole::RocketArtillery => 3,
            SquadRole::ScoutVehicle | SquadRole::Halftrack => 4,
            SquadRole::AssaultGun | SquadRole::LightTank | SquadRole::TankDestroyer => 5,
        },
    }
}

/// Whom squad `sq` throws its grenade at: the nearest enemy on foot in reach, one that is dug
/// in before all others; one in the open only close by.
///
/// BUG-555 (M85): it was anybody within 22 m, whatever the squad could reach. A throw out of
/// reach has the squad walk in first, out of its cover and toward the enemy; four such walks
/// in five were called back by the next rule that saw it, before anything was thrown.
fn grenade_target(
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    sq: &crate::ObservedSquad,
    throw: &crate::ai_observed_match::GrenadeThrow,
) -> Option<(f32, f32)> {
    let enemy = obs
        .enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= 16
                && !e.role.is_vehicle()
                && (throw.min..=throw.reach).contains(&dist_sq(sq.x, sq.z, e.x, e.z).sqrt())
        })
        .min_by(|a, b| {
            let dug = |e: &crate::ObservedEnemy| {
                u8::from(
                    ai.cover_cell(e.x, e.z) >= 1 || e.role == SquadRole::MachineGun || e.garrisoned,
                )
            };
            dug(b).cmp(&dug(a)).then(
                dist_sq(sq.x, sq.z, a.x, a.z)
                    .total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
                    .then(a.squad_id.cmp(&b.squad_id)),
            )
        })?;
    let dug_in = ai.cover_cell(enemy.x, enemy.z) >= 1
        || enemy.role == SquadRole::MachineGun
        || enemy.garrisoned;
    if dug_in || dist_sq(sq.x, sq.z, enemy.x, enemy.z) <= 16.0 * 16.0 {
        Some((enemy.x, enemy.z))
    } else {
        None
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MgPin {
    pub(crate) mx: f32,
    pub(crate) mz: f32,
    ax: f32,
    az: f32,
    anchor: u32,
}

pub(crate) fn pinning_mg(obs: &PlayerObservation) -> Option<MgPin> {
    let mut best: Option<MgPin> = None;
    let mut best_sup = -1.0f32;
    let mut best_id = u32::MAX;
    for sq in &obs.own_squads {
        if sq.retreating || sq.suppression < 0.25 || sq.role == SquadRole::LightTank {
            continue;
        }
        let Some(mg) = suppressor_near(obs, sq.x, sq.z, 42.0, 40) else {
            continue;
        };
        let better = sq.suppression > best_sup
            || ((sq.suppression - best_sup).abs() <= f32::EPSILON && sq.id < best_id);
        if better {
            best_sup = sq.suppression;
            best_id = sq.id;
            best = Some(MgPin {
                mx: mg.x,
                mz: mg.z,
                ax: sq.x,
                az: sq.z,
                anchor: sq.id,
            });
        }
    }
    best
}

fn choose_flanker(
    obs: &PlayerObservation,
    pin: MgPin,
    handled: &[u32],
    reserved: &[u32],
) -> Option<u32> {
    let (fx, fz) = flank_point(pin.mx, pin.mz, pin.ax, pin.az, pin.ax, pin.az);
    obs.own_squads
        .iter()
        .filter(|s| {
            s.id != pin.anchor
                && s.idle
                && !s.retreating
                && s.hp_ratio > 0.45
                && s.suppression < 0.45
                && matches!(s.role, SquadRole::LineInfantry | SquadRole::Pioneer)
                && !handled.contains(&s.id)
                && !reserved.contains(&s.id)
        })
        .min_by(|a, b| {
            dist_sq(a.x, a.z, fx, fz)
                .total_cmp(&dist_sq(b.x, b.z, fx, fz))
                .then(a.id.cmp(&b.id))
        })
        .map(|s| s.id)
}

fn flank_point(mg_x: f32, mg_z: f32, ax: f32, az: f32, sx: f32, sz: f32) -> (f32, f32) {
    let dx = ax - mg_x;
    let dz = az - mg_z;
    let len = (dx * dx + dz * dz).sqrt().max(0.1);
    let fx = dx / len;
    let fz = dz / len;
    let px = -fz;
    let pz = fx;
    let side = if (sx - mg_x) * px + (sz - mg_z) * pz >= 0.0 {
        1.0
    } else {
        -1.0
    };
    (
        mg_x + px * side * 22.0 + fx * 6.0,
        mg_z + pz * side * 22.0 + fz * 6.0,
    )
}

pub(crate) fn position_at_gun(
    sq: &crate::ObservedSquad,
    obs: &PlayerObservation,
    lanes: &LanePlan,
) -> SimCommand {
    let enemy = lane_enemy(obs, lanes, sq.x, sq.z);
    let (x, z, face) = if let Some(enemy) = enemy {
        let front = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.id != sq.id
                    && !s.retreating
                    && s.hp_ratio > 0.35
                    && !matches!(s.role, SquadRole::AtGun | SquadRole::LightTank)
            })
            .min_by(|a, b| {
                dist_sq(a.x, a.z, enemy.x, enemy.z)
                    .total_cmp(&dist_sq(b.x, b.z, enemy.x, enemy.z))
                    .then(a.id.cmp(&b.id))
            });
        let (fx, fz) = front
            .map(|s| (s.x, s.z))
            .unwrap_or_else(|| fallback_toward_hq(enemy.x, enemy.z, obs.hq.0, obs.hq.1, 36.0));
        let (hx, hz) = fallback_toward_hq(fx, fz, obs.hq.0, obs.hq.1, 26.0);
        let mut hx = hx;
        let mut hz = hz;
        let gap = dist_sq(hx, hz, enemy.x, enemy.z).sqrt();
        if enemy.role == SquadRole::LightTank && gap > 52.0 {
            let (cx, cz) = standoff_from(hx, hz, enemy.x, enemy.z, 48.0);
            // Stay behind the infantry screen: never closer to the armor than the front line.
            if dist_sq(cx, cz, enemy.x, enemy.z) + 4.0 >= dist_sq(fx, fz, enemy.x, enemy.z) {
                hx = cx;
                hz = cz;
            }
        }
        if matches!(enemy.role, SquadRole::LineInfantry | SquadRole::Pioneer) {
            let (bx, bz) = standoff_from(hx, hz, enemy.x, enemy.z, 36.0);
            if dist_sq(bx, bz, enemy.x, enemy.z) > dist_sq(hx, hz, enemy.x, enemy.z) {
                hx = bx;
                hz = bz;
            }
        }
        let face = (enemy.x - hx).patan2(enemy.z - hz);
        (hx, hz, face)
    } else if let Some(pt) = best_point(obs, sq.x, sq.z, 0.6, None, &[], lanes, true) {
        let (x, z) = fallback_toward_hq(pt.x, pt.z, obs.hq.0, obs.hq.1, 18.0);
        let face = (pt.x - x).patan2(pt.z - z);
        (x, z, face)
    } else {
        let face = (obs.hq.0 - sq.x).patan2(obs.hq.1 - sq.z);
        (sq.x, sq.z, face)
    };
    move_facing(sq, x, z, face)
}

fn move_facing(sq: &crate::ObservedSquad, x: f32, z: f32, face: f32) -> SimCommand {
    if dist_sq(sq.x, sq.z, x, z) <= 6.0 * 6.0 {
        SimCommand::Move {
            squad_id: sq.id,
            x: sq.x,
            z: sq.z,
            facing: Some(face),
        }
    } else {
        SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: Some(face),
        }
    }
}

fn tank_range(role: SquadRole) -> f32 {
    match role {
        SquadRole::LightTank => 30.0,
        SquadRole::AtGun => 34.0,
        _ => 26.0,
    }
}

fn standoff_point(
    sq: &crate::ObservedSquad,
    ex: f32,
    ez: f32,
    range: f32,
    taken: &[(f32, f32)],
) -> (f32, f32) {
    let slot = taken.len() as f32;
    let (x, z) = standoff_from(sq.x, sq.z, ex, ez, range);
    let dx = x - ex;
    let dz = z - ez;
    let len = (dx * dx + dz * dz).sqrt().max(0.1);
    let side = if sq.id.is_multiple_of(2) { 1.0 } else { -1.0 };
    let lat = (slot + 1.0) * 5.0 * side;
    (x + (-dz / len) * lat, z + (dx / len) * lat)
}

// ---------------------------------------------------------------------------------------
// Milestone 79 (BUG-454): support weapons and ambulances behind the front
// ---------------------------------------------------------------------------------------

/// An HMG on the march sets up when a seen enemy infantry squad is this close (m).
pub const HMG_CONTACT_SETUP_M: f32 = 38.0;
/// Mortars, leIGs, pack howitzers and rocket artillery hold this far (m) behind the point
/// they cover.
pub const INDIRECT_STANDOFF_M: f32 = 30.0;
/// ... and never closer than this (m) to a seen enemy.
pub const INDIRECT_MIN_ENEMY_GAP_M: f32 = 45.0;

/// BUG-454: a walking HMG with an enemy infantry squad inside [`HMG_CONTACT_SETUP_M`] stops
/// where it is and sets up facing it, instead of walking on into them.
pub(crate) fn hmg_setup_on_contact(
    sq: &crate::ObservedSquad,
    obs: &PlayerObservation,
) -> Option<SimCommand> {
    if sq.role != SquadRole::MachineGun || sq.idle || sq.retreating || sq.garrisoned {
        return None;
    }
    if !matches!(sq.order, crate::OrderKind::None) {
        return None;
    }
    let enemy = obs
        .enemies
        .iter()
        .filter(|e| e.ticks_since_seen <= 8 && e.models > 0 && !e.role.is_vehicle())
        .filter(|e| dist_sq(sq.x, sq.z, e.x, e.z) <= HMG_CONTACT_SETUP_M * HMG_CONTACT_SETUP_M)
        .min_by(|a, b| {
            dist_sq(sq.x, sq.z, a.x, a.z)
                .total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
                .then(a.squad_id.cmp(&b.squad_id))
        })?;
    Some(SimCommand::Move {
        squad_id: sq.id,
        x: sq.x,
        z: sq.z,
        facing: Some((enemy.x - sq.x).patan2(enemy.z - sq.z)),
    })
}

/// BUG-454: pull an indirect-fire anchor back toward the HQ until it is at least
/// `gap` ([`INDIRECT_MIN_ENEMY_GAP_M`]) from every enemy seen lately.
pub(crate) fn indirect_anchor(obs: &PlayerObservation, x: f32, z: f32, gap: f32) -> (f32, f32) {
    let (mut x, mut z) = (x, z);
    for _ in 0..8 {
        let close = obs
            .enemies
            .iter()
            .any(|e| e.ticks_since_seen <= 80 && dist_sq(x, z, e.x, e.z) < gap * gap);
        if !close {
            break;
        }
        (x, z) = fallback_toward_hq(x, z, obs.hq.0, obs.hq.1, 8.0);
    }
    (x, z)
}

fn standoff_from(sx: f32, sz: f32, ex: f32, ez: f32, range: f32) -> (f32, f32) {
    let dx = sx - ex;
    let dz = sz - ez;
    let dist = (dx * dx + dz * dz).sqrt().max(0.1);
    (ex + dx / dist * range, ez + dz / dist * range)
}

fn fallback_toward_hq(x: f32, z: f32, hx: f32, hz: f32, dist: f32) -> (f32, f32) {
    let dx = hx - x;
    let dz = hz - z;
    let len = (dx * dx + dz * dz).sqrt().max(0.1);
    if len <= dist {
        (hx, hz)
    } else {
        (x + dx / len * dist, z + dz / len * dist)
    }
}

fn approach_dir(obs: &PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    if let Some(enemy) = nearest_enemy(obs, x, z, 10_000.0, 80, None) {
        let dx = enemy.x - x;
        let dz = enemy.z - z;
        let len = (dx * dx + dz * dz).sqrt().max(0.1);
        return (dx / len, dz / len);
    }
    let dx = x - obs.hq.0;
    let dz = z - obs.hq.1;
    let len = (dx * dx + dz * dz).sqrt().max(0.1);
    (dx / len, dz / len)
}

fn best_mg_point<'a>(
    obs: &'a PlayerObservation,
    sx: f32,
    sz: f32,
    priority: Option<u32>,
    lanes: &LanePlan,
) -> Option<&'a crate::ObservedPoint> {
    let score = |p: &crate::ObservedPoint| {
        mg_point_score(sx, sz, p, obs, priority) + lanes.penalty(p.id, false)
    };
    obs.points
        .iter()
        .filter(|p| matches!(p.kind, PointKind::Victory | PointKind::Fuel))
        .min_by(|a, b| score(a).total_cmp(&score(b)).then(a.id.cmp(&b.id)))
}

fn mg_point_score(
    sx: f32,
    sz: f32,
    pt: &crate::ObservedPoint,
    obs: &PlayerObservation,
    priority: Option<u32>,
) -> f32 {
    let dist = dist_sq(sx, sz, pt.x, pt.z).sqrt();
    let mut bonus = match pt.kind {
        PointKind::Victory => {
            if obs.own_vp < obs.enemy_vp {
                140.0
            } else {
                90.0
            }
        }
        PointKind::Fuel => 80.0,
        _ => 20.0,
    };
    if pt.owner_team != Some(obs.team) {
        bonus += 25.0;
    }
    if enemy_is(obs, pt.x, pt.z, 40.0, 80, |_| true) {
        bonus += 35.0;
    }
    if priority == Some(pt.id) {
        bonus += 110.0;
    }
    dist - bonus
}

#[allow(clippy::too_many_arguments)]
fn best_point<'a>(
    obs: &'a PlayerObservation,
    sx: f32,
    sz: f32,
    aggression: f32,
    priority: Option<u32>,
    claimed: &[u32],
    lanes: &LanePlan,
    anti_tank: bool,
) -> Option<&'a crate::ObservedPoint> {
    let score = |p: &crate::ObservedPoint| {
        score_point(sx, sz, p, aggression, obs.own_vp < obs.enemy_vp, priority)
            + lanes.penalty(p.id, anti_tank)
    };
    obs.points
        .iter()
        .filter(|p| p.owner_team != Some(obs.team) && !claimed.contains(&p.id))
        .min_by(|a, b| score(a).total_cmp(&score(b)).then(a.id.cmp(&b.id)))
}

/// The enemy a tank or AT gun at `(x, z)` goes for, by the armour ranking: in a team with
/// lanes only one near by, in its own lane or at a point next door that called for help
/// (BUG-303, M71). Before, the best-ranked enemy anywhere drew every tank of the team.
fn lane_enemy<'a>(
    obs: &'a PlayerObservation,
    lanes: &LanePlan,
    x: f32,
    z: f32,
) -> Option<&'a crate::ObservedEnemy> {
    focus_enemy_where(obs, x, z, TargetBias::Armor, 40, |e| {
        lanes.engages(obs, x, z, e.x, e.z)
    })
}

fn score_point(
    sx: f32,
    sz: f32,
    pt: &crate::ObservedPoint,
    aggression: f32,
    behind_on_vp: bool,
    priority_point_id: Option<u32>,
) -> f32 {
    let dist = dist_sq(sx, sz, pt.x, pt.z).sqrt();
    let mut priority_bonus = match pt.kind {
        PointKind::Victory => {
            if behind_on_vp {
                130.0
            } else {
                85.0 * aggression
            }
        }
        PointKind::Fuel => 75.0,
        PointKind::Munition => 45.0,
        PointKind::Strategic => 35.0,
    };
    if priority_point_id == Some(pt.id) {
        priority_bonus += 110.0;
    }
    // Fan out across uncaptured flags in team games instead of dogpiling a point
    // that an ally is already mid-capture on.
    if pt.owner_team.is_none() && pt.capture_progress > 0.05 {
        priority_bonus -= 65.0;
    }
    dist - priority_bonus
}

fn strike_xy(obs: &PlayerObservation) -> (f32, f32) {
    let fresh: Vec<&crate::ObservedEnemy> = obs
        .enemies
        .iter()
        .filter(|e| e.ticks_since_seen <= 40)
        .collect();
    if !fresh.is_empty() {
        let n = fresh.len() as f32;
        let x = fresh.iter().map(|e| e.x).sum::<f32>() / n;
        let z = fresh.iter().map(|e| e.z).sum::<f32>() / n;
        return (x, z);
    }
    if let Some(pt) = best_point(
        obs,
        obs.hq.0,
        obs.hq.1,
        0.8,
        None,
        &[],
        &LanePlan::default(),
        false,
    ) {
        return (pt.x, pt.z);
    }
    let (fx, fz) = base_front(obs.hq);
    (obs.hq.0 + fx * 40.0, obs.hq.1 + fz * 40.0)
}

#[cfg(test)]
fn choose_production(obs: &PlayerObservation, directive: &CommanderDirective) -> Option<SquadRole> {
    choose_production_with(obs, directive, ProductionPlan::classic(obs))
}

/// How the AI buys units this think (Milestone 45).
#[derive(Debug, Clone)]
struct ProductionPlan {
    /// Scouted counters to add (level 10+).
    counters: Option<CounterNeeds>,
    /// What non-core units must leave in the bank.
    goal: (f32, f32, f32),
    /// Level 10+: bank for armor only once its fuel is in, and keep training the army
    /// (up to five line squads, two MGs, two AT guns) from manpower the goal does not need.
    smart_macro: bool,
    /// Line squads beyond the smart cap (level 15+: one more).
    extra_infantry: usize,
    /// Milestone 86, level 10+: units for this matchup and this size of game.
    matchup: Vec<(SquadRole, bool)>,
    /// Level 10+: the goal's fuel is in and only its manpower is missing; core units wait
    /// too (the army already has five squads), and only armor may still be bought.
    hold_mp: bool,
    /// The time for Universal Carriers is over ([`crate::ai_meta::no_carrier`]).
    no_carrier: bool,
}

impl ProductionPlan {
    #[cfg(test)]
    fn classic(obs: &PlayerObservation) -> Self {
        Self {
            counters: None,
            goal: savings_goal(obs),
            smart_macro: false,
            extra_infantry: 0,
            matchup: Vec::new(),
            hold_mp: false,
            no_carrier: false,
        }
    }
}

/// The next unit to train. With `counters` (level 10+), the scouted enemy army adds its
/// counters to the ladder (Milestone 45): a scout car or counter-sniper against snipers,
/// AT guns against light vehicles, a second AT gun and a tank destroyer against armor, a
/// mortar against MG spam.
fn choose_production_with(
    obs: &PlayerObservation,
    directive: &CommanderDirective,
    plan: ProductionPlan,
) -> Option<SquadRole> {
    let counters = plan.counters;
    // Units still in a production queue count as fielded (Milestone 35).
    let infantry = count_with_queue(obs, SquadRole::LineInfantry);
    let engineers = count_with_queue(obs, SquadRole::Pioneer);
    let mg = count_with_queue(obs, SquadRole::MachineGun);
    let at = count_with_queue(obs, SquadRole::AtGun);
    let tanks = count_with_queue(obs, SquadRole::LightTank);
    let elite = count_with_queue(obs, SquadRole::EliteInfantry);
    let destroyers = count_with_queue(obs, SquadRole::TankDestroyer);
    let unlocked = |role: SquadRole| role_unlocked_by_buildings(obs, role);
    let line_ready = unlocked(SquadRole::LineInfantry)
        && (infantry_at_hq(obs)
            || obs.built_structures.contains(&BuildingKind::Barracks)
            || plan.smart_macro
            || british_hq_sections(obs, infantry));
    let enemy_armor = obs.enemies.iter().any(|e| {
        matches!(
            e.role,
            SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
        ) && e.ticks_since_seen <= 80
    });
    let counter = counters.unwrap_or_default();
    let mid_secs = if plan.smart_macro {
        crate::ai_spending::FIRST_AT_GUN_SECS
    } else {
        360
    };
    let mid_game = obs.tick >= u64::from(crate::SIM_TICK_HZ) * mid_secs;
    let want_at = unlocked(SquadRole::AtGun) && at < 1 && (enemy_armor || mid_game);
    // Milestone 35: the tank joins the ladder as soon as its building is up; the AI banks
    // for it below instead of waiting for 120 fuel to appear by itself.
    let want_tank = unlocked(SquadRole::LightTank) && tanks < 2;

    // `(role, core)`: the core army (first AT gun, engineers, two line squads, one MG) is
    // bought whenever it is affordable; everything else must leave the savings goal intact.
    let mut ladder: Vec<(SquadRole, bool)> = Vec::new();
    if want_at {
        ladder.push((SquadRole::AtGun, true));
    }
    if engineers < 1 {
        ladder.push((SquadRole::Pioneer, true));
    }
    if line_ready && infantry < 2 {
        ladder.push((SquadRole::LineInfantry, true));
    }
    if unlocked(SquadRole::MachineGun) && mg < 1 && (infantry >= 1 || engineers >= 1) {
        ladder.push((SquadRole::MachineGun, true));
    }
    if line_ready && infantry < 3 {
        ladder.push((SquadRole::LineInfantry, false));
    }
    ladder.extend(&plan.matchup);
    let second_engineer = !plan.smart_macro
        || infantry >= crate::ai_spending::LINE_BEFORE_ENGINEERS
        || tanks + destroyers > 0;
    if engineers < 2 && infantry >= 2 && second_engineer {
        ladder.push((SquadRole::Pioneer, false));
    }
    if counters.is_some() {
        // Light vehicles harass infantry: an AT gun answers early.
        if counter.light_vehicles >= 1 && unlocked(SquadRole::AtGun) && at < 1 {
            ladder.push((SquadRole::AtGun, true));
        }
        // Snipers: a scout car runs them down, else a sniper duels them.
        if counter.snipers >= 1 {
            if unlocked(SquadRole::ScoutVehicle)
                && !plan.no_carrier
                && count_with_queue(obs, SquadRole::ScoutVehicle) < 1
            {
                ladder.push((SquadRole::ScoutVehicle, true));
            } else if unlocked(SquadRole::Sniper) && count_with_queue(obs, SquadRole::Sniper) < 1 {
                ladder.push((SquadRole::Sniper, false));
            }
        }
        // MG spam: a mortar shells them out.
        if counter.machine_guns >= 2
            && unlocked(SquadRole::Mortar)
            && count_with_queue(obs, SquadRole::Mortar) < 1
        {
            ladder.push((SquadRole::Mortar, true));
        }
        // Armor: a second AT gun and a tank destroyer.
        if counter.armor() >= 2 || counter.heavy_armor >= 1 {
            if unlocked(SquadRole::AtGun) && at < 2 {
                ladder.push((SquadRole::AtGun, true));
            }
            if unlocked(SquadRole::TankDestroyer) && destroyers < 1 {
                ladder.push((SquadRole::TankDestroyer, true));
            }
        }
    }
    if want_tank {
        ladder.push((SquadRole::LightTank, true));
    }
    // Level 10+: while the tank building is still out of reach, an assault gun or tank
    // destroyer that is already unlocked is the first armor (SU-76, StuG, M8, AEC, JPz IV).
    let armor_now = tanks + destroyers + count_with_queue(obs, SquadRole::AssaultGun);
    if plan.smart_macro && !unlocked(SquadRole::LightTank) && armor_now == 0 {
        if unlocked(SquadRole::AssaultGun) {
            ladder.push((SquadRole::AssaultGun, true));
        } else if unlocked(SquadRole::TankDestroyer) {
            ladder.push((SquadRole::TankDestroyer, true));
        }
    }
    // Panzergrenadiers (after Battle Phase 1) and Obersoldaten stiffen the German line.
    if matches!(obs.faction, Some(Faction::Wehrmacht | Faction::Okw))
        && unlocked(SquadRole::EliteInfantry)
        && elite < 1
        && infantry >= 2
    {
        ladder.push((SquadRole::EliteInfantry, false));
    }
    if enemy_armor && unlocked(SquadRole::TankDestroyer) && destroyers < 1 {
        ladder.push((SquadRole::TankDestroyer, true));
    }
    if let Some(role) = directive.preferred_build
        && unlocked(role)
    {
        ladder.push((role, false));
    }
    if line_ready && infantry < 4 && obs.resources.manpower >= 700.0 && at >= 1 {
        ladder.push((SquadRole::LineInfantry, false));
    }
    if plan.smart_macro {
        // A real army: the goal's spare manpower keeps the line growing.
        if line_ready && infantry < 5 + plan.extra_infantry {
            ladder.push((SquadRole::LineInfantry, false));
        }
        if unlocked(SquadRole::MachineGun) && mg < 2 && infantry >= 3 {
            ladder.push((SquadRole::MachineGun, false));
        }
        if unlocked(SquadRole::AtGun) && at < 2 && mid_game && (enemy_armor || counter.armor() >= 1)
        {
            ladder.push((SquadRole::AtGun, false));
        }
        if unlocked(SquadRole::EliteInfantry) && elite < 2 && infantry >= 3 {
            ladder.push((SquadRole::EliteInfantry, false));
        }
    }
    // Only roles the army can train now: a locked role (British Royal Engineers before the
    // Platoon Command Post) was picked first, refused by the sim, and starved every role
    // after it on the ladder (Milestone 29 soak).
    let (gm, gu, gf) = plan.goal;
    for (role, core) in ladder {
        if !unlocked(role) || !pop_ok(obs, role) {
            continue;
        }
        if afford(obs, role) {
            // Rocket artillery that is not core does not take the fuel of the second tank.
            let at_once = core || (role.is_vehicle() && role != SquadRole::RocketArtillery);
            if ARMOR_ROLES.contains(&role) || (at_once && !plan.hold_mp) {
                return Some(role);
            }
            // A non-core unit must leave the tech step or tank being saved for affordable.
            let (mp, mun, fuel) = unit_cost(obs, role);
            let spare = if plan.smart_macro && !armor_awaited(obs) {
                // Level 10+: only the resources the unit spends must leave the goal whole;
                // a manpower-only squad does not wait on the goal's fuel.
                let r = &obs.resources;
                (mp <= 0.0 || r.manpower >= mp + gm + 50.0)
                    && (mun <= 0.0 || r.munitions >= mun + gu)
                    && (fuel <= 0.0 || r.fuel >= fuel + gf)
            } else {
                can_afford(obs, mp + gm + 50.0, mun + gu, fuel + gf)
            };
            if spare {
                return Some(role);
            }
            continue;
        }
        // Bank for armor: nothing cheaper further down the ladder is bought meanwhile.
        // Level 10+ banks only once the fuel is in; until then manpower the goal leaves
        // spare still trains the army.
        if matches!(
            role,
            SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
        ) {
            let fuel = armor_fuel(obs, role);
            if !plan.smart_macro || obs.resources.fuel >= fuel {
                return None;
            }
        }
    }
    None
}

/// Fuel the AI must hold for one `role` vehicle: its price, or the Panzer IV's 120 when the
/// price is unknown.
fn armor_fuel(obs: &PlayerObservation, role: SquadRole) -> f32 {
    if obs.role_costs.iter().any(|c| c.0 == role) {
        return unit_cost(obs, role).2;
    }
    let fuel = role_cost(role).2;
    if role == SquadRole::LightTank {
        fuel.max(120.0)
    } else {
        fuel
    }
}

/// The first armor the ladder buys: a tank once unlocked, else an assault gun, else a
/// tank destroyer.
fn first_armor_role(obs: &PlayerObservation) -> Option<SquadRole> {
    ARMOR_ROLES
        .into_iter()
        .find(|&r| role_unlocked_by_buildings(obs, r))
}

const ARMOR_ROLES: [SquadRole; 3] = [
    SquadRole::LightTank,
    SquadRole::AssaultGun,
    SquadRole::TankDestroyer,
];

/// Armor is unlocked but none is fielded or queued yet.
fn armor_awaited(obs: &PlayerObservation) -> bool {
    !ARMOR_ROLES.iter().any(|r| count_with_queue(obs, *r) > 0)
        && ARMOR_ROLES
            .iter()
            .any(|&r| role_unlocked_by_buildings(obs, r))
}

/// Soviet and British line infantry wait for the first tier building before the AI spends
/// on them (the established opening); the other armies train it where it is unlocked.
/// British Infantry Sections come from the HQ itself. The Platoon Command Post needs 30
/// fuel, and fuel needs held points, so a British army with one section must train a
/// second (or spend a manpower float) at the HQ instead of waiting on the research: the
/// M29 soak caught a British AI sitting on 800 MP with one squad for three minutes.
fn british_hq_sections(obs: &PlayerObservation, infantry: usize) -> bool {
    obs.faction == Some(Faction::British) && (infantry < 2 || obs.resources.manpower >= 400.0)
}

fn infantry_at_hq(obs: &PlayerObservation) -> bool {
    !matches!(obs.faction, None | Some(Faction::Soviet | Faction::British))
}

/// Whether `role`'s default unit is unlocked for the observing army: its building (by the
/// army's retail roster, [`SimWorld::required_building_for_role`]) is up and any faction
/// tech it needs is done.
fn role_unlocked_by_buildings(obs: &PlayerObservation, role: SquadRole) -> bool {
    let faction = obs.faction.unwrap_or(Faction::Soviet);
    if let Some(tech) = SimWorld::required_tech_for_role(faction, role)
        && !obs.faction_techs.contains(&tech)
    {
        return false;
    }
    if let Some(tech) = SimWorld::required_building_tech_for_role(faction, role)
        && !obs.building_techs.contains(&tech)
    {
        return false;
    }
    if needs_truck_headquarters(faction, role)
        && !SWS_HEADQUARTERS.iter().any(|k| obs.built_structures.contains(k))
    {
        return false;
    }
    match SimWorld::required_building_for_role(faction, role) {
        BuildingKind::Hq => true,
        kind => obs.built_structures.contains(&kind),
    }
}

/// The base-building researches the AI takes, in order, per army. The British pick Hammer
/// (armor) when aggressive and Anvil (Churchill, 25-pounder, Heavy Engineers) otherwise.
fn base_tech_priority(faction: Faction, aggression: f32) -> Vec<BuildingTech> {
    use BuildingTech as T;
    match faction {
        Faction::Soviet => vec![
            T::SovietGrenadePackage,
            T::SovietFieldInfirmary,
            T::SovietMobilizeReserves,
        ],
        Faction::UsForces => vec![T::UsfMechanizedPlatoon, T::UsfMechanizedCompany],
        Faction::Okw => vec![
            T::OkwBattlegroupMedics,
            T::OkwBattlegroupMechanized,
            T::OkwPanzerAuthorization,
            T::OkwRepairPioneers,
            T::OkwRetreatPoint,
        ],
        Faction::British => {
            let spec = if aggression >= 0.5 {
                T::BritishHammerSpec
            } else {
                T::BritishAnvilSpec
            };
            vec![
                T::BritishMillsBomb,
                T::BritishAecRequisition,
                T::BritishBolsterSquads,
                spec,
                T::BritishWeaponRacks,
                T::BritishBoforsRequisition,
            ]
        }
        Faction::Wehrmacht => Vec::new(),
    }
}

/// Buy the first commander-granted squad upgrade on offer when munitions allow and a
/// grenade's worth stays back.
fn commander_upgrade_purchase(
    ai: &TacticalAiController,
    obs: &PlayerObservation,
) -> Option<SimCommand> {
    let &(squad_id, upgrade) = obs.commander_upgrades_available.first()?;
    let role = obs.own_squads.iter().find(|s| s.id == squad_id)?.role;
    let (mp, mun, fuel) = upgrade.cost_for_role(role);
    ai.keeps_goal(obs, mp + 60.0, mun + 30.0, fuel)
        .then_some(SimCommand::UpgradeSquadCommander { squad_id, upgrade })
}

/// One step of an army's tech path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TechStep {
    Build(BuildingKind),
    Research(FactionTech),
}

/// The order the AI techs up in, per army (retail tech trees).
pub(crate) fn tech_path(faction: Faction) -> Vec<TechStep> {
    use BuildingKind as B;
    use TechStep::{Build, Research};
    match faction {
        Faction::Wehrmacht => vec![
            Build(B::Barracks),
            Research(FactionTech::BattlePhase1),
            Build(B::SupportDepot),
            Research(FactionTech::BattlePhase2),
            Build(B::MotorPool),
            Research(FactionTech::BattlePhase3),
            Build(B::TankDepot),
        ],
        // BUG-454 (M79): armor first; the grenade package waits for the Motor Pool.
        Faction::UsForces => vec![
            Build(B::Barracks),
            Build(B::SupportDepot),
            Build(B::MotorPool),
            Research(FactionTech::UsfGrenades),
            Research(FactionTech::UsfWeaponRacks),
        ],
        Faction::Okw => vec![
            Build(B::Barracks),
            Build(B::SupportDepot),
            Build(B::MotorPool),
        ],
        Faction::Soviet => vec![
            Build(B::Barracks),
            Build(B::SupportDepot),
            Build(B::MotorPool),
            Build(B::TankDepot),
        ],
        Faction::British => vec![Build(B::Barracks), Build(B::MotorPool)],
    }
}

/// Fielded plus queued squads of `role` (Milestone 35: a unit still training counts, so
/// the AI no longer orders a second AT gun while the first is in the queue).
pub(crate) fn count_with_queue(obs: &PlayerObservation, role: SquadRole) -> usize {
    count_role(obs, role) + obs.queued_roles.iter().filter(|r| **r == role).count()
}

/// Gate cost `(manpower, munitions, fuel)` the AI uses for one tank (a Panzer IV is
/// 360 MP / 120 fuel; see [`afford`]).
pub const AI_TANK_SAVINGS: (f32, f32, f32) = (360.0, 0.0, 120.0);

/// What the AI is saving for (Milestone 35): the next unfinished step of its tech path,
/// else its first two tanks once the tank building is up. Commander call-ins, side
/// research, squad upgrades, caches and units beyond the core army leave this much in the
/// bank. Before, every one of them spent first: in JD's Langres replay the Wehrmacht AI put
/// 360 fuel into commander call-ins and never held the 105 fuel Battle Phase 2 costs, so no
/// army ever built a tank.
pub fn savings_goal(obs: &PlayerObservation) -> (f32, f32, f32) {
    savings_goal_on(obs, obs.faction.map(tech_path).unwrap_or_default())
}

/// [`savings_goal`] along the tech path `path`.
fn savings_goal_on(obs: &PlayerObservation, path: Vec<TechStep>) -> (f32, f32, f32) {
    let Some(faction) = obs.faction else {
        return (0.0, 0.0, 0.0);
    };
    for step in path {
        match step {
            TechStep::Build(kind) => {
                if obs.built_structures.contains(&kind) {
                    continue;
                }
                if obs.build_sites.iter().any(|s| s.kind == kind)
                    || obs.sws_in_transit.iter().any(|(_, k)| *k == kind)
                {
                    // Already paid for; the next step waits on it.
                    return (0.0, 0.0, 0.0);
                }
                return match faction {
                    Faction::UsForces => {
                        BuildingTech::usf_activation_for(kind).map_or((0.0, 0.0, 0.0), |t| t.cost())
                    }
                    Faction::British => {
                        let platoon_up = obs.built_structures.contains(&BuildingKind::Barracks)
                            || obs.built_structures.contains(&BuildingKind::SupportDepot);
                        let up = if platoon_up
                            && matches!(kind, BuildingKind::MotorPool | BuildingKind::TankDepot)
                        {
                            TechUpgrade::BritishCompanyPost
                        } else {
                            TechUpgrade::BritishPlatoonPost
                        };
                        up.cost_for_faction(Faction::British)
                    }
                    _ => {
                        let (mp, fuel) = base_building_price(faction, kind);
                        (mp, 0.0, fuel)
                    }
                };
            }
            TechStep::Research(tech) => {
                if obs.faction_techs.contains(&tech) {
                    continue;
                }
                if obs.faction_techs_researching.contains(&tech) {
                    return (0.0, 0.0, 0.0);
                }
                return tech.cost();
            }
        }
    }
    if role_unlocked_by_buildings(obs, SquadRole::LightTank)
        && count_with_queue(obs, SquadRole::LightTank) < 2
    {
        return AI_TANK_SAVINGS;
    }
    (0.0, 0.0, 0.0)
}

/// What `role` costs the observing army: its build-menu price when the observation carries
/// one (Milestone 45), else the generic [`role_cost`].
pub(crate) fn unit_cost(obs: &PlayerObservation, role: SquadRole) -> (f32, f32, f32) {
    obs.role_costs
        .iter()
        .find(|c| c.0 == role)
        .map_or_else(|| role_cost(role), |c| (c.1, c.2, c.3))
}

fn afford(obs: &PlayerObservation, role: SquadRole) -> bool {
    if obs.role_costs.iter().any(|c| c.0 == role) {
        // The real price is known: no guessing at the expensive end.
        let (mp, mun, fuel) = unit_cost(obs, role);
        return obs.resources.manpower >= mp + 20.0
            && obs.resources.munitions >= mun
            && obs.resources.fuel >= fuel;
    }
    let (mp, mun, fuel) = role_cost(role);
    let (mp, fuel) = match role {
        // Blueprint costs differ by army. Gate on the expensive end so a failed
        // Produce does not consume the only build slot (Panzer IV is 360/120).
        SquadRole::LightTank => (mp.max(360.0), fuel.max(120.0)),
        SquadRole::MachineGun => (mp.max(270.0), fuel),
        SquadRole::Pioneer => (mp.max(210.0), fuel),
        SquadRole::LineInfantry => (mp.max(260.0), fuel),
        SquadRole::AtGun => (mp.max(320.0), fuel),
        _ => (mp, fuel),
    };
    obs.resources.manpower >= mp + 50.0
        && obs.resources.munitions >= mun
        && obs.resources.fuel >= fuel
}

pub(crate) fn pop_ok(obs: &PlayerObservation, role: SquadRole) -> bool {
    let need = match role {
        SquadRole::Pioneer | SquadRole::ScoutVehicle => 6,
        // The infantry gun of the Oberkommando West.
        SquadRole::Mortar => 7,
        SquadRole::LineInfantry
        | SquadRole::EliteInfantry
        | SquadRole::MachineGun
        | SquadRole::AtGun
        | SquadRole::Halftrack => 8,
        SquadRole::Sniper => 9,
        SquadRole::AssaultGun => 11,
        // One the sim refuses for want of room is asked for again and again, and nothing
        // below it is trained meanwhile.
        SquadRole::RocketArtillery => 12,
        SquadRole::LightTank | SquadRole::TankDestroyer => 16,
    };
    obs.popcap_used.saturating_add(need) <= obs.popcap_max
}

fn repair_pass(
    obs: &PlayerObservation,
    engineers: &mut Vec<usize>,
    tanks: &[usize],
    cmds: &mut Vec<SimCommand>,
    reserved: &mut Vec<u32>,
    wanted: &dyn Fn(&crate::ObservedSquad) -> bool,
) {
    for &tidx in tanks {
        if engineers.is_empty() {
            break;
        }
        let tank = &obs.own_squads[tidx];
        if !wanted(tank) {
            continue;
        }
        if tank.hp_ratio >= 0.95 {
            continue;
        }
        let already = cmds.iter().any(|cmd| {
            matches!(
                cmd,
                SimCommand::RepairVehicle { target_squad_id, .. } if *target_squad_id == tank.id
            )
        });
        if already {
            continue;
        }
        let best = engineers
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = dist_sq(obs.own_squads[**a].x, obs.own_squads[**a].z, tank.x, tank.z);
                let db = dist_sq(obs.own_squads[**b].x, obs.own_squads[**b].z, tank.x, tank.z);
                da.total_cmp(&db)
                    .then(obs.own_squads[**a].id.cmp(&obs.own_squads[**b].id))
            })
            .map(|(i, _)| i);
        if let Some(i) = best {
            let idx = engineers.remove(i);
            let eng = &obs.own_squads[idx];
            reserved.push(eng.id);
            cmds.push(SimCommand::RepairVehicle {
                squad_id: eng.id,
                target_squad_id: tank.id,
            });
        }
    }
}

/// One ordered opening action. Retail replays collapse onto these sim commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiBuildAction {
    Build(BuildingKind),
    Train(SquadRole),
    TrainVariant(UnitVariant),
    Research(TechUpgrade),
    Upgrade(SquadUpgrade),
    /// HQ faction tech: Wehrmacht Battle Phases, US Forces Weapon Racks / Grenade Package.
    ResearchFaction(FactionTech),
}

/// A timed step in a player's opening. `median_secs` is seconds from match start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiBuildStep {
    pub median_secs: f32,
    pub action: AiBuildAction,
}

/// An opening for one faction, learned from retail replays and credited to one of the
/// curated generals ([`crate::ai_personas`]); the recorded player's name is never kept.
#[derive(Debug, Clone, PartialEq)]
pub struct AiArchetype {
    pub id: String,
    pub player_name: String,
    pub faction: Faction,
    pub games: u32,
    pub steps: Vec<AiBuildStep>,
    /// Retail commander `server_id` the player took into their replays, when it is one of
    /// this army's 67 retail commanders.
    pub commander: Option<u32>,
    /// Retail intel bulletin `server_id`s the player equipped.
    pub bulletins: Vec<u32>,
}

impl AiArchetype {
    /// The loadout this player brings: their commander first, then the army's base
    /// commanders, and their bulletins. `None` when the replays recorded no commander.
    #[allow(
        clippy::type_complexity,
        reason = "tuple result, destructured at its few call sites"
    )]
    pub fn retail_loadout(&self) -> Option<([Option<u32>; 3], [Option<u32>; 3])> {
        let id = self.commander?;
        let mut commanders = [Some(id), None, None];
        let mut next = 1;
        for base in self.faction.default_retail_commanders() {
            if next < 3 && base != id {
                commanders[next] = Some(base);
                next += 1;
            }
        }
        let mut bulletins = [None; 3];
        for (slot, b) in self.bulletins.iter().take(3).enumerate() {
            bulletins[slot] = Some(*b);
        }
        Some((commanders, bulletins))
    }
}

/// In-flight opening command. The next observation says whether the sim accepted it.
#[derive(Debug, Clone)]
struct OpeningHold {
    index: usize,
    tick: u64,
    mp_before: f32,
    mun_before: f32,
    fuel_before: f32,
    need_mp: f32,
    need_mun: f32,
    need_fuel: f32,
    building: Option<BuildingKind>,
}

const OPENING_REJECTS: u8 = 12;

enum StructIssue {
    /// `kind` was queued this decision.
    Issued(BuildingKind),
    /// Waiting on a site, a prerequisite, or resources. Do not count a rejection.
    Waiting,
}

impl TacticalAiController {
    /// Follow the archetype opening. `true` means the script still owns production.
    fn script_opening(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        reserved: &mut Vec<u32>,
    ) -> bool {
        let Some(arch) = self.archetype.clone() else {
            return false;
        };
        if arch.steps.is_empty() {
            return false;
        }
        let faction = arch.faction;
        let steps = arch.steps;
        for _ in 0..=steps.len() {
            if let Some(hold) = self.opening_hold.take() {
                if hold.tick == obs.tick {
                    self.opening_hold = Some(hold);
                    return true;
                }
                if hold_landed(obs, &hold) {
                    self.opening_index = hold.index.saturating_add(1);
                    self.opening_rejects = 0;
                } else {
                    self.opening_rejects = self.opening_rejects.saturating_add(1);
                }
            }
            if self.opening_index >= steps.len() {
                return false;
            }
            if self.opening_rejects >= OPENING_REJECTS {
                self.opening_index += 1;
                self.opening_rejects = 0;
                continue;
            }
            let step = steps[self.opening_index];
            if !step_due(obs.tick, step.median_secs) {
                return true;
            }
            match step.action {
                AiBuildAction::Build(kind) => {
                    if building_present(obs, kind) {
                        self.opening_index += 1;
                        self.opening_rejects = 0;
                        continue;
                    }
                    match issue_structure(obs, kind, cmds, reserved, &self.failed_sites, &self.m86)
                    {
                        StructIssue::Issued(built) if built == kind => {
                            self.arm_building_hold(obs, kind);
                            return true;
                        }
                        StructIssue::Issued(_) | StructIssue::Waiting => return true,
                    }
                }
                action => {
                    if let Some(producer) = action_producer(faction, action)
                        && !obs.built_structures.contains(&producer)
                    {
                        let _ = issue_structure(
                            obs,
                            producer,
                            cmds,
                            reserved,
                            &self.failed_sites,
                            &self.m86,
                        );
                        return true;
                    }
                    if let AiBuildAction::Upgrade(upgrade) = action
                        && upgrade_target(obs, upgrade).is_none()
                    {
                        return true;
                    }
                    let (mp, mun, fuel) = action_cost(faction, action);
                    if !can_afford(obs, mp, mun, fuel) {
                        return true;
                    }
                    if !push_action(obs, action, cmds) {
                        return true;
                    }
                    self.arm_spend_hold(obs, mp, mun, fuel);
                    return true;
                }
            }
        }
        self.opening_index < steps.len()
    }

    fn arm_building_hold(&mut self, obs: &PlayerObservation, kind: BuildingKind) {
        self.opening_hold = Some(OpeningHold {
            index: self.opening_index,
            tick: obs.tick,
            mp_before: obs.resources.manpower,
            mun_before: obs.resources.munitions,
            fuel_before: obs.resources.fuel,
            need_mp: 0.0,
            need_mun: 0.0,
            need_fuel: 0.0,
            building: Some(kind),
        });
    }

    fn arm_spend_hold(&mut self, obs: &PlayerObservation, mp: f32, mun: f32, fuel: f32) {
        self.opening_hold = Some(OpeningHold {
            index: self.opening_index,
            tick: obs.tick,
            mp_before: obs.resources.manpower,
            mun_before: obs.resources.munitions,
            fuel_before: obs.resources.fuel,
            need_mp: mp,
            need_mun: mun,
            need_fuel: fuel,
            building: None,
        });
    }
}

fn step_due(tick: u64, median_secs: f32) -> bool {
    let due = (median_secs.max(0.0) * crate::SIM_TICK_HZ as f32).round() as u64;
    tick.saturating_add(u64::from(crate::SIM_TICK_HZ) * 2) >= due
}

fn building_present(obs: &PlayerObservation, kind: BuildingKind) -> bool {
    let kind = army_building(obs.faction.unwrap_or(Faction::Soviet), kind);
    obs.built_structures.contains(&kind) || obs.build_sites.iter().any(|site| site.kind == kind)
}

/// The building `faction` actually places for `kind`: US Forces and OKW have no Tank Depot,
/// their top tier is the Motor Pool slot (Battalion / Schwerer Panzer HQ).
fn army_building(faction: Faction, kind: BuildingKind) -> BuildingKind {
    if kind == BuildingKind::TankDepot
        && !faction_builds(faction, kind)
        && faction != Faction::British
    {
        BuildingKind::MotorPool
    } else {
        kind
    }
}

fn missing_prereq(obs: &PlayerObservation, kind: BuildingKind) -> Option<BuildingKind> {
    match kind {
        BuildingKind::MotorPool => {
            if obs.built_structures.contains(&BuildingKind::Barracks)
                || obs.built_structures.contains(&BuildingKind::SupportDepot)
            {
                None
            } else {
                Some(BuildingKind::Barracks)
            }
        }
        BuildingKind::TankDepot => {
            if obs.built_structures.contains(&BuildingKind::MotorPool) {
                None
            } else {
                Some(BuildingKind::MotorPool)
            }
        }
        _ => None,
    }
}

/// Where the AI puts a new `kind` building: its preferred spot in front of the HQ when that
/// is clear, else the first clear spot on rings spiralling out from the HQ (front first).
/// Uses the sim's own placement rule ([`placement_is_clear`]) so the order is never
/// rejected for stacking. `None` when no ring has room.
#[cfg(test)]
pub(crate) fn structure_site(obs: &PlayerObservation, kind: BuildingKind) -> Option<(f32, f32)> {
    structure_site_avoiding(obs, kind, &[])
}

/// [`structure_site`], skipping spots the sim already refused (`avoid`, within 3 m).
pub(crate) fn structure_site_avoiding(
    obs: &PlayerObservation,
    kind: BuildingKind,
    avoid: &[(f32, f32)],
) -> Option<(f32, f32)> {
    let footprint = building_obstacle_radius(kind);
    let near = |list: &[(f32, f32)], x: f32, z: f32, r: f32| {
        list.iter().any(|&(ax, az)| dist_sq(ax, az, x, z) < r * r)
    };
    let clear = |x: f32, z: f32| {
        placement_is_clear(
            x,
            z,
            footprint,
            obs.battlefield(),
            &obs.placement_obstacles,
        ) && !near(avoid, x, z, 3.0)
            && !near(&obs.sites_outside_base, x, z, 0.5)
    };
    std::iter::once(preferred_structure_site(
        obs.hq,
        obs.team,
        obs.player_id,
        kind,
    ))
    .chain(spiral_structure_sites(obs.hq, obs.team, obs.player_id))
    .find(|&(x, z)| clear(x, z))
}

/// The way out of a base: the map axis pointing from its HQ toward the middle of the map.
/// Either team may start on any side (BUG-292).
fn base_front(hq: (f32, f32)) -> (f32, f32) {
    if hq.0.abs() >= hq.1.abs() {
        (if hq.0 <= 0.0 { 1.0 } else { -1.0 }, 0.0)
    } else {
        (0.0, if hq.1 <= 0.0 { 1.0 } else { -1.0 })
    }
}

/// The AI's first choice for `kind`: two rows in front of the HQ.
fn preferred_structure_site(
    hq: (f32, f32),
    team: crate::TeamId,
    player_id: crate::PlayerId,
    kind: BuildingKind,
) -> (f32, f32) {
    let (fx, fz) = base_front(hq);
    let lateral = (player_id as f32 - team as f32) * 8.0;
    let (along, across) = match kind {
        BuildingKind::Barracks => (16.0, -12.0),
        BuildingKind::SupportDepot => (16.0, 12.0),
        BuildingKind::MotorPool => (30.0, -12.0),
        BuildingKind::TankDepot => (30.0, 12.0),
        _ => (14.0, 0.0),
    };
    let across = across + lateral;
    (
        hq.0 + fx * along + fz.abs() * across,
        hq.1 + fz * along + fx.abs() * across,
    )
}

/// Rings 14 m apart round the HQ, 12 to 24 spots each, starting toward the enemy side.
fn spiral_structure_sites(
    hq: (f32, f32),
    team: crate::TeamId,
    player_id: crate::PlayerId,
) -> Vec<(f32, f32)> {
    let lateral = (player_id as f32 - team as f32) * 8.0;
    let (fx, fz) = base_front(hq);
    let front = fz.patan2(fx);
    let mut out = Vec::new();
    for ring in 1..=6 {
        let radius = 14.0 * ring as f32;
        let spots = 12 * ring.min(2);
        for k in 0..spots {
            // Alternate left and right of straight ahead: 0, +1, -1, +2, -2, ...
            let step = ((k + 1) / 2) as f32 * if k % 2 == 1 { 1.0 } else { -1.0 };
            let ang = front + step * std::f32::consts::TAU / spots as f32;
            let side = lateral * 0.5;
            out.push((
                hq.0 + ang.pcos() * radius + fz.abs() * side,
                hq.1 + ang.psin() * radius + fx.abs() * side,
            ));
        }
    }
    out
}

/// Every site [`structure_site_avoiding`] may pick for any base building.
pub(crate) fn structure_site_candidates(
    hq: (f32, f32),
    team: crate::TeamId,
    player_id: crate::PlayerId,
) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = [
        BuildingKind::Barracks,
        BuildingKind::SupportDepot,
        BuildingKind::MotorPool,
        BuildingKind::TankDepot,
    ]
    .into_iter()
    .map(|kind| preferred_structure_site(hq, team, player_id, kind))
    .collect();
    out.extend(spiral_structure_sites(hq, team, player_id));
    out
}

fn issue_structure(
    obs: &PlayerObservation,
    kind: BuildingKind,
    cmds: &mut Vec<SimCommand>,
    reserved: &mut Vec<u32>,
    avoid: &[(f32, f32)],
    m86: &crate::ai_ladder::AiM86,
) -> StructIssue {
    let faction = obs.faction.unwrap_or(Faction::Soviet);
    let mut target = army_building(faction, kind);
    for _ in 0..4 {
        if obs.built_structures.contains(&target) {
            return StructIssue::Waiting;
        }
        if let Some(prereq) = missing_prereq(obs, target) {
            target = prereq;
            continue;
        }
        break;
    }
    if building_present(obs, target) {
        return StructIssue::Waiting;
    }
    // Wehrmacht tiers wait on their Battle Phase: research the first one missing.
    if let Some(tech) = building_required_tech(faction, target)
        && !obs.faction_techs.contains(&tech)
    {
        let mut first = tech;
        while let Some(pre) = first.prerequisite() {
            if obs.faction_techs.contains(&pre) {
                break;
            }
            first = pre;
        }
        if obs.faction_techs_researching.is_empty() {
            let (mp, mun, fuel) = first.cost();
            if can_afford(obs, mp, mun, fuel) {
                cmds.push(SimCommand::ResearchFactionTech { tech: first });
            }
        }
        return StructIssue::Waiting;
    }
    if faction == Faction::British {
        // British players research the Platoon / Company Command Post at the HQ.
        return match british_post_research(obs, target) {
            Some(cmd) => {
                cmds.push(cmd);
                StructIssue::Issued(target)
            }
            None => StructIssue::Waiting,
        };
    }
    if faction == Faction::UsForces {
        // US Forces players activate the Platoon / Company / Battalion Command at the HQ.
        return match usf_post_research(obs, target) {
            Some(cmd) => {
                cmds.push(cmd);
                StructIssue::Issued(target)
            }
            None => StructIssue::Waiting,
        };
    }
    let (mp, fuel) = base_building_price(faction, target);
    if !obs.sws_in_transit.is_empty() {
        // One sWS truck at a time.
        return StructIssue::Waiting;
    }
    if obs.resources.manpower < mp || obs.resources.fuel < fuel {
        return StructIssue::Waiting;
    }
    let site = (m86.truck_site(obs, target, avoid))
        .or_else(|| structure_site_avoiding(obs, target, avoid));
    let Some((x, z)) = site else {
        return StructIssue::Waiting;
    };
    cmds.push(SimCommand::BuildStructure { kind: target, x, z });
    for squad in &obs.own_squads {
        if squad.role == SquadRole::Pioneer && !squad.retreating && !reserved.contains(&squad.id) {
            reserved.push(squad.id);
        }
    }
    StructIssue::Issued(target)
}

/// The US Forces HQ activation that raises `kind` (Lieutenant, Captain, Major), when the sim
/// offers it and it is affordable. The Battalion Command needs a post and its mechanized
/// unlock first, so a Motor Pool request takes whichever step is missing.
fn usf_post_research(obs: &PlayerObservation, kind: BuildingKind) -> Option<SimCommand> {
    use BuildingTech as T;
    let mut tech = BuildingTech::usf_activation_for(kind)?;
    // Milestone 57 (BUG-126): the Major needs one post plus its mechanized unlock (or both
    // posts); take the cheapest missing step of the Lieutenant line.
    if tech == T::UsfActivateBattalion
        && !crate::base::usf_base::usf_major_requirement_met(|t| obs.building_techs.contains(&t))
    {
        let has = |t: T| obs.building_techs.contains(&t);
        tech = if has(T::UsfActivatePlatoon) {
            T::UsfMechanizedPlatoon
        } else if has(T::UsfActivateCompany) {
            T::UsfMechanizedCompany
        } else {
            T::UsfActivatePlatoon
        };
    }
    if !obs.building_techs_researching.is_empty() || !obs.building_techs_available.contains(&tech) {
        return None;
    }
    Some(SimCommand::ResearchBuildingTech { tech })
}

/// The British HQ research that raises `kind`: the Platoon Command Post (Barracks, Support
/// Depot cards) or the Company Command Post (Motor Pool, Tank Depot cards), when affordable.
/// The Company Post needs the Platoon Post first.
fn british_post_research(obs: &PlayerObservation, kind: BuildingKind) -> Option<SimCommand> {
    let platoon_up = obs.built_structures.contains(&BuildingKind::Barracks)
        || obs.built_structures.contains(&BuildingKind::SupportDepot);
    let upgrade = match kind {
        BuildingKind::Barracks | BuildingKind::SupportDepot => TechUpgrade::BritishPlatoonPost,
        BuildingKind::MotorPool | BuildingKind::TankDepot if platoon_up => {
            TechUpgrade::BritishCompanyPost
        }
        BuildingKind::MotorPool | BuildingKind::TankDepot => TechUpgrade::BritishPlatoonPost,
        BuildingKind::Hq | BuildingKind::BaseBunker => return None,
    };
    let (mp, mun, fuel) = upgrade.cost_for_faction(Faction::British);
    can_afford(obs, mp, mun, fuel).then_some(SimCommand::ResearchUpgrade { upgrade })
}

fn action_producer(faction: Faction, action: AiBuildAction) -> Option<BuildingKind> {
    match action {
        AiBuildAction::Train(role) => {
            let required = SimWorld::required_building_for_role(faction, role);
            if required == BuildingKind::Hq {
                None
            } else {
                Some(required)
            }
        }
        AiBuildAction::TrainVariant(variant) => Some(variant.building()),
        AiBuildAction::Upgrade(SquadUpgrade::SevenMan) => Some(BuildingKind::TankDepot),
        _ => None,
    }
}

fn action_cost(faction: Faction, action: AiBuildAction) -> (f32, f32, f32) {
    match action {
        AiBuildAction::Build(kind) => {
            let (mp, fuel) = base_building_price(faction, kind);
            (mp, 0.0, fuel)
        }
        AiBuildAction::Train(role) => role_cost(role),
        AiBuildAction::TrainVariant(UnitVariant::T70) => (260.0, 0.0, 70.0),
        AiBuildAction::Research(upgrade) => upgrade.cost_for_faction(faction),
        AiBuildAction::Upgrade(upgrade) => upgrade.cost(),
        AiBuildAction::ResearchFaction(tech) => tech.cost(),
    }
}

fn can_afford(obs: &PlayerObservation, mp: f32, mun: f32, fuel: f32) -> bool {
    obs.resources.manpower >= mp && obs.resources.munitions >= mun && obs.resources.fuel >= fuel
}

fn push_action(obs: &PlayerObservation, action: AiBuildAction, cmds: &mut Vec<SimCommand>) -> bool {
    match action {
        AiBuildAction::Train(role) => cmds.push(SimCommand::Produce { role }),
        AiBuildAction::TrainVariant(variant) => cmds.push(SimCommand::ProduceVariant { variant }),
        AiBuildAction::Research(upgrade) => {
            let faction = obs.faction.unwrap_or(Faction::Soviet);
            match BuildingTech::from_tech_upgrade(upgrade, faction) {
                Some(_) => cmds.push(SimCommand::ResearchUpgrade { upgrade }),
                // OKW medics sit on the Battlegroup HQ, not the Headquarters.
                None if upgrade == TechUpgrade::FieldMedics && faction == Faction::Okw => {
                    let tech = BuildingTech::OkwBattlegroupMedics;
                    if !obs.building_techs_available.contains(&tech) {
                        return false;
                    }
                    cmds.push(SimCommand::ResearchBuildingTech { tech });
                }
                None => return false,
            }
        }
        AiBuildAction::ResearchFaction(tech) => {
            if obs.faction_techs.contains(&tech) || !obs.faction_techs_researching.is_empty() {
                return false;
            }
            cmds.push(SimCommand::ResearchFactionTech { tech });
        }
        AiBuildAction::Upgrade(upgrade) => {
            let Some(squad_id) = upgrade_target(obs, upgrade) else {
                return false;
            };
            cmds.push(SimCommand::UpgradeSquad { squad_id, upgrade });
        }
        AiBuildAction::Build(_) => return false,
    }
    true
}

fn upgrade_target(obs: &PlayerObservation, upgrade: SquadUpgrade) -> Option<u32> {
    let roles: &[SquadRole] = match upgrade {
        SquadUpgrade::Ptrs | SquadUpgrade::Dp28 => &[SquadRole::EliteInfantry],
        SquadUpgrade::Panzerschreck => &[SquadRole::EliteInfantry, SquadRole::Pioneer],
        SquadUpgrade::Bazooka => &[SquadRole::LineInfantry, SquadRole::Pioneer],
        SquadUpgrade::MineSweeper | SquadUpgrade::Flamethrower => &[SquadRole::Pioneer],
        SquadUpgrade::QuadFifty => &[SquadRole::Halftrack],
        SquadUpgrade::Mg42Lmg
        | SquadUpgrade::Bar
        | SquadUpgrade::Stg44
        | SquadUpgrade::Bren
        | SquadUpgrade::Piat
        | SquadUpgrade::SevenMan => &[SquadRole::LineInfantry],
        SquadUpgrade::AmbushCamo => &[
            SquadRole::LineInfantry,
            SquadRole::EliteInfantry,
            SquadRole::MachineGun,
        ],
    };
    for role in roles {
        let mut ids: Vec<u32> = obs
            .own_squads
            .iter()
            .filter(|squad| squad.role == *role && !squad.retreating)
            .map(|squad| squad.id)
            .collect();
        ids.sort_unstable();
        if let Some(id) = ids.first().copied() {
            return Some(id);
        }
    }
    None
}

fn hold_landed(obs: &PlayerObservation, hold: &OpeningHold) -> bool {
    if let Some(kind) = hold.building {
        return building_present(obs, kind);
    }
    let manpower = (hold.mp_before - obs.resources.manpower).max(0.0);
    let munitions = (hold.mun_before - obs.resources.munitions).max(0.0);
    let fuel = (hold.fuel_before - obs.resources.fuel).max(0.0);
    spend_ok(manpower, hold.need_mp)
        && spend_ok(munitions, hold.need_mun)
        && spend_ok(fuel, hold.need_fuel)
}

fn spend_ok(drop: f32, need: f32) -> bool {
    need <= 0.5 || drop + 0.5 >= need * 0.75
}

/// `$HOME/data-home/ai-data/opencoh2-replays/player-profiles.json` (`%USERPROFILE%` on
/// Windows). A missing file falls back to the built-in openings.
pub fn default_replay_archetype_path() -> PathBuf {
    let mut path = poz2_vfs::paths::home_dir().unwrap_or_default();
    path.push("data-home");
    path.push("ai-data");
    path.push("opencoh2-replays");
    path.push("player-profiles.json");
    path
}

/// Load replay archetypes. A missing or unreadable file returns the built-in openings.
pub fn load_replay_archetypes(path: impl AsRef<Path>) -> Vec<AiArchetype> {
    let bytes = match std::fs::read(path.as_ref()) {
        Ok(bytes) => bytes,
        Err(_) => return builtin_archetypes(),
    };
    parse_replay_archetypes(&bytes).unwrap_or_else(|_| builtin_archetypes())
}

/// Load the default replay profile, or the built-in openings when it is absent.
pub fn load_default_replay_archetypes() -> Vec<AiArchetype> {
    load_replay_archetypes(default_replay_archetype_path())
}

/// Parse `opencoh2.player-profiles.v1`. Accepts `median_sec` or `median_secs`,
/// and `construct`/`build`, `train`, `upgrade`, `call_in`/`ability`.
pub fn parse_replay_archetypes(bytes: &[u8]) -> Result<Vec<AiArchetype>, String> {
    let file: RawProfiles =
        serde_json::from_slice(bytes).map_err(|err| format!("player profiles: {err}"))?;
    let mut out = Vec::new();
    for (index, raw) in file.archetypes.into_iter().enumerate() {
        let Some(faction) = Faction::from_code(&raw.faction) else {
            continue;
        };
        let mut steps = Vec::new();
        for step in &raw.opening {
            let Some(action) = map_retail_step(&step.kind, &step.blueprint, &step.stem, &step.name)
            else {
                continue;
            };
            let median_secs = step.median_secs.or(step.median_sec).unwrap_or(0.0).max(0.0);
            steps.push(AiBuildStep {
                median_secs,
                action,
            });
        }
        if steps.is_empty() {
            continue;
        }
        let id = if raw.id.is_empty() {
            format!("replay:{index}")
        } else {
            raw.id
        };
        // The file names the community player it was learned from. Nobody sees that name.
        let player_name = crate::ai_personas::from_legacy_id(&id, faction).name.to_string();
        let commander = raw.commander.and_then(|c| c.server_id).filter(|id| {
            crate::RetailCommander::by_server_id(*id).is_some_and(|c| c.faction == faction)
        });
        let bulletins = raw
            .bulletins
            .iter()
            .filter_map(|b| b.server_id)
            .filter(|id| {
                crate::protocol::RetailBulletin::by_server_id(*id)
                    .is_some_and(|b| b.serves(faction))
            })
            .collect();
        out.push(AiArchetype {
            id,
            player_name,
            faction,
            games: raw.games,
            steps,
            commander,
            bulletins,
        });
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct RawProfiles {
    #[serde(default)]
    archetypes: Vec<RawArchetype>,
}

#[derive(Debug, Deserialize)]
struct RawArchetype {
    #[serde(default)]
    id: String,
    #[serde(default)]
    faction: String,
    #[serde(default)]
    games: u32,
    #[serde(default)]
    opening: Vec<RawStep>,
    #[serde(default)]
    commander: Option<RawRetailRef>,
    #[serde(default)]
    bulletins: Vec<RawRetailRef>,
}

/// `{ "server_id": 452456, "name": "...", "key": "..." }` of a recorded commander or bulletin.
#[derive(Debug, Deserialize)]
struct RawRetailRef {
    #[serde(default)]
    server_id: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RawStep {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    blueprint: String,
    #[serde(default)]
    stem: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    median_secs: Option<f32>,
    #[serde(default)]
    median_sec: Option<f32>,
}

fn builtin_archetypes() -> Vec<AiArchetype> {
    let zero = |action| AiBuildStep {
        median_secs: 0.0,
        action,
    };
    vec![
        AiArchetype {
            id: "builtin:soviet:penal-m3a1".into(),
            player_name: "Penal Opening".into(),
            faction: Faction::Soviet,
            games: 1,
            commander: None,
            bulletins: Vec::new(),
            steps: vec![
                zero(AiBuildAction::Build(BuildingKind::Barracks)),
                zero(AiBuildAction::Train(SquadRole::Sniper)),
                zero(AiBuildAction::Train(SquadRole::ScoutVehicle)),
                zero(AiBuildAction::Train(SquadRole::EliteInfantry)),
                zero(AiBuildAction::Train(SquadRole::EliteInfantry)),
                zero(AiBuildAction::Upgrade(SquadUpgrade::Ptrs)),
                zero(AiBuildAction::Build(BuildingKind::MotorPool)),
                zero(AiBuildAction::TrainVariant(UnitVariant::T70)),
            ],
        },
        AiArchetype {
            id: "builtin:german:grenadier".into(),
            player_name: "Grenadier Opening".into(),
            faction: Faction::Wehrmacht,
            games: 1,
            commander: None,
            bulletins: Vec::new(),
            steps: vec![
                zero(AiBuildAction::Build(BuildingKind::Barracks)),
                zero(AiBuildAction::Build(BuildingKind::SupportDepot)),
                zero(AiBuildAction::Train(SquadRole::MachineGun)),
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::Train(SquadRole::AtGun)),
            ],
        },
        AiArchetype {
            id: "builtin:aef:rifle".into(),
            player_name: "Rifle Opening".into(),
            faction: Faction::UsForces,
            games: 1,
            commander: None,
            bulletins: Vec::new(),
            steps: vec![
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::ResearchFaction(FactionTech::UsfGrenades)),
            ],
        },
        AiArchetype {
            id: "builtin:west_german:volks".into(),
            player_name: "Volks Opening".into(),
            faction: Faction::Okw,
            games: 1,
            commander: None,
            bulletins: Vec::new(),
            steps: vec![
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::Upgrade(SquadUpgrade::Stg44)),
            ],
        },
        AiArchetype {
            id: "builtin:british:section".into(),
            player_name: "Section Opening".into(),
            faction: Faction::British,
            games: 1,
            commander: None,
            bulletins: Vec::new(),
            steps: vec![
                zero(AiBuildAction::Train(SquadRole::LineInfantry)),
                zero(AiBuildAction::Train(SquadRole::MachineGun)),
                zero(AiBuildAction::Upgrade(SquadUpgrade::Bren)),
            ],
        },
    ]
}

fn retail_flat(parts: &[&str]) -> String {
    let mut flat = String::new();
    for part in parts {
        for ch in part.chars() {
            if ch.is_ascii_alphanumeric() {
                flat.push(ch.to_ascii_lowercase());
            }
        }
    }
    flat
}

fn retail_kind(kind: &str) -> Option<&'static str> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "build" | "construct" => Some("build"),
        "train" => Some("train"),
        "upgrade" => Some("upgrade"),
        "ability" | "call_in" | "callin" => Some("call"),
        _ => None,
    }
}

fn map_retail_step(kind: &str, blueprint: &str, stem: &str, name: &str) -> Option<AiBuildAction> {
    let kind = retail_kind(kind)?;
    let flat = retail_flat(&[blueprint, stem, name]);
    if flat.is_empty() {
        return None;
    }
    if matches!(kind, "build" | "upgrade")
        && let Some(kind_built) = map_building(&flat)
    {
        return Some(AiBuildAction::Build(kind_built));
    }
    if matches!(kind, "upgrade" | "call")
        && let Some(action) = map_upgrade(&flat)
    {
        return Some(action);
    }
    if matches!(kind, "train" | "call") && !skipped_unit(&flat) {
        return map_unit(&flat);
    }
    None
}

fn skipped_structure(flat: &str) -> bool {
    flat.contains("observationpost")
        || flat.contains("fuelpost")
        || flat.contains("fightingposition")
        || flat.contains("weaponrack")
        || flat.contains("ambulance")
        || flat.contains("bunker")
}

fn skipped_unit(flat: &str) -> bool {
    flat.contains("ambulance")
        || flat.contains("howitzer")
        || flat.contains("artillery")
        || flat.contains("sturmovik")
        || flat.contains("airsupportofficer")
        || flat.contains("reconplane")
}

fn map_building(flat: &str) -> Option<BuildingKind> {
    if skipped_structure(flat) {
        return None;
    }
    if flat.contains("tankoviy")
        || flat.contains("motorpool")
        || flat.contains("hinterepanzer")
        || flat.contains("supportarmor")
        || flat.contains("battlegroupmechanized")
    {
        return Some(BuildingKind::MotorPool);
    }
    if flat.contains("tankdepot")
        || flat.contains("panzerauthorization")
        || flat.contains("mechanizedarmor")
        || flat.contains("majordispatched")
    {
        return Some(BuildingKind::TankDepot);
    }
    if flat.contains("weaponsupport")
        || flat.contains("dolchaktionen")
        || flat.contains("captaindispatched")
        || flat.contains("techstructure2")
        || flat.contains("boforsresearch")
    {
        return Some(BuildingKind::SupportDepot);
    }
    if flat.contains("barracks")
        || flat.contains("specialrifle")
        || flat.contains("bereichfestung")
        || flat.contains("infanteriekompanie")
        || flat.contains("companycommand")
        || flat.contains("lieutenantdispatched")
        || flat.contains("techstructure1")
    {
        return Some(BuildingKind::Barracks);
    }
    None
}

fn map_upgrade(flat: &str) -> Option<AiBuildAction> {
    let tech = if flat.contains("battlephase2") {
        Some(FactionTech::BattlePhase1)
    } else if flat.contains("battlephase3") {
        Some(FactionTech::BattlePhase2)
    } else if flat.contains("battlephase4") {
        Some(FactionTech::BattlePhase3)
    } else if flat.contains("riflecommandgrenade") {
        Some(FactionTech::UsfGrenades)
    } else if flat.contains("weaponrackupgrade") {
        Some(FactionTech::UsfWeaponRacks)
    } else {
        None
    };
    if let Some(tech) = tech {
        return Some(AiBuildAction::ResearchFaction(tech));
    }
    let upgrade = if flat.contains("ptrs") {
        Some(SquadUpgrade::Ptrs)
    } else if flat.contains("dp28") {
        Some(SquadUpgrade::Dp28)
    } else if flat.contains("panzerschreck") || flat.contains("panzershreck") {
        Some(SquadUpgrade::Panzerschreck)
    } else if flat.contains("stg44") || flat.contains("mp44") {
        Some(SquadUpgrade::Stg44)
    } else if flat.contains("bazooka") {
        Some(SquadUpgrade::Bazooka)
    } else if flat.contains("lieutenantbar") || flat.contains("m1918") || flat.contains("barlmg") {
        Some(SquadUpgrade::Bar)
    } else if flat.contains("bren") {
        Some(SquadUpgrade::Bren)
    } else if flat.contains("piat") {
        Some(SquadUpgrade::Piat)
    } else if flat.contains("minesweeper") || flat.contains("hazardremoval") {
        Some(SquadUpgrade::MineSweeper)
    } else if flat.contains("flamethrower") || flat.contains("flammenwerfer") {
        Some(SquadUpgrade::Flamethrower)
    } else if flat.contains("mg42lmg") || flat.contains("lmg42") || flat.contains("lmg42") {
        Some(SquadUpgrade::Mg42Lmg)
    } else if flat.contains("increasedsquadsize")
        || flat.contains("sevenman")
        || flat.contains("mobilizereserves")
    {
        Some(SquadUpgrade::SevenMan)
    } else if flat.contains("quadfifty") || flat.contains("quadaa") || flat.contains("m17quad") {
        Some(SquadUpgrade::QuadFifty)
    } else {
        None
    };
    if let Some(upgrade) = upgrade {
        return Some(AiBuildAction::Upgrade(upgrade));
    }
    if flat.contains("grenadepackage") || flat.contains("molotov") {
        return Some(AiBuildAction::Research(TechUpgrade::Molotov));
    }
    if flat.contains("atgrenade") || flat.contains("riflecommandgrenade") {
        // The AT grenades come in the combined Conscript Grenade Package.
        return Some(AiBuildAction::Research(TechUpgrade::Molotov));
    }
    if flat.contains("medic") || flat.contains("medical") || flat.contains("infirmary") {
        return Some(AiBuildAction::Research(TechUpgrade::FieldMedics));
    }
    None
}

fn map_unit(flat: &str) -> Option<AiBuildAction> {
    if flat.contains("t70") {
        return Some(AiBuildAction::TrainVariant(UnitVariant::T70));
    }
    if flat.contains("pak40")
        || flat.contains("zis3")
        || flat.contains("57mm")
        || flat.contains("6pounder")
        || flat.contains("raketenwerfer")
        || flat.contains("puppchen")
    {
        return Some(AiBuildAction::Train(SquadRole::AtGun));
    }
    if flat.contains("sniper") {
        return Some(AiBuildAction::Train(SquadRole::Sniper));
    }
    if flat.contains("m3a1") {
        return Some(AiBuildAction::Train(SquadRole::ScoutVehicle));
    }
    if flat.contains("katyusha") || flat.contains("bm13") || flat.contains("calliope") {
        return Some(AiBuildAction::Train(SquadRole::RocketArtillery));
    }
    if flat.contains("su76") || flat.contains("stug") || flat.contains("aec") {
        return Some(AiBuildAction::Train(SquadRole::AssaultGun));
    }
    if flat.contains("su85")
        || flat.contains("panther")
        || flat.contains("jackson")
        || flat.contains("firefly")
    {
        return Some(AiBuildAction::Train(SquadRole::TankDestroyer));
    }
    if flat.contains("t34")
        || flat.contains("panzeriv")
        || flat.contains("panzer4")
        || flat.contains("sherman")
        || flat.contains("cromwell")
        || flat.contains("stuart")
        || flat.contains("luchs")
    {
        return Some(AiBuildAction::Train(SquadRole::LightTank));
    }
    if flat.contains("halftrack") || flat.contains("sdkfz251") {
        return Some(AiBuildAction::Train(SquadRole::Halftrack));
    }
    if flat.contains("m1910")
        || flat.contains("maxim")
        || flat.contains("vickers")
        || flat.contains("mg42heavy")
        || flat.contains("mg34heavy")
        || flat.contains("heavymachine")
        || flat.contains("machinegun")
    {
        return Some(AiBuildAction::Train(SquadRole::MachineGun));
    }
    if flat.contains("mortar")
        || flat.contains("leig")
        || flat.contains("pm82")
        || flat.contains("81mm")
    {
        return Some(AiBuildAction::Train(SquadRole::Mortar));
    }
    if flat.contains("kubel")
        || flat.contains("sdkfz221")
        || flat.contains("sdkfz222")
        || flat.contains("universalcarrier")
        || flat.contains("scoutcar")
        || flat.contains("50cal")
    {
        return Some(AiBuildAction::Train(SquadRole::ScoutVehicle));
    }
    if flat.contains("penal")
        || flat.contains("panzergrenadier")
        || flat.contains("panzerfusilier")
        || flat.contains("obersoldaten")
        || flat.contains("commando")
        || flat.contains("shocktroop")
    {
        return Some(AiBuildAction::Train(SquadRole::EliteInfantry));
    }
    if flat.contains("pioneer")
        || flat.contains("sapper")
        || flat.contains("rearechelon")
        || flat.contains("sturmpioneer")
        || flat.contains("combatengineer")
        || flat.contains("engineer")
    {
        return Some(AiBuildAction::Train(SquadRole::Pioneer));
    }
    if flat.contains("grenadier")
        || flat.contains("conscript")
        || flat.contains("riflemen")
        || flat.contains("volks")
        || flat.contains("tommy")
        || flat.contains("infantrysection")
    {
        return Some(AiBuildAction::Train(SquadRole::LineInfantry));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BuildingKind, Faction, SimWorld, SquadRole, SquadUpgrade, UnitVariant};
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};

    fn flat_map(kind: &str, stem: &str) -> Option<AiBuildAction> {
        map_retail_step(kind, "", stem, stem)
    }

    #[test]
    fn retail_names_map_across_all_five_factions() {
        assert_eq!(
            flat_map("construct", "barracks_mp"),
            Some(AiBuildAction::Build(BuildingKind::Barracks))
        );
        assert_eq!(
            flat_map("construct", "special_rifle_command"),
            Some(AiBuildAction::Build(BuildingKind::Barracks))
        );
        assert_eq!(
            flat_map("train", "sniper_team_mp"),
            Some(AiBuildAction::Train(SquadRole::Sniper))
        );
        assert_eq!(
            flat_map("train", "m3a1_scout_car_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::ScoutVehicle))
        );
        assert_eq!(
            flat_map("train", "penal_battalion_mp"),
            Some(AiBuildAction::Train(SquadRole::EliteInfantry))
        );
        assert_eq!(
            flat_map("upgrade", "penal_ptrs_package_2_mp"),
            Some(AiBuildAction::Upgrade(SquadUpgrade::Ptrs))
        );
        assert_eq!(
            flat_map("construct", "motorpool_mp"),
            Some(AiBuildAction::Build(BuildingKind::MotorPool))
        );
        assert_eq!(
            map_retail_step("construct", "", "tankoviy", "Tankoviy Battalion Command"),
            Some(AiBuildAction::Build(BuildingKind::MotorPool))
        );
        assert_eq!(
            flat_map("train", "t-70m_mp"),
            Some(AiBuildAction::TrainVariant(UnitVariant::T70))
        );
        assert_eq!(
            flat_map("train", "mg42_heavy_machine_gun_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::MachineGun))
        );
        assert_eq!(
            flat_map("upgrade", "lmg42"),
            Some(AiBuildAction::Upgrade(SquadUpgrade::Mg42Lmg))
        );
        assert_eq!(
            flat_map("train", "grenadier_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::LineInfantry))
        );
        assert_eq!(
            flat_map("train", "panzer_grenadier_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::EliteInfantry))
        );
        assert_eq!(
            flat_map("train", "pak40_75mm_at_gun_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::AtGun))
        );
        assert_eq!(
            flat_map("upgrade", "lieutenant_bar_mp"),
            Some(AiBuildAction::Upgrade(SquadUpgrade::Bar))
        );
        assert_eq!(
            flat_map("upgrade", "volks_stg44_upgrade"),
            Some(AiBuildAction::Upgrade(SquadUpgrade::Stg44))
        );
        assert_eq!(
            flat_map("train", "tommy_squad_mp"),
            Some(AiBuildAction::Train(SquadRole::LineInfantry))
        );
        assert_eq!(
            flat_map("upgrade", "tech_structure_1_mp"),
            Some(AiBuildAction::Build(BuildingKind::Barracks))
        );
        assert!(flat_map("construct", "observation_post_fuel_mp").is_none());
        assert!(flat_map("call_in", "m1931_203mm_b-4_howitzer_artillery_mp").is_none());

        let brief = r#"{
            "archetypes": [{
                "id": "brief-soviet",
                "player_name": "Some Handle",
                "faction": "soviet",
                "games": 9,
                "opening": [
                    {"kind": "build", "blueprint": "special_rifle_command", "name": "Barracks", "median_secs": 8.0},
                    {"kind": "train", "blueprint": "sniper", "name": "Sniper", "median_secs": 30.0}
                ]
            }]
        }"#;
        let parsed = parse_replay_archetypes(brief.as_bytes()).unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(
            crate::ai_personas::personas_for(Faction::Soviet)
                .iter()
                .any(|p| p.name == parsed[0].player_name),
            "a recorded handle is replaced by a general: {}",
            parsed[0].player_name
        );
        assert_eq!(
            parsed[0].steps[0].action,
            AiBuildAction::Build(BuildingKind::Barracks)
        );
        assert!((parsed[0].steps[0].median_secs - 8.0).abs() < 0.01);
    }

    #[test]
    fn missing_profile_falls_back_to_builtin_openings() {
        let loaded = load_replay_archetypes("/no/such/poz2-player-profiles.json");
        for faction in Faction::all() {
            assert!(
                loaded
                    .iter()
                    .any(|arch| arch.faction == faction && !arch.steps.is_empty()),
                "{faction:?}"
            );
        }
    }

    #[test]
    fn replay_file_parses_every_faction_when_present() {
        let path = default_replay_archetype_path();
        if !path.exists() {
            let loaded = load_default_replay_archetypes();
            for faction in Faction::all() {
                assert!(loaded.iter().any(|arch| arch.faction == faction));
            }
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        let loaded = parse_replay_archetypes(&bytes).expect("replay profiles");
        for faction in Faction::all() {
            assert!(
                loaded.iter().any(|arch| arch.faction == faction),
                "missing {faction:?}"
            );
        }
        for arch in &loaded {
            assert!(
                crate::ai_personas::personas_for(arch.faction)
                    .iter()
                    .any(|p| p.name == arch.player_name),
                "an opening is credited to a general"
            );
            assert!(
                arch.steps
                    .iter()
                    .all(|step| step.action != AiBuildAction::Build(BuildingKind::Hq))
            );
        }
        // Somewhere in the pack a Soviet opening still reads whole, tiers to T-70.
        let whole = [
            AiBuildAction::Build(BuildingKind::Barracks),
            AiBuildAction::Train(SquadRole::Sniper),
            AiBuildAction::Train(SquadRole::ScoutVehicle),
            AiBuildAction::Train(SquadRole::EliteInfantry),
            AiBuildAction::Upgrade(SquadUpgrade::Ptrs),
            AiBuildAction::Build(BuildingKind::MotorPool),
            AiBuildAction::TrainVariant(UnitVariant::T70),
        ];
        assert!(
            loaded
                .iter()
                .filter(|arch| arch.faction == Faction::Soviet)
                .any(|arch| whole.iter().all(|a| arch.steps.iter().any(|s| s.action == *a)))
        );
    }

    fn skirmish_map() -> ScenarioMap {
        ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    MapPoint {
                        x: -80.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 80.0,
                        y: 0.0,
                        owner_id: 1,
                        ebp_name: "starting_position".into(),
                    },
                    MapPoint {
                        x: 0.0,
                        y: 20.0,
                        owner_id: -1,
                        ebp_name: "victory_point".into(),
                    },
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
                width: 32,
                height: 32,
                cells: vec![0; 32 * 32],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn stocked_world(seed: u64) -> SimWorld {
        let mut world = SimWorld::from_map(skirmish_map(), seed);
        world.players[0].resources.manpower = 8000.0;
        world.players[0].resources.munitions = 800.0;
        world.players[0].resources.fuel = 500.0;
        world
    }

    fn drive(world: &mut SimWorld, ai: &mut TacticalAiController) {
        let obs = world.observe(0);
        let cmds = ai.decide(&obs);
        world.apply_commands(0, &cmds);
        world.step();
    }

    fn queued_or_fielded(world: &SimWorld, role: SquadRole) -> bool {
        world
            .squads
            .values()
            .any(|squad| squad.owner == 0 && squad.role == role && squad.models > 0)
            || world.buildings.iter().any(|building| {
                building.owner == 0
                    && building
                        .production_queue
                        .iter()
                        .any(|item| item.role == role)
            })
    }

    /// A replay profile's recorded commander (here Terror Tactics, which has no legacy
    /// binding) and bulletins reach the AI's loadout, and the AI locks it in and uses its
    /// doctrine. Another army's commander or bulletin in the file is dropped.
    #[test]
    fn replay_commander_and_bulletins_drive_the_ai_doctrine() {
        let officer = crate::protocol::RETAIL_BULLETINS
            .iter()
            .find(|b| b.rgd_path.ends_with("infantry/officer_infantry.rgd"))
            .unwrap()
            .server_id;
        let german_only = crate::protocol::RETAIL_BULLETINS
            .iter()
            .find(|b| {
                b.rgd_path
                    .ends_with("infantry/pioneer/construct_bunker_pioneer.rgd")
            })
            .unwrap()
            .server_id;
        let german_commander = Faction::Wehrmacht.commander_roster()[0].server_id;
        let profile = format!(
            r#"{{"archetypes": [
                {{"id": "t", "faction": "soviet",
                  "commander": {{"server_id": 5925, "name": "Terror Tactics"}},
                  "bulletins": [{{"server_id": {officer}}}, {{"server_id": {german_only}}}],
                  "opening": [{{"kind": "construct", "stem": "barracks_mp", "median_sec": 5}}]}},
                {{"id": "u", "faction": "soviet",
                  "commander": {{"server_id": {german_commander}}},
                  "opening": [{{"kind": "construct", "stem": "barracks_mp", "median_sec": 5}}]}}
            ]}}"#
        );
        let parsed = parse_replay_archetypes(profile.as_bytes()).unwrap();
        assert_eq!(parsed[0].commander, Some(5925));
        assert_eq!(parsed[0].bulletins, vec![officer]);
        assert_eq!(
            parsed[1].commander, None,
            "another army's commander is dropped"
        );
        let (commanders, bulletins) = parsed[0].retail_loadout().unwrap();
        assert_eq!(commanders[0], Some(5925));
        assert!(commanders.iter().all(Option::is_some));
        assert_eq!(bulletins, [Some(officer), None, None]);

        let mut world = stocked_world(21);
        assert_eq!(
            world.set_player_retail_commanders(0, commanders),
            commanders
        );
        world.set_player_retail_bulletins(0, bulletins);
        world.players[0].command_points = 30;
        world.players[0].popcap_max = 400;
        let mut ai = TacticalAiController::new("Archetype", 0.5).with_archetype(parsed[0].clone());
        let squads_before = world.squads.values().filter(|s| s.owner == 0).count();
        for _ in 0..(40 * crate::SIM_TICK_HZ) {
            drive(&mut world, &mut ai);
        }
        assert_eq!(world.players[0].active_retail_commander, Some(5925));
        assert!(
            !world.players[0].doctrine_cooldowns.is_empty(),
            "the AI cast a doctrine ability"
        );
        assert!(world.squads.values().filter(|s| s.owner == 0).count() > squads_before);
    }

    #[test]
    fn soviet_penal_opening_builds_deterministically() {
        let opening = builtin_archetypes()
            .into_iter()
            .find(|arch| arch.id == "builtin:soviet:penal-m3a1")
            .unwrap();
        let mut first = stocked_world(11);
        let mut second = stocked_world(11);
        let mut ai_a = TacticalAiController::new("Archetype", 0.5).with_archetype(opening.clone());
        let mut ai_b = TacticalAiController::new("Archetype", 0.5).with_archetype(opening);
        for _ in 0..160 {
            drive(&mut first, &mut ai_a);
            drive(&mut second, &mut ai_b);
        }
        assert_eq!(first.state_hash(), second.state_hash());
        assert!(
            first
                .buildings
                .iter()
                .any(|building| building.owner == 0 && building.kind == BuildingKind::Barracks),
            "barracks should be queued within the first 20 seconds"
        );

        let mut ticks = 160u32;
        let ready = loop {
            let barracks = first.buildings.iter().any(|building| {
                building.owner == 0
                    && building.kind == BuildingKind::Barracks
                    && building.is_complete()
            });
            let motor = first.buildings.iter().any(|building| {
                building.owner == 0 && building.kind == BuildingKind::MotorPool && building.hp > 0.0
            });
            let t70 = first
                .squads
                .values()
                .any(|squad| squad.owner == 0 && squad.display_name.contains("T-70"))
                || first.buildings.iter().any(|building| {
                    building.owner == 0
                        && building
                            .production_queue
                            .iter()
                            .any(|item| item.variant == Some(UnitVariant::T70))
                });
            let ptrs = first
                .squads
                .values()
                .any(|squad| squad.owner == 0 && squad.has_upgrade(SquadUpgrade::Ptrs))
                || first.squads.values().any(|squad| {
                    squad.owner == 0 && squad.pending_upgrade == Some(SquadUpgrade::Ptrs)
                });
            if barracks
                && motor
                && queued_or_fielded(&first, SquadRole::Sniper)
                && queued_or_fielded(&first, SquadRole::ScoutVehicle)
                && queued_or_fielded(&first, SquadRole::EliteInfantry)
                && ptrs
                && t70
            {
                break true;
            }
            if ticks >= 4500 {
                break false;
            }
            drive(&mut first, &mut ai_a);
            ticks += 1;
        };
        assert!(ready, "penal opening did not finish by tick {ticks}");

        let mut replay = stocked_world(11);
        let mut ai_c = TacticalAiController::new("Archetype", 0.5).with_archetype(
            builtin_archetypes()
                .into_iter()
                .find(|arch| arch.id == "builtin:soviet:penal-m3a1")
                .unwrap(),
        );
        for _ in 0..ticks {
            drive(&mut replay, &mut ai_c);
        }
        assert_eq!(first.state_hash(), replay.state_hash());
    }
}

/// Milestone 29: regressions for the AI faults the soak harness (`poz2 soak-test`)
/// caught, and the tactical behaviours added with it.
#[cfg(test)]
mod m29_ai_tests {
    use super::*;
    use crate::{
        Faction, MatchSetup, ObservedEnemy, ObservedSquad, OrderKind, SimWorld, SquadRole,
        gameplay_tests::test_map,
    };

    fn observe(faction: Faction) -> PlayerObservation {
        let mut w = SimWorld::from_map_with_setup(
            test_map(false),
            crate::ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 29,
                players: vec![(0, faction), (1, Faction::Wehrmacht)],
            },
        );
        w.players[0].resources.manpower = 500.0;
        w.players[0].resources.munitions = 100.0;
        w.players[0].resources.fuel = 0.0;
        w.observe(0)
    }

    fn squad(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedSquad {
        ObservedSquad {
            id,
            role,
            x,
            z,
            hp_ratio: 1.0,
            models: 4,
            max_models: 4,
            suppression: 0.0,
            retreating: false,
            cover: crate::CoverLevel::Open,
            idle: true,
            order: OrderKind::None,
            in_combat: false,
            can_snare: false,
            garrisoned: false,
            ambulance: false,
        }
    }

    fn enemy(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedEnemy {
        ObservedEnemy {
            squad_id: id,
            owner: 1,
            role,
            x,
            z,
            models: 1,
            ticks_since_seen: 0,
            garrisoned: false,
        }
    }

    #[test]
    fn british_train_a_second_section_at_the_hq_without_the_platoon_post() {
        // Soak: a British AI sat on 800 MP with one Infantry Section for three minutes,
        // waiting on a Platoon Command Post it had no fuel for.
        let ai = TacticalAiController::new("AI-0", 0.8);
        let mut obs = observe(Faction::British);
        obs.own_squads = vec![squad(1, SquadRole::LineInfantry, -70.0, 0.0)];
        obs.built_structures = vec![BuildingKind::Hq];
        // BUG-227/237 (M66): the HQ truck (`british_hq_truck_mp`) trains Sappers, Sections,
        // the Vickers and the carrier, so the AI trains one of them at once.
        let pick = choose_production(&obs, &ai.directive).expect("the HQ trains something");
        assert_eq!(
            SimWorld::required_building_for_role(Faction::British, pick),
            BuildingKind::Hq,
            "{pick:?}"
        );
        // The Soviet opening still waits for its first tier building.
        let mut sov = observe(Faction::Soviet);
        sov.own_squads = vec![squad(1, SquadRole::LineInfantry, -70.0, 0.0)];
        sov.built_structures = vec![BuildingKind::Hq];
        assert_ne!(
            choose_production(&sov, &ai.directive),
            Some(SquadRole::LineInfantry)
        );
    }

    #[test]
    fn a_full_strength_wounded_squad_leaves_an_hq_that_does_not_heal_it() {
        // Soak: wounded British sections parked at a medic-less HQ for the rest of the match.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        let mut sq = squad(5, SquadRole::LineInfantry, -78.0, 0.0);
        sq.hp_ratio = 0.5;
        let hz = u64::from(crate::SIM_TICK_HZ);
        assert!(ai.hold_at_base(&sq, 100), "first rests at the HQ");
        assert!(
            ai.hold_at_base(&sq, 100 + 4 * hz),
            "still within the heal window"
        );
        assert!(
            !ai.hold_at_base(&sq, 100 + 9 * hz),
            "no healing for 8 s: back to the field"
        );
        // Healing keeps it home.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        assert!(ai.hold_at_base(&sq, 0));
        for k in 1..=20u64 {
            sq.hp_ratio = 0.5 + 0.015 * k as f32;
            assert!(ai.hold_at_base(&sq, k * hz), "healing at {}", sq.hp_ratio);
        }
        // Short of men: always stays to reinforce.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        sq.models = 2;
        sq.hp_ratio = 0.5;
        assert!(ai.hold_at_base(&sq, 0) && ai.hold_at_base(&sq, 60 * hz));
    }

    #[test]
    fn a_headless_ai_picks_a_retail_commander_for_every_army() {
        // Soak: the `AI-n` label named no army, so the AI never chose a commander.
        for faction in [
            Faction::Soviet,
            Faction::Wehrmacht,
            Faction::UsForces,
            Faction::British,
            Faction::Okw,
        ] {
            let pick = pick_retail_commander(faction).expect("a default commander");
            assert!(
                faction.default_retail_commanders().contains(&pick),
                "{faction:?}"
            );
            let mut ai = TacticalAiController::new("AI-3", 0.8);
            let mut obs = observe(faction);
            obs.command_points = 10;
            let mut cmds = Vec::new();
            ai.issue_commander(&obs, &mut cmds);
            assert!(
                cmds.iter()
                    .any(|c| matches!(c, SimCommand::SelectRetailCommander { .. })),
                "{faction:?} AI selects a commander: {cmds:?}"
            );
        }
    }

    #[test]
    fn a_hurt_vehicle_reverses_once_and_is_not_re_ordered_every_think() {
        // Soak: a reverse that stalled was re-issued every think, freezing the half-track.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        let mut obs = observe(Faction::Wehrmacht);
        let mut tank = squad(9, SquadRole::LightTank, 20.0, 0.0);
        tank.hp_ratio = 0.3;
        tank.models = 1;
        tank.max_models = 1;
        tank.in_combat = true;
        let cmd = ai.reverse_damaged_vehicle(&tank, &obs);
        assert!(
            matches!(cmd, Some(SimCommand::ReverseMove { squad_id: 9, .. })),
            "{cmd:?}"
        );
        obs.tick += 8;
        tank.idle = true;
        tank.order = OrderKind::ReverseMove { x: 0.0, z: 0.0 };
        assert!(
            ai.reverse_damaged_vehicle(&tank, &obs).is_none(),
            "one reverse per 20 s"
        );
        obs.tick += u64::from(crate::SIM_TICK_HZ) * 21;
        assert!(ai.reverse_damaged_vehicle(&tank, &obs).is_some());
        // Healthy, or at home: no reverse.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        tank.hp_ratio = 0.9;
        assert!(ai.reverse_damaged_vehicle(&tank, &obs).is_none());
    }

    #[test]
    fn caches_go_on_safe_strategic_points_after_the_opening() {
        // Soak: with a 420 MP float on top of the 250 MP price, an AI that spent its
        // manpower never built a single cache.
        let cache = |obs: &PlayerObservation| {
            let mut ai = TacticalAiController::new("AI-0", 0.8);
            let (mut cmds, mut reserved) = (Vec::new(), Vec::new());
            ai.issue_cache(obs, &mut cmds, &mut reserved);
            cmds.into_iter()
                .find(|c| matches!(c, SimCommand::BuildFieldDefense { .. }))
        };
        let mut obs = observe(Faction::Soviet);
        obs.tick = u64::from(crate::SIM_TICK_HZ) * 300;
        obs.resources.manpower = 450.0;
        obs.own_squads = vec![squad(2, SquadRole::Pioneer, -60.0, 0.0)];
        obs.cache_spots = vec![(7, -40.0, 10.0)];
        assert!(cache(&obs).is_some(), "a cache on the safe point");
        let mut early = obs.clone();
        early.tick = u64::from(crate::SIM_TICK_HZ) * 60;
        assert!(cache(&early).is_none(), "not during the opening");
        let mut contested = obs.clone();
        contested.enemies = vec![enemy(30, SquadRole::LineInfantry, -30.0, 10.0)];
        assert!(cache(&contested).is_none(), "not on a contested point");
        let mut poor = obs.clone();
        poor.resources.manpower = 300.0;
        assert!(cache(&poor).is_none(), "keeps a manpower float");
        let mut no_spot = obs;
        no_spot.cache_spots.clear();
        assert!(cache(&no_spot).is_none(), "strategic points only");
    }

    #[test]
    fn snares_go_at_vehicles_within_eighteen_metres() {
        let mut obs = observe(Faction::Soviet);
        obs.enemies = vec![
            enemy(40, SquadRole::LightTank, 15.0, 0.0),
            enemy(41, SquadRole::LineInfantry, 3.0, 0.0),
        ];
        assert_eq!(snare_target(&obs, 0.0, 0.0).map(|e| e.squad_id), Some(40));
        obs.enemies[0].x = 25.0;
        assert!(snare_target(&obs, 0.0, 0.0).is_none(), "out of snare range");

        let mut ai = TacticalAiController::new("AI-0", 0.8);
        let mut obs = observe(Faction::Soviet);
        obs.resources.munitions = 60.0;
        let mut cons = squad(3, SquadRole::LineInfantry, 0.0, 0.0);
        cons.can_snare = true;
        cons.idle = false;
        obs.own_squads = vec![cons];
        obs.enemies = vec![enemy(40, SquadRole::LightTank, 12.0, 0.0)];
        let cmds = ai.decide(&obs);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SimCommand::ThrowAtGrenade { squad_id: 3, .. })),
            "{cmds:?}"
        );
        // Too poor: no snare.
        let mut ai = TacticalAiController::new("AI-0", 0.8);
        obs.resources.munitions = 10.0;
        let cmds = ai.decide(&obs);
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, SimCommand::ThrowAtGrenade { .. }))
        );
    }
}
