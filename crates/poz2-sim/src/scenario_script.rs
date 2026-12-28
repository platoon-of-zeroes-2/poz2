//! Scenario scripts in play: the triggers and actions of a [`ScenarioManifest`], run in
//! lockstep.
//!
//! [`SimWorld::attach_scenario`] checks a script against the match and puts it in the world.
//! From then on [`SimWorld::step`] runs it at the end of every tick: all triggers are read
//! first, then the actions of the rules that are due happen in the script's order. A script
//! draws no random numbers and reads nothing but the world, so every peer that attached the
//! same script on the same tick stays in step. Its progress is part of
//! [`SimWorld::state_hash`] and of a snapshot. A match without a script does no extra work and
//! hashes as it always did.

use poz2_vfs::{ScenarioAction, ScenarioManifest, ScenarioTrigger, SectorRef};
use serde::{Deserialize, Serialize};

use crate::pathing::NavAgent;
use crate::{ArmyStatsDb, CapturePoint, PointKind, SimWorld, TeamId, TickerKind, fnv1a};

/// Banners kept for the screen, the newest last.
const BANNERS_KEPT: usize = 4;
/// First word a script adds to the state hash.
const HASH_TAG: u64 = 0x5343_454E;

/// A line of text the script puts on every player's screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioBanner {
    /// Counts up from 1 in a match, so the screen can tell a new banner from the last one.
    pub id: u32,
    pub tick: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScenarioObjective {
    pub id: String,
    pub text: String,
    pub completed: bool,
}

/// A script in a match, and how far it has come.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScenarioScript {
    /// The script, with every squad by its blueprint id.
    manifest: ScenarioManifest,
    /// Hash of `manifest`: two peers with different scripts differ from the first tick.
    manifest_hash: u64,
    /// How often each rule has fired.
    fires: Vec<u32>,
    /// Who held each capture point when the last tick ended.
    owners: Vec<Option<TeamId>>,
    banners_shown: u32,
    banners: Vec<ScenarioBanner>,
    objectives: Vec<ScenarioObjective>,
}

impl ScenarioScript {
    pub fn manifest(&self) -> &ScenarioManifest {
        &self.manifest
    }

    /// The latest banners, the newest last.
    pub fn banners(&self) -> &[ScenarioBanner] {
        &self.banners
    }

    /// In the order the script first set them.
    pub fn objectives(&self) -> &[ScenarioObjective] {
        &self.objectives
    }

    /// What the script adds to [`SimWorld::state_hash`].
    pub(crate) fn hash_words(&self) -> impl Iterator<Item = u64> + '_ {
        let owners = self.owners.iter().map(|owner| owner.map_or(0xff, u64::from));
        let banners = self.banners.iter().flat_map(|b| [u64::from(b.id), b.tick, fnv1a(b.text.as_bytes())]);
        let objectives = self
            .objectives
            .iter()
            .flat_map(|o| [fnv1a(o.id.as_bytes()), fnv1a(o.text.as_bytes()), u64::from(o.completed)]);
        [HASH_TAG, self.manifest_hash, u64::from(self.banners_shown)]
            .into_iter()
            .chain(self.fires.iter().map(|&n| u64::from(n)))
            .chain(owners)
            .chain(banners)
            .chain(objectives)
    }
}

/// Whether `sector` means `points[at]`.
fn is_sector(points: &[CapturePoint], at: usize, sector: SectorRef) -> bool {
    let is_vp = |p: &CapturePoint| p.kind == PointKind::Victory;
    match sector {
        SectorRef::AnyVp => is_vp(&points[at]),
        SectorRef::Vp(n) => {
            is_vp(&points[at]) && points[..=at].iter().filter(|p| is_vp(p)).count() == usize::from(n)
        }
        SectorRef::Sector(id) => points[at].sector_id == id,
    }
}

impl ArmyStatsDb {
    /// `script` with every squad name turned into its blueprint id, or the field that names a
    /// squad these stats do not have. A name is a blueprint id, a mod pack's included, or a
    /// short name such as `riflemen`, as in an override file.
    pub fn resolve_scenario(&self, script: &ScenarioManifest) -> Result<ScenarioManifest, String> {
        let mut script = script.clone();
        // The short names are looked up on a copy, made only when there is one.
        let mut copy: Option<Box<ArmyStatsDb>> = None;
        for (i, rule) in script.rules.iter_mut().enumerate() {
            for (k, action) in rule.then.iter_mut().enumerate() {
                let ScenarioAction::SpawnSquad { blueprint, .. } = action else {
                    continue;
                };
                let id = blueprint.trim().to_ascii_lowercase();
                let known = self.squad_blueprint(&id).map(|_| id.clone()).or_else(|| {
                    let db = copy.get_or_insert_with(|| Box::new(self.clone()));
                    let key = id.replace(['-', ' '], "_");
                    db.unit_blueprint_by_mod_key_mut(&key).map(|bp| bp.retail_squad.clone())
                });
                *blueprint = known.filter(|id| !id.is_empty()).ok_or_else(|| {
                    format!("rules[{i}] '{}'.then[{k}].spawn_squad.blueprint: unknown squad '{blueprint}'", rule.id)
                })?;
            }
        }
        Ok(script)
    }
}

impl SimWorld {
    /// Run `script` in this match from now on. Refuses a script that is broken, is for another
    /// map or number of players, or names a squad, a sector or a spot this match does not have,
    /// and then changes nothing. In a lockstep match every peer must attach the same script on
    /// the same tick, best before the first one.
    pub fn attach_scenario(&mut self, script: &ScenarioManifest) -> Result<(), String> {
        script.validate().map_err(|(field, message)| format!("{field}: {message}"))?;
        script.fits(&self.map_name, self.players.len())?;
        let manifest = self.stats.resolve_scenario(script)?;
        self.check_scenario_places(&manifest)?;
        let json = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
        self.scenario_script = Some(Box::new(ScenarioScript {
            manifest_hash: fnv1a(&json),
            fires: vec![0; manifest.rules.len()],
            owners: self.points.iter().map(|p| p.owner_team).collect(),
            banners_shown: 0,
            banners: Vec::new(),
            objectives: Vec::new(),
            manifest,
        }));
        Ok(())
    }

    fn check_scenario_places(&self, script: &ScenarioManifest) -> Result<(), String> {
        let (half_w, half_h) = (self.playable_width * 0.5, self.playable_height * 0.5);
        for (i, rule) in script.rules.iter().enumerate() {
            let at = format!("rules[{i}] '{}'", rule.id);
            if let ScenarioTrigger::OnSectorCaptured { sector, .. } = rule.when
                && !(0..self.points.len()).any(|p| is_sector(&self.points, p, sector))
            {
                let vps = self.points.iter().filter(|p| p.kind == PointKind::Victory).count();
                let mut ids: Vec<u8> = self.points.iter().map(|p| p.sector_id).collect();
                ids.sort_unstable();
                ids.dedup();
                return Err(format!(
                    "{at}.when.on_sector_captured.sector: this map has no sector '{sector}': it has {vps} victory \
                     point(s) and the sectors {ids:?}"
                ));
            }
            for (k, action) in rule.then.iter().enumerate() {
                if let Some(player) = action.player().filter(|p| usize::from(*p) >= self.players.len()) {
                    return Err(format!(
                        "{at}.then[{k}].player: {player} is not in this match of {}: players count from 0",
                        self.players.len()
                    ));
                }
                if let ScenarioAction::SpawnSquad { x, z, .. } = action
                    && (x.abs() > half_w || z.abs() > half_h)
                {
                    return Err(format!(
                        "{at}.then[{k}].spawn_squad: {x}, {z} is off this map: x goes from -{half_w} to {half_w} and \
                         z from -{half_h} to {half_h}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// End of a tick: run what is due. Called only in a match with a script.
    pub(crate) fn step_scenario_script(&mut self) {
        let Some(mut script) = self.scenario_script.take() else {
            return;
        };
        let due: Vec<usize> = (0..script.fires.len()).filter(|&i| self.scenario_rule_due(&script, i)).collect();
        for i in due {
            script.fires[i] += 1;
            for k in 0..script.manifest.rules[i].then.len() {
                let action = script.manifest.rules[i].then[k].clone();
                self.run_scenario_action(&mut script, action);
            }
        }
        script.owners.clear();
        script.owners.extend(self.points.iter().map(|p| p.owner_team));
        self.scenario_script = Some(script);
    }

    fn scenario_rule_due(&self, script: &ScenarioScript, rule: usize) -> bool {
        let fired = script.fires[rule];
        let when = &script.manifest.rules[rule].when;
        if let ScenarioTrigger::OnInterval { every_ticks, max_fires } = when {
            return fired < *max_fires && self.tick.is_multiple_of(*every_ticks);
        }
        fired == 0
            && match when {
                ScenarioTrigger::OnInterval { .. } => false,
                ScenarioTrigger::OnTick { tick } => self.tick >= *tick,
                ScenarioTrigger::OnSectorCaptured { sector, team } => {
                    self.points.iter().zip(&script.owners).enumerate().any(|(at, (point, before))| {
                        point.owner_team == Some(*team)
                            && *before != Some(*team)
                            && is_sector(&self.points, at, *sector)
                    })
                }
                ScenarioTrigger::OnSquadKilled { team, min_count } => {
                    let lost = self.players.iter().filter(|p| p.team == *team).map(|p| u64::from(p.squads_lost));
                    lost.sum::<u64>() >= u64::from(*min_count)
                }
                ScenarioTrigger::OnVpBelow { team, threshold } => self.team_vp[usize::from(*team)] < *threshold,
            }
    }

    fn run_scenario_action(&mut self, script: &mut ScenarioScript, action: ScenarioAction) {
        match action {
            ScenarioAction::SpawnSquad { player, blueprint, x, z } => {
                self.spawn_scenario_squad(player, &blueprint, x, z);
            }
            ScenarioAction::GrantResources { player, mp, mun, fuel } => {
                if let Some(p) = self.players.get_mut(usize::from(player)) {
                    p.resources.manpower += mp;
                    p.resources.munitions += mun;
                    p.resources.fuel += fuel;
                }
            }
            ScenarioAction::ShowBanner { text } => {
                script.banners_shown += 1;
                if script.banners.len() == BANNERS_KEPT {
                    script.banners.remove(0);
                }
                script.banners.push(ScenarioBanner { id: script.banners_shown, tick: self.tick, text });
            }
            ScenarioAction::SetObjective { id, text, completed } => {
                match script.objectives.iter_mut().find(|o| o.id == id) {
                    Some(objective) => (objective.text, objective.completed) = (text, completed),
                    None => script.objectives.push(ScenarioObjective { id, text, completed }),
                }
            }
            ScenarioAction::DeclareVictory { team } => {
                self.winner_team.get_or_insert(team);
            }
        }
    }

    /// Nothing arrives when the player has no population left for the squad.
    fn spawn_scenario_squad(&mut self, player: u8, blueprint: &str, x: f32, z: f32) {
        let Some(id) = self.spawn_squad_by_id(player, blueprint) else {
            return;
        };
        let agent = self.squads.get(&id).map_or(NavAgent::Infantry, |sq| sq.nav_agent());
        let (x, z) = if self.nav.is_blocked_world_for(x, z, agent) {
            self.nav.plan_start_world(x, z, agent).unwrap_or((x, z))
        } else {
            (x, z)
        };
        if let Some(sq) = self.squads.get_mut(&id) {
            (sq.x, sq.z) = (x, z);
            // It holds the spot: the rally point of the building it came through is not its own.
            sq.target_pos = None;
            sq.waypoints.clear();
        }
        self.push_ticker(x, z, "REINFORCEMENTS!", TickerKind::Xp);
    }
}

#[cfg(test)]
mod tests {
    use poz2_map::portable_math::PortableMath;
    use poz2_vfs::{ScenarioFile, ScenarioRule};

    use super::*;
    use crate::gameplay_tests::test_world;

    fn script(rules: Vec<(ScenarioTrigger, Vec<ScenarioAction>)>) -> ScenarioManifest {
        let rules = rules.into_iter().enumerate();
        ScenarioManifest {
            format: poz2_vfs::SCENARIO_FORMAT,
            id: "test".into(),
            name: "Test".into(),
            description: String::new(),
            maps: Vec::new(),
            players: None,
            rules: rules.map(|(i, (when, then))| ScenarioRule { id: format!("r{i}"), when, then }).collect(),
        }
    }

    fn banner(text: &str) -> Vec<ScenarioAction> {
        vec![ScenarioAction::ShowBanner { text: text.into() }]
    }

    fn spawn(player: u8, blueprint: &str, x: f32, z: f32) -> ScenarioAction {
        ScenarioAction::SpawnSquad { player, blueprint: blueprint.into(), x, z }
    }

    fn with(rules: Vec<(ScenarioTrigger, Vec<ScenarioAction>)>) -> SimWorld {
        let mut world = test_world();
        world.attach_scenario(&script(rules)).unwrap();
        world
    }

    fn shown(world: &SimWorld) -> Vec<(u64, &str)> {
        let script = world.scenario_script.as_ref().unwrap();
        script.banners().iter().map(|b| (b.tick, b.text.as_str())).collect()
    }

    fn step(world: &mut SimWorld, ticks: u32) {
        for _ in 0..ticks {
            world.step();
        }
    }

    #[test]
    fn time_triggers_fire_on_their_ticks_and_no_more_often() {
        let mut world = with(vec![
            (ScenarioTrigger::OnInterval { every_ticks: 4, max_fires: 2 }, banner("drip")),
            (ScenarioTrigger::OnTick { tick: 4 }, banner("four")),
        ]);
        step(&mut world, 30);
        assert_eq!(shown(&world), [(4, "drip"), (4, "four"), (8, "drip")]);
    }

    #[test]
    fn a_sector_counts_when_it_changes_hands() {
        let captured = |sector, team| ScenarioTrigger::OnSectorCaptured { sector, team };
        let mut world = test_world();
        let sector = world.points[0].sector_id;
        world.points[0].owner_team = Some(1);
        world
            .attach_scenario(&script(vec![
                (captured(SectorRef::Vp(1), 1), banner("held from the start, then won back")),
                (captured(SectorRef::AnyVp, 0), banner("taken")),
                (captured(SectorRef::Sector(sector), 0), banner("by number")),
            ]))
            .unwrap();
        step(&mut world, 2);
        assert_eq!(shown(&world), []);
        for team in [0, 1, 0] {
            world.points[0].owner_team = Some(team);
            world.step();
        }
        assert_eq!(shown(&world), [(3, "taken"), (3, "by number"), (4, "held from the start, then won back")]);
    }

    #[test]
    fn losses_and_low_points_trigger_and_a_victory_ends_the_match() {
        let mut world = with(vec![
            (ScenarioTrigger::OnSquadKilled { team: 1, min_count: 2 }, banner("losses")),
            (
                ScenarioTrigger::OnVpBelow { team: 0, threshold: 100 },
                vec![ScenarioAction::DeclareVictory { team: 1 }],
            ),
        ]);
        world.players[1].squads_lost = 1;
        world.players[0].squads_lost = 5;
        world.team_vp[0] = 100;
        step(&mut world, 1);
        assert_eq!((shown(&world), world.winner_team), (vec![], None));
        world.players[1].squads_lost = 2;
        world.team_vp[0] = 99;
        step(&mut world, 5);
        assert_eq!((shown(&world), world.winner_team, world.tick), (vec![(2, "losses")], Some(1), 2));
    }

    #[test]
    fn squads_resources_and_objectives_reach_the_match() {
        let plain = {
            let mut world = test_world();
            step(&mut world, 2);
            world
        };
        let objective = |text: &str, completed| ScenarioAction::SetObjective {
            id: "hold".into(),
            text: text.into(),
            completed,
        };
        let grant = ScenarioAction::GrantResources { player: 1, mp: 100.0, mun: 20.0, fuel: 5.0 };
        let mut world = with(vec![
            (
                ScenarioTrigger::OnTick { tick: 1 },
                vec![spawn(1, "riflemen", 30.0, -20.0), grant, objective("Hold", false)],
            ),
            (ScenarioTrigger::OnTick { tick: 2 }, vec![objective("Held", true)]),
        ]);
        step(&mut world, 1);
        let new = world.squads.values().find(|s| !plain.squads.contains_key(&s.id)).unwrap();
        assert_eq!((new.owner, new.retail_squad.as_str()), (1, "riflemen_squad_mp"), "a short name, any army");
        assert!((new.x - 30.0).phypot(new.z + 20.0) < 1.0, "{}, {}", new.x, new.z);
        step(&mut world, 1);
        let gained = world.players[1].resources.munitions - plain.players[1].resources.munitions;
        assert!((gained - 20.0).abs() < 1e-3, "{gained}");
        let script = world.scenario_script.as_ref().unwrap();
        let held = ScenarioObjective { id: "hold".into(), text: "Held".into(), completed: true };
        assert_eq!(script.objectives(), [held]);
    }

    #[test]
    fn a_full_population_keeps_the_squad_away() {
        let mut world = with(vec![(ScenarioTrigger::OnTick { tick: 1 }, vec![spawn(0, "conscripts", 0.0, 0.0)])]);
        world.players[0].popcap_max = world.players[0].popcap_used;
        let before = world.squads.len();
        step(&mut world, 1);
        assert_eq!(world.squads.len(), before);
    }

    #[test]
    fn a_script_that_does_not_fit_changes_nothing() {
        let first = || ScenarioTrigger::OnTick { tick: 1 };
        let mut world = test_world();
        let hash = world.state_hash();
        for (rules, want) in [
            (vec![(first(), vec![spawn(0, "conscrpts", 0.0, 0.0)])], "unknown squad 'conscrpts'"),
            (vec![(first(), vec![spawn(2, "conscripts", 0.0, 0.0)])], "2 is not in this match of 2"),
            (vec![(first(), vec![spawn(0, "conscripts", 129.0, 0.0)])], "off this map"),
            (
                vec![(ScenarioTrigger::OnSectorCaptured { sector: SectorRef::Vp(2), team: 0 }, banner("x"))],
                "no sector 'vp2': it has 1 victory",
            ),
            (vec![(first(), vec![])], "needs 1 to 32 actions"),
        ] {
            let error = world.attach_scenario(&script(rules)).unwrap_err();
            assert!(error.contains(want) && error.contains("rules[0] 'r0'"), "{error}");
        }
        let elsewhere = ScenarioManifest { maps: vec!["other".into()], ..script(vec![(first(), banner("x"))]) };
        assert!(world.attach_scenario(&elsewhere).unwrap_err().contains("not test"));
        assert_eq!((world.state_hash(), world.scenario_script), (hash, None));
    }

    fn busy_script() -> ScenarioManifest {
        script(vec![
            (
                ScenarioTrigger::OnInterval { every_ticks: 10, max_fires: 6 },
                vec![spawn(0, "conscripts", -6.0, 0.0), spawn(1, "grenadiers", 6.0, 0.0)],
            ),
            (ScenarioTrigger::OnSquadKilled { team: 1, min_count: 1 }, banner("first blood")),
            (ScenarioTrigger::OnTick { tick: 50 }, banner("fifty")),
        ])
    }

    #[test]
    fn a_scripted_match_is_deterministic_and_the_hash_covers_the_script() {
        let play = |attached: Option<ScenarioManifest>| {
            let mut world = test_world();
            if let Some(script) = attached {
                world.attach_scenario(&script).unwrap();
            }
            (0..200)
                .map(|_| {
                    world.step();
                    world.state_hash()
                })
                .collect::<Vec<u64>>()
        };
        let hashes = play(Some(busy_script()));
        assert_eq!(hashes, play(Some(busy_script())));
        assert_ne!(hashes, play(None));
        // Another script shows at once, long before it does anything different.
        let mut other = busy_script();
        other.rules[2].when = ScenarioTrigger::OnTick { tick: 51 };
        assert_ne!(hashes[0], play(Some(other))[0]);
    }

    #[test]
    fn a_match_without_a_script_hashes_and_saves_as_before() {
        let mut world = test_world();
        step(&mut world, 20);
        let (hash, bytes) = (world.state_hash(), world.snapshot_bytes().unwrap());
        assert!(!world.snapshot_field_digests().unwrap().iter().any(|(name, ..)| *name == "scenario_script"));
        world.attach_scenario(&busy_script()).unwrap();
        assert_ne!(world.state_hash(), hash);
        world.scenario_script = None;
        assert_eq!((world.state_hash(), world.snapshot_bytes().unwrap()), (hash, bytes));
    }

    #[test]
    fn a_scripted_match_goes_on_from_a_snapshot() {
        let mut world = test_world();
        let mut rules = busy_script();
        let captured = ScenarioTrigger::OnSectorCaptured { sector: SectorRef::Vp(1), team: 0 };
        rules.rules.push(ScenarioRule { id: "vp".into(), when: captured, then: banner("point") });
        world.attach_scenario(&rules).unwrap();
        step(&mut world, 45);
        let mut back = SimWorld::from_snapshot_bytes(&world.snapshot_bytes().unwrap()).unwrap();
        assert_eq!(back.scenario_script, world.scenario_script);
        for _ in 0..150 {
            world.step();
            back.step();
            assert_eq!(world.state_hash(), back.state_hash());
        }
        assert!(shown(&back).iter().any(|(tick, text)| (*tick, *text) == (50, "fifty")));
    }

    /// The example in the repository, from its first banner to the reserves on the field.
    #[test]
    fn the_tournament_example_plays() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/examples/tournament-skirmish");
        let mut stats = ArmyStatsDb::defaults();
        stats.apply_mod_pack(&poz2_vfs::NativeModPack::load(&root).unwrap()).unwrap();
        let (scripts, errors) = ScenarioFile::load_pack(&root);
        assert_eq!((scripts.len(), errors), (1, vec![]));
        let play = || {
            let map = crate::gameplay_tests::test_map(false);
            let mut world = SimWorld::from_map_with_stats(map, stats.clone(), 7);
            world.attach_scenario(&scripts[0].manifest).unwrap();
            step(&mut world, 8);
            let script = world.scenario_script.as_ref().unwrap();
            assert_eq!((script.banners().len(), script.objectives().len()), (1, 1));
            // Sudden death: both sides get the same reserves, as far from the middle.
            world.team_vp[0] = 249;
            step(&mut world, 1);
            let reserves: Vec<(u8, f32)> = world
                .squads
                .values()
                .filter(|s| s.retail_squad == "tournament_reserves_mp")
                .map(|s| (s.owner, s.x))
                .collect();
            assert_eq!(reserves.len(), 2, "{reserves:?}");
            assert!(reserves.iter().any(|r| r.0 == 0) && reserves.iter().any(|r| r.0 == 1));
            assert!((reserves[0].1 + reserves[1].1).abs() < 1.0, "{reserves:?}");
            step(&mut world, 200);
            world.state_hash()
        };
        assert_eq!(play(), play());
    }
}
