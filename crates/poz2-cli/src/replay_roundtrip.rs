//! `poz2 soak-test --verify-replay`: a saved replay must reproduce its match exactly.
//!
//! The check records every command the tactical AIs give in a real match into an POZ2
//! replay (the `.oc2rec` schema the client's Replays list reads and writes, version
//! [`REPLAY_FORMAT_VERSION`]), serializes it to bytes the way the client saves it, parses
//! those bytes back, replays the parsed commands from tick 0 on a fresh [`SimWorld`] and
//! requires the final state hash, victory points, winner, tick and every player's squad and
//! soldier counts to match the recorded match bit for bit.

use anyhow::{Context, Result, ensure};
use poz2_map::ScenarioMap;
use poz2_sim::{
    ArmyStatsDb, Faction, MatchSetup, PlayerController, PlayerId, SimCommand, SimWorld, TeamId,
};
use serde::{Deserialize, Serialize};

/// Schema version of an `.oc2rec` (the client's `lobby::REPLAY_FORMAT_VERSION`).
pub const REPLAY_FORMAT_VERSION: u32 = 1;

/// The match setup as an `.oc2rec` stores it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupRecord {
    pub seed: u64,
    pub players: Vec<(TeamId, Faction)>,
}

impl SetupRecord {
    pub fn from_setup(setup: &MatchSetup) -> Self {
        Self {
            seed: setup.seed,
            players: setup.players.clone(),
        }
    }

    pub fn to_setup(&self) -> MatchSetup {
        MatchSetup {
            seed: self.seed,
            players: self.players.clone(),
        }
    }
}

/// One seat's loadout: `(player, retail commanders, retail bulletins)`.
pub type PlayerLoadout = (PlayerId, [Option<u32>; 3], [Option<u32>; 3]);

/// An POZ2 replay with the client's `.oc2rec` field layout: the roster, the seed and
/// every command in the order the sim applied it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedReplay {
    pub version: u32,
    pub name: String,
    pub is_autosave: bool,
    pub timestamp_unix: u64,
    pub map_path: String,
    pub map_name: String,
    pub setup: SetupRecord,
    pub local_player_id: PlayerId,
    pub total_ticks: u64,
    /// `(tick, player, command)`: applied at `tick`, before that tick's step.
    pub commands: Vec<(u64, PlayerId, SimCommand)>,
    #[serde(default)]
    pub player_loadouts: Vec<PlayerLoadout>,
}

impl RecordedReplay {
    /// The bytes of an `.oc2rec` file (pretty JSON, as the client writes it).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).context("serialize replay")
    }

    /// Parse an `.oc2rec` file's bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let replay: Self = serde_json::from_slice(bytes).context("parse replay")?;
        ensure!(
            replay.version <= REPLAY_FORMAT_VERSION,
            "replay format {} is newer than {REPLAY_FORMAT_VERSION}",
            replay.version
        );
        Ok(replay)
    }
}

/// What a match must reproduce: everything compared after playback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchOutcome {
    pub tick: u64,
    pub state_hash: u64,
    pub team_vp: [i32; 2],
    pub winner: Option<TeamId>,
    /// Live squads of each player.
    pub squads: Vec<usize>,
    /// Live soldiers (models) of each player.
    pub models: Vec<u32>,
}

impl MatchOutcome {
    pub fn of(world: &SimWorld) -> Self {
        let n = world.players.len();
        let mut squads = vec![0usize; n];
        let mut models = vec![0u32; n];
        for sq in world.squads.values() {
            let i = usize::from(sq.owner);
            if i < n {
                squads[i] += 1;
                models[i] += sq.models;
            }
        }
        Self {
            tick: world.tick,
            state_hash: world.state_hash(),
            team_vp: world.team_vp,
            winner: world.winner_team,
            squads,
            models,
        }
    }
}

/// Play an AI-vs-AI match for `ticks` (the soak harness's AI cadence: every player decides
/// every 4th tick) and record every command it gives.
pub fn record_match(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    setup: &MatchSetup,
    ticks: u64,
    map_path: &str,
    houses: Option<&poz2_vfs::Vfs>,
) -> (SimWorld, RecordedReplay) {
    let map_name = map.info.scenario_name.clone();
    let mut world = crate::soak_test::soak_world(map, stats, setup, houses);
    let mut ais = crate::soak_test::soak_ais(&world, None);
    let mut commands = Vec::new();
    for _ in 0..ticks {
        if world.winner_team.is_some() {
            break;
        }
        if world.tick.is_multiple_of(4) {
            let n = world.players.len();
            let mut all = Vec::with_capacity(n);
            for (pid, ai) in ais.iter_mut().enumerate().take(n) {
                let obs = world.observe(pid as u8);
                all.push((pid as u8, ai.decide(&obs)));
            }
            for (pid, cmds) in all {
                commands.extend(cmds.iter().cloned().map(|c| (world.tick, pid, c)));
                world.apply_commands(pid, &cmds);
            }
        }
        world.step();
    }
    let replay = RecordedReplay {
        version: REPLAY_FORMAT_VERSION,
        name: format!("soak {map_name} seed {}", setup.seed),
        is_autosave: false,
        timestamp_unix: 0,
        map_path: map_path.to_string(),
        map_name,
        setup: SetupRecord::from_setup(setup),
        local_player_id: 0,
        total_ticks: world.tick,
        commands,
        player_loadouts: Vec::new(),
    };
    (world, replay)
}

/// Play `replay` back from tick 0 on a fresh world: each command goes in at its recorded
/// tick, before that tick's step, exactly as the client's playback feeds them.
pub fn play_back(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    replay: &RecordedReplay,
    houses: Option<&poz2_vfs::Vfs>,
) -> SimWorld {
    let mut world = crate::soak_test::soak_world(map, stats, &replay.setup.to_setup(), houses);
    let mut next = 0usize;
    while world.tick < replay.total_ticks && world.winner_team.is_none() {
        while let Some((tick, pid, _)) = replay.commands.get(next).filter(|c| c.0 <= world.tick) {
            let (tick, pid) = (*tick, *pid);
            // One `apply_commands` call per (tick, player) run, as the AI gave them.
            let start = next;
            while replay
                .commands
                .get(next)
                .is_some_and(|c| c.0 == tick && c.1 == pid)
            {
                next += 1;
            }
            let batch: Vec<SimCommand> = replay.commands[start..next]
                .iter()
                .map(|c| c.2.clone())
                .collect();
            world.apply_commands(pid, &batch);
        }
        world.step();
    }
    world
}

/// The result of one record → bytes → parse → play back round trip.
#[derive(Debug, Clone)]
pub struct ReplayCheck {
    pub commands: usize,
    pub bytes: usize,
    pub recorded: MatchOutcome,
    pub replayed: MatchOutcome,
    /// The parsed replay equals the recorded one field for field.
    pub lossless: bool,
}

impl ReplayCheck {
    pub fn passed(&self) -> bool {
        self.lossless && self.recorded == self.replayed
    }
}

/// Record a match, round-trip its replay through bytes and play it back.
pub fn verify_round_trip(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    setup: &MatchSetup,
    ticks: u64,
    map_path: &str,
    houses: Option<&poz2_vfs::Vfs>,
) -> Result<ReplayCheck> {
    let (world, replay) = record_match(map.clone(), stats.clone(), setup, ticks, map_path, houses);
    let recorded = MatchOutcome::of(&world);
    drop(world);
    let bytes = replay.to_bytes()?;
    let loaded = RecordedReplay::from_bytes(&bytes)?;
    let lossless = loaded == replay;
    let replayed = MatchOutcome::of(&play_back(map, stats, &loaded, houses));
    Ok(ReplayCheck {
        commands: replay.commands.len(),
        bytes: bytes.len(),
        recorded,
        replayed,
        lossless,
    })
}

/// One line for the soak report.
pub fn describe(name: &str, check: &ReplayCheck) -> String {
    let r = &check.recorded;
    format!(
        "replay {name}: {} commands, {} KiB .oc2rec, {} ticks, hash {:#018x} -> {:#018x}, VP {:?} -> {:?}, squads {:?} -> {:?}, models {} -> {}, lossless {} : {}",
        check.commands,
        check.bytes / 1024,
        r.tick,
        r.state_hash,
        check.replayed.state_hash,
        r.team_vp,
        check.replayed.team_vp,
        r.squads,
        check.replayed.squads,
        r.models.iter().sum::<u32>(),
        check.replayed.models.iter().sum::<u32>(),
        check.lossless,
        if check.passed() { "PASS" } else { "FAIL" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo};

    /// A small open 2v2 map: four starting positions and three victory points.
    fn tiny_2v2_map() -> ScenarioMap {
        let pt = |x: f32, y: f32, owner_id: i32, ebp: &str| MapPoint {
            x,
            y,
            owner_id,
            ebp_name: ebp.into(),
        };
        ScenarioMap {
            vfs_base: "replay-test".into(),
            info: ScenarioInfo {
                scenario_name: "replay-test".into(),
                max_players: 4,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![
                    pt(-90.0, -40.0, 0, "starting_position"),
                    pt(-90.0, 40.0, 1, "starting_position"),
                    pt(90.0, -40.0, 2, "starting_position"),
                    pt(90.0, 40.0, 3, "starting_position"),
                    pt(0.0, -50.0, -1, "victory_point"),
                    pt(0.0, 0.0, -1, "victory_point"),
                    pt(0.0, 50.0, -1, "victory_point"),
                    pt(-40.0, 0.0, -1, "strategic_point"),
                    pt(40.0, 0.0, -1, "strategic_point"),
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

    fn setup_2v2() -> MatchSetup {
        MatchSetup {
            seed: 34,
            players: vec![
                (0, Faction::UsForces),
                (0, Faction::Soviet),
                (1, Faction::Wehrmacht),
                (1, Faction::Okw),
            ],
        }
    }

    #[test]
    fn a_saved_replay_reproduces_a_four_army_match_bit_for_bit() {
        let check = verify_round_trip(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &setup_2v2(),
            1600,
            "replay-test",
            None,
        )
        .expect("round trip");
        println!("{}", describe("tiny 2v2", &check));
        assert!(
            check.commands > 50,
            "the AIs played: {} commands",
            check.commands
        );
        assert!(check.lossless, "bytes -> replay is lossless");
        assert_eq!(check.recorded.tick, 1600);
        assert_eq!(check.recorded, check.replayed);
        assert!(check.passed());
    }

    #[test]
    fn recording_does_not_change_the_match() {
        // The recorder is a bystander: the recorded match is the soak harness's match.
        let (world, _) = record_match(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &setup_2v2(),
            400,
            "replay-test",
            None,
        );
        let (plain, _) = crate::soak_test::run_match(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &setup_2v2(),
            400,
            false,
            None,
            None,
        );
        assert_eq!(world.state_hash(), plain.state_hash());
    }

    #[test]
    fn a_tampered_replay_is_caught() {
        // The comparison has teeth: drop one order and playback drifts.
        let (world, mut replay) = record_match(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &setup_2v2(),
            400,
            "replay-test",
            None,
        );
        let recorded = MatchOutcome::of(&world);
        let k = replay
            .commands
            .iter()
            .position(|c| matches!(c.2, SimCommand::Move { .. }))
            .or_else(|| (!replay.commands.is_empty()).then_some(0))
            .expect("the AIs gave orders");
        replay.commands.remove(k);
        let loaded = RecordedReplay::from_bytes(&replay.to_bytes().unwrap()).unwrap();
        let replayed = MatchOutcome::of(&play_back(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &loaded,
            None,
        ));
        assert_ne!(recorded.state_hash, replayed.state_hash);
    }

    #[test]
    fn an_oc2rec_from_a_newer_client_is_refused() {
        let (_, mut replay) = record_match(
            tiny_2v2_map(),
            ArmyStatsDb::defaults(),
            &setup_2v2(),
            8,
            "replay-test",
            None,
        );
        replay.version = REPLAY_FORMAT_VERSION + 1;
        assert!(RecordedReplay::from_bytes(&replay.to_bytes().unwrap()).is_err());
        // ... and an older file without loadouts still loads.
        replay.version = REPLAY_FORMAT_VERSION;
        let mut v: serde_json::Value = serde_json::from_slice(&replay.to_bytes().unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("player_loadouts");
        let back = RecordedReplay::from_bytes(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(back.player_loadouts.is_empty());
    }

    /// The real thing: a 2v2 on retail Langres from the local CoH2 install, 1,600 ticks.
    /// Skipped (with a note) on a machine without the game.
    #[test]
    fn a_langres_replay_round_trips_bit_for_bit() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|d| poz2_vfs::Vfs::mount(&d, "english").ok())
        else {
            eprintln!("no local Company of Heroes 2 install: Langres replay round trip skipped");
            return;
        };
        let query = "(2-4)_langres/langres";
        let map = ScenarioMap::load_from_vfs(&vfs, query).expect("Langres");
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        let check =
            verify_round_trip(map, stats, &setup_2v2(), 1600, query, None).expect("round trip");
        println!("{}", describe("langres 2v2", &check));
        assert!(check.commands > 100, "{} commands", check.commands);
        assert!(check.lossless);
        assert_eq!(check.recorded, check.replayed);
    }
}
