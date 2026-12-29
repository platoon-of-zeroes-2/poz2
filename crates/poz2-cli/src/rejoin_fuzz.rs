//! `poz2 fuzz-rejoin`: seeded matches full of drops, rejoins, AI takeovers and copilot
//! toggles, which every player has to end in the same world.
//!
//! The matches themselves are played by the `sweep` test of `poz2-net` (`rejoin_fuzzer.rs`:
//! the real session core, a virtual network and one real world per player), which this command
//! runs from the source tree. It hands every match over as a file, and each of those then goes
//! through a `.pz2rec`: written, read back, scrubbed to and fro, left in the middle for live
//! play, and the new match saved again. Every world on the way must hash as it did live.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use poz2_map::ScenarioMap;
use poz2_replay::oc2rec::{OC2REC_VERSION, Oc2Replay, RecordedCommand, ReplaySetup};
use poz2_replay::scrub::Scrubber;
use poz2_sim::{ArmyStatsDb, Faction, MatchRules, PlayerController, SimCommand, SimWorld, TeamId};
use poz2_vfs::Vfs;
use serde::Deserialize;

/// The test that plays the matches; also how the source tree is recognized.
const HARNESS: &str = "crates/poz2-net/tests/rejoin_fuzzer.rs";
/// Ticks of live play after a replay was left in the middle.
const LIVE_TICKS: u64 = 160;

#[derive(Debug, clap::Args)]
pub struct FuzzRejoinArgs {
    /// Seeds to play, each once in every mode
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u64).range(1..))]
    seeds: u64,
    /// Modes to play
    #[arg(long, value_delimiter = ',', default_value = "2v2,3v3,4v4", value_parser = ["1v1", "2v2", "3v3", "4v4"])]
    modes: Vec<String>,
    /// First seed; a broken match is played again with `--first-seed <seed> --seeds 1`
    #[arg(long, default_value_t = 1)]
    first_seed: u64,
    /// Ticks in which things go wrong (8 = 1 s); the match goes on until all have settled
    #[arg(long, default_value_t = 900)]
    ticks: u64,
    /// Play on an open field instead of the ranked maps, without the replay half
    #[arg(long)]
    field: bool,
    /// Keep the matches (`.json`) and their replays (`.pz2rec`) in this folder
    #[arg(long, value_name = "DIR")]
    keep: Option<PathBuf>,
}

/// A match as the harness writes it.
#[derive(Debug, Clone, Deserialize)]
struct PlayedMatch {
    mode: String,
    seed: u64,
    /// The ranked map, or nothing for the open field.
    map: Option<String>,
    players: Vec<(TeamId, Faction)>,
    /// The lobby's rules: they set where everybody starts.
    rules: MatchRules,
    ticks: u64,
    commands: Vec<RecordedCommand>,
    /// The state hash at the start of every tick from 0 to `ticks`.
    hashes: Vec<u64>,
}

pub fn run(args: &FuzzRejoinArgs, coh2_dir: Option<&Path>, locale: &str) -> Result<()> {
    let here = std::env::current_dir()?;
    let root = here
        .ancestors()
        .find(|dir| dir.join(HARNESS).is_file())
        .with_context(|| format!("run this inside the source tree: {HARNESS} plays the matches"))?;
    let scratch = std::env::temp_dir().join(format!("poz2-fuzz-rejoin-{}", std::process::id()));
    let dir = args.keep.clone().unwrap_or_else(|| scratch.clone());
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let dir = dir.canonicalize()?;
    let result = sweep(args, root, &dir, coh2_dir).and_then(|()| replays(args, &dir, coh2_dir, locale));
    if args.keep.is_none() {
        let _ = std::fs::remove_dir_all(&scratch);
    }
    result
}

/// Play the matches.
fn sweep(args: &FuzzRejoinArgs, root: &Path, dir: &Path, coh2_dir: Option<&Path>) -> Result<()> {
    let mut settings: Vec<(&str, OsString)> = vec![
        ("POZ2_FUZZ_SEEDS", args.seeds.to_string().into()),
        ("POZ2_FUZZ_FIRST_SEED", args.first_seed.to_string().into()),
        ("POZ2_FUZZ_TICKS", args.ticks.to_string().into()),
        ("POZ2_FUZZ_MODES", args.modes.join(",").into()),
        ("POZ2_FUZZ_FIELD", u8::from(args.field).to_string().into()),
        ("POZ2_FUZZ_MATCHES", dir.into()),
    ];
    settings.extend(coh2_dir.map(|dir| ("COH2_DIR", dir.into())));
    let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root)
        .args(["test", "--release", "-p", "poz2-net", "--test", "rejoin_fuzzer"])
        .args(["--", "--ignored", "--exact", "--nocapture", "sweep"])
        .envs(settings)
        .status()
        .context("start cargo")?;
    ensure!(status.success(), "a match came apart; see BROKEN above");
    Ok(())
}

/// Take every match in `dir` through a replay file.
fn replays(args: &FuzzRejoinArgs, dir: &Path, coh2_dir: Option<&Path>, locale: &str) -> Result<()> {
    let mut files = Vec::new();
    for mode in &args.modes {
        for seed in args.first_seed..args.first_seed + args.seeds {
            files.push(dir.join(format!("{mode}-{seed:06}.json")));
        }
    }
    let mut game: Option<(Arc<Vfs>, ArmyStatsDb)> = None;
    let (mut checked, mut without_map, mut broken) = (Checked::default(), 0, 0);
    let count = files.len();
    for file in files {
        let bytes = std::fs::read(&file).with_context(|| format!("read {}", file.display()))?;
        let played: PlayedMatch = serde_json::from_slice(&bytes).with_context(|| format!("parse {}", file.display()))?;
        let Some(name) = played.map.clone() else {
            without_map += 1;
            continue;
        };
        if game.is_none() {
            let install = poz2_vfs::discover_coh2_install(coh2_dir)?;
            let vfs = Arc::new(Vfs::mount(&install, locale)?);
            let stats = ArmyStatsDb::load_from_vfs(&vfs);
            game = Some((vfs, stats));
        }
        let (vfs, stats) = game.as_ref().expect("mounted above");
        let map = ScenarioMap::load_from_vfs(vfs, &format!("/{name}.sgb"))?;
        let began = Instant::now();
        let label = format!("{} seed {} on {name}", played.mode, played.seed);
        match check(&played, &map, stats, Some(vfs), &file.with_extension("pz2rec")) {
            Ok(one) => {
                println!("ok     replay {label} ({:.1} s): {one}", began.elapsed().as_secs_f32());
                checked.add(&one);
            }
            Err(why) => {
                println!("BROKEN replay {label}: {why:#}");
                broken += 1;
            }
        }
    }
    println!("replays: {} matches, {broken} broken: {checked}", count - without_map);
    if without_map > 0 {
        println!("{without_map} matches on the open field have no map a replay could name");
    }
    if broken > 0 {
        bail!("{broken} replays did not reproduce their match");
    }
    Ok(())
}

/// What the replay checks went through.
#[derive(Debug, Default, Clone, Copy)]
struct Checked {
    commands: usize,
    bytes: usize,
    seeks: usize,
    backwards: usize,
    resumes: usize,
    live_ticks: u64,
    live_commands: usize,
}

impl Checked {
    fn add(&mut self, o: &Self) {
        self.commands += o.commands;
        self.bytes += o.bytes;
        self.seeks += o.seeks;
        self.backwards += o.backwards;
        self.resumes += o.resumes;
        self.live_ticks += o.live_ticks;
        self.live_commands += o.live_commands;
    }
}

impl std::fmt::Display for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} orders back unchanged from {} KiB of .pz2rec, {} seeks ({} backwards), {} resumed live for {} ticks and {} new orders",
            self.commands,
            self.bytes / 1024,
            self.seeks,
            self.backwards,
            self.resumes,
            self.live_ticks,
            self.live_commands
        )
    }
}

/// Write a replay, read it back and require it to be the same.
fn through_a_file(replay: &Oc2Replay, path: &Path) -> Result<(Oc2Replay, usize)> {
    replay.write(path).with_context(|| format!("write {}", path.display()))?;
    let back = Oc2Replay::read(path).with_context(|| format!("read {}", path.display()))?;
    ensure!(back.commands == replay.commands, "the file holds other orders than were given");
    ensure!(&back == replay, "the file holds other settings than were saved");
    Ok((back, std::fs::metadata(path)?.len() as usize))
}

fn check(
    played: &PlayedMatch,
    map: &ScenarioMap,
    stats: &ArmyStatsDb,
    houses: Option<&Vfs>,
    path: &Path,
) -> Result<Checked> {
    let end = played.ticks;
    ensure!(played.hashes.len() as u64 == end + 1, "{} hashes for {end} ticks", played.hashes.len());
    let replay = Oc2Replay {
        version: OC2REC_VERSION,
        name: format!("fuzz {} seed {}", played.mode, played.seed),
        is_autosave: false,
        timestamp_unix: 0,
        map_path: map.vfs_base.clone(),
        map_name: map.info.scenario_name.clone(),
        setup: ReplaySetup { seed: played.seed, players: played.players.clone() },
        local_player_id: 0,
        total_ticks: end,
        build: poz2_version::wire_version(),
        player_names: Vec::new(),
        winner: None,
        player_loadouts: Vec::new(),
        rules: played.rules.clone(),
        computer_players: Vec::new(),
        commands: played.commands.clone(),
    };
    let start = |replay: &Oc2Replay| {
        let mut world = replay.start_world(map.clone(), stats.clone());
        if let Some(vfs) = houses {
            world.enrich_world_buildings_from_vfs(vfs);
            world.bake_house_nav();
        }
        world.continue_after_victory = true;
        world
    };
    let (back, bytes) = through_a_file(&replay, path)?;
    let mut done = Checked { commands: back.commands.len(), bytes, ..Checked::default() };
    let mut scrub = Scrubber::with_checkpoints(start(&back), back.commands.clone(), end, 96, 12)?;

    // To and fro: long jumps, single ticks back, the same tick twice, both ends.
    let mut route = vec![end / 2, end / 4, end, end.saturating_sub(1), 0, 1, end];
    let mut at = played.seed;
    for k in 0..14 {
        at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let tick = (at >> 33) % (end + 1);
        route.extend([tick, if k % 2 == 0 { tick.saturating_sub(1) } else { tick }]);
    }
    for tick in route {
        done.backwards += usize::from(tick < scrub.tick());
        done.seeks += 1;
        ensure!(scrub.seek(tick) == tick, "asked for tick {tick}, got {}", scrub.tick());
        same(scrub.world(), &played.hashes, "scrubbed")?;
    }

    for resume in [end / 3, end * 2 / 3] {
        let point = scrub.resume_at(resume);
        ensure!(point.tick == resume, "resumed at {} and not {resume}", point.tick);
        same(&point.world, &played.hashes, "resumed")?;
        let cut = point.played.len();
        ensure!(point.played == back.commands[..cut], "the resumed match has another past");
        ensure!(cut + point.discarded == back.commands.len(), "orders were lost at the resume point");

        // The old orders lead the resumed world where they led the match.
        let mut world = point.world.clone();
        let mut rest = back.commands[cut..].iter().peekable();
        while world.tick < end {
            let now = world.tick;
            let mut batches: Vec<(u8, Vec<SimCommand>)> = Vec::new();
            while let Some((_, player, command)) = rest.next_if(|c| c.0 == now) {
                match batches.last_mut().filter(|b| b.0 == *player) {
                    Some(batch) => batch.1.push(command.clone()),
                    None => batches.push((*player, vec![command.clone()])),
                }
            }
            for (player, commands) in batches {
                world.apply_commands(player, &commands);
            }
            world.step();
            same(&world, &played.hashes, "resumed and played as recorded")?;
        }

        // New orders lead elsewhere, and the match saved from there is whole.
        let (commands, live) = play_on(point.world, point.played, LIVE_TICKS);
        done.live_commands += commands.len() - cut;
        done.live_ticks += LIVE_TICKS;
        done.resumes += 1;
        let total_ticks = resume + LIVE_TICKS;
        let resumed = Oc2Replay { name: format!("{} resumed", replay.name), total_ticks, commands, ..replay.clone() };
        let (again, _) = through_a_file(&resumed, &path.with_extension(format!("resumed-{resume}.pz2rec")))?;
        let mut second = Scrubber::new(start(&again), again.commands, total_ticks)?;
        for tick in [total_ticks, resume + LIVE_TICKS / 2, resume, total_ticks - 1] {
            ensure!(second.seek(tick) == tick, "the resumed match has no tick {tick}");
            let expected = live[(tick - resume) as usize];
            ensure!(second.world().state_hash() == expected, "the resumed match plays back otherwise at tick {tick}");
        }
    }
    Ok(done)
}

fn same(world: &SimWorld, hashes: &[u64], how: &str) -> Result<()> {
    let (tick, hash) = (world.tick, world.state_hash());
    let expected = hashes[tick as usize];
    ensure!(hash == expected, "{how}: tick {tick} hashes to {hash:016x}, live it was {expected:016x}");
    Ok(())
}

/// Play on live with an AI on every seat and copilots that go on and off. Returns every order
/// since the start of the match, and the hash at the start of each new tick.
fn play_on(mut world: SimWorld, mut commands: Vec<RecordedCommand>, ticks: u64) -> (Vec<RecordedCommand>, Vec<u64>) {
    let mut ais = crate::soak_test::soak_ais(&world, None);
    let mut hashes = vec![world.state_hash()];
    for _ in 0..ticks {
        let tick = world.tick;
        let mut orders: Vec<(u8, Vec<SimCommand>)> = Vec::new();
        for (player, ai) in ais.iter_mut().enumerate() {
            let player = player as u8;
            let mut own = Vec::new();
            if tick % 13 == u64::from(player) {
                own.push(SimCommand::SetAiTakeover { enabled: !world.is_ai_takeover(player) });
            }
            if tick.is_multiple_of(4) {
                own.extend(ai.decide(&world.observe(player)));
            }
            if !own.is_empty() {
                orders.push((player, own));
            }
        }
        for (player, own) in orders {
            commands.extend(own.iter().cloned().map(|c| (tick, player, c)));
            world.apply_commands(player, &own);
        }
        world.step();
        hashes.push(world.state_hash());
    }
    (commands, hashes)
}

#[cfg(test)]
mod tests {
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo};

    use super::*;

    /// Two rows of starts 100 m apart with points between them.
    fn field(seats: usize) -> ScenarioMap {
        let point = |x: f32, y: f32, owner_id: i32, name: &str| MapPoint { x, y, owner_id, ebp_name: name.into() };
        let per_side = seats / 2;
        let row = |k: usize| (k as f32 - (per_side as f32 - 1.0) / 2.0) * 36.0;
        let mut points: Vec<MapPoint> = (0..seats)
            .map(|i| {
                let x = if i < per_side { -50.0 } else { 50.0 };
                point(x, row(i % per_side), i as i32, "starting_position")
            })
            .collect();
        points.extend([-45.0, 0.0, 45.0].map(|y| point(0.0, y, -1, "victory_point")));
        points.extend([-20.0, 20.0].map(|x| point(x, 10.0, -1, "strategic_point")));
        ScenarioMap {
            vfs_base: "fuzz-field".into(),
            info: ScenarioInfo {
                scenario_name: "fuzz field".into(),
                max_players: seats as u32,
                playable_width: 256.0,
                playable_height: 256.0,
                points,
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

    fn chaotic_match(players: Vec<(TeamId, Faction)>, rules: MatchRules, ticks: u64) -> (PlayedMatch, ScenarioMap) {
        let map = field(players.len());
        let setup = poz2_sim::MatchSetup { seed: 7, players: players.clone() };
        let mut world =
            SimWorld::from_map_with_rules(map.clone(), ArmyStatsDb::defaults(), &setup, &rules);
        world.continue_after_victory = true;
        let (commands, hashes) = play_on(world, Vec::new(), ticks);
        let mode = format!("{0}v{0}", players.len() / 2);
        (PlayedMatch { mode, seed: 7, map: None, players, rules, ticks, commands, hashes }, map)
    }

    fn check_in_a_folder(name: &str, played: &PlayedMatch, map: &ScenarioMap) -> Result<Checked> {
        let dir = std::env::temp_dir().join(format!("poz2-rejoin-fuzz-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let result = check(played, map, &ArmyStatsDb::defaults(), None, &dir.join("match.pz2rec"));
        std::fs::remove_dir_all(&dir)?;
        result
    }

    #[test]
    fn chaotic_matches_survive_the_file_the_timeline_and_resuming_live() {
        use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
        let two = vec![(0, UsForces), (0, British), (1, Okw), (1, Wehrmacht)];
        let four = [(0, Soviet), (0, UsForces), (0, British), (0, Soviet), (1, Okw), (1, Wehrmacht), (1, Okw), (1, Wehrmacht)];
        for (name, players, rules, ticks) in [
            ("2v2", two, MatchRules::default(), 480),
            ("4v4", four.to_vec(), MatchRules::lobby_default(), 240),
        ] {
            let (played, map) = chaotic_match(players, rules, ticks);
            let takeovers = played.commands.iter().filter(|c| matches!(c.2, SimCommand::SetAiTakeover { .. })).count();
            assert!(takeovers > 50, "{takeovers} takeovers");
            let checked = check_in_a_folder(name, &played, &map).unwrap_or_else(|why| panic!("{name}: {why:#}"));
            assert_eq!((checked.commands, checked.resumes), (played.commands.len(), 2));
            assert!(checked.backwards >= 10 && checked.live_commands > 0, "{checked}");
        }
    }

    #[test]
    fn a_replay_that_plays_otherwise_is_noticed() {
        let players = vec![(0, Faction::Soviet), (0, Faction::British), (1, Faction::Okw), (1, Faction::Wehrmacht)];
        let (mut played, map) = chaotic_match(players, MatchRules::default(), 120);
        let at = played.commands.iter().position(|c| matches!(c.2, SimCommand::SetAiTakeover { .. })).unwrap();
        played.commands.remove(at);
        let why = check_in_a_folder("teeth", &played, &map).unwrap_err().to_string();
        assert!(why.contains("live it was"), "{why}");
    }
}
