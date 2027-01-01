use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use poz2_map::{ScenarioMap, scan_official_mp_maps};
use poz2_replay::{PbgidIndex, ReplayCommandKind, ReplayFile};
use poz2_rgd::{KeyDictionary, RgdFile, UcsTable};
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, PlayerController, SIM_TICK_HZ, SimWorld};
use poz2_vfs::{ModOrigin, ModRegistry, Vfs, discover_coh2_install, native_mods_dir};

mod ai_bench;
mod ai_evolve;
mod ai_rubric;
mod audit_replay;
mod deep_audit;
mod encyclopedia_stats;
mod map_audit;
mod map_check;
mod mod_check;
mod movement_truth;
mod pack_assets;
mod parity_audit;
mod rejoin_fuzz;
mod replay_index;
mod release_cmd;
mod replay_roundtrip;
mod research_paths;
mod soak_test;
mod squad_kit_audit;
mod tournament;
mod truth_extract;
mod unit_stats;
mod upgrades_audit;
mod walk_decks;

#[derive(Parser)]
#[command(
    name = "poz2",
    version = poz2_version::VERSION_WITH_SHA,
    about = "Platoon of Zeroes 2 (POZ2): clean-room open-source engine tools & headless sim, compatible with Company of Heroes 2"
)]
struct Cli {
    /// Path to your local Company of Heroes 2 installation (auto-detected from Steam if omitted)
    #[arg(long, global = true)]
    coh2_dir: Option<PathBuf>,

    /// Locale for speech archives (default: english)
    #[arg(long, global = true, default_value = "english")]
    locale: String,

    #[command(subcommand)]
    command: Commands,
}

const PACK_ASSETS_ABOUT: &str = "\
Copy only the CoH2 files POZ2 reads into a compact folder, for your own local use.

Packed: attributes, multiplayer maps, models, textures, interface, sound, music, gameplay \
speech, the text of your --locale, and RelicCoH2.exe (never run; the names of the attribute \
keys are read from it). Left out: campaign movies, campaign, Ardennes Assault and Theater of \
War maps and speech, low-detail archives, other languages and numbered vehicle paint schemes.

Point POZ2 at the folder with --coh2-dir, COH2_DIR or coh2_path.txt. Test it there before you \
uninstall the game. The game itself cannot run from it. Workshop maps are not copied: POZ2 \
finds them in your Documents folder on Windows and beside the Steam library on Linux; put \
their .sga files in the packed folder's own mods/ folder to keep them.";

#[derive(Subcommand)]
enum Commands {
    /// Detect CoH2 install, mount RelicCoH2.module + SGA v7 archives, and print summary stats
    Info,
    /// List or search files inside the mounted VFS
    Ls {
        /// Optional substring filter
        #[arg(default_value = "")]
        query: String,
        /// Maximum entries to display
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
    /// Extract a single file from the VFS (verifying CRC32)
    Extract {
        /// VFS path (e.g. attrib/abilities/blank_ability_slot.rgd)
        vfs_path: String,
        /// Output file path
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Decode an RGD attribute file into JSON using Bob Jenkins lookup2 key resolution
    Rgd {
        /// VFS path to an .rgd file
        vfs_path: String,
    },
    /// Copy only the CoH2 files POZ2 reads into a compact folder, for your own local use
    #[command(before_long_help = pack_assets::LEGAL_NOTICE, long_about = PACK_ASSETS_ABOUT)]
    PackAssets {
        /// Folder to write: new, empty, or an earlier pack; never inside a git repository
        out_dir: PathBuf,
        /// Show what would be copied and the sizes before and after; write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Check a community map file: players, bounds, starts, sectors, cover, its SHA-256 and
    /// everything wrong with it. Exits non-zero when the map is broken
    MapCheck {
        /// An .sga map archive, or an .sgb with its .info beside it
        path: PathBuf,
    },
    /// Check a native mod pack, or every pack in a folder: manifest, dependencies, SHA-256,
    /// each override and new squad, and scenario scripts. Exits non-zero when one is broken
    ModCheck {
        /// A folder with a poz2-mod.toml or poz2-mod.json, or a folder of such folders
        path: PathBuf,
    },
    /// Inspect a CoH2 scenario (.info + .sgb heightfield & impassability) and print ASCII overview
    Map {
        /// Scenario name or substring (e.g. 2p_coh2_resistance, langreskaya)
        query: String,
        /// Preview width in characters
        #[arg(long, default_value_t = 64)]
        cols: usize,
        /// Preview height in characters
        #[arg(long, default_value_t = 32)]
        rows: usize,
    },
    /// Run a headless deterministic 8 Hz skirmish benchmark on a real CoH2 map with no-cheat AIs
    SimBench {
        /// Scenario name or substring
        query: String,
        /// Number of simulation ticks (8 ticks = 1 simulated second; 4800 = 10 minutes)
        #[arg(long, default_value_t = 4800)]
        ticks: u64,
        /// Deterministic RNG seed
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Team 0 faction: soviet, german, aef, west_german, british
        #[arg(long, default_value = "soviet")]
        team0_faction: String,
        /// Team 1 faction: german, west_german, soviet, aef, british
        #[arg(long, default_value = "german")]
        team1_faction: String,
        /// Player count (2=1v1, 4=2v2, 6=3v3, 8=4v4)
        #[arg(long, default_value_t = 2)]
        players: usize,
        /// Also verify determinism by running a second time and comparing final state hashes
        #[arg(long)]
        verify_determinism: bool,
    },
    /// Play a recorded match again and check every order against what its player could see
    ///
    /// Lists attack, snare and ability orders on enemies hidden in the fog of war, and blind
    /// barrages that hit too often for luck, with a verdict for each player: Clean, Advisory
    /// or Suspicious. Audit with the build that recorded the match; with another one nobody is
    /// called more than Advisory.
    #[command(name = "audit-replay")]
    AuditReplay {
        /// The `.pz2rec` file (or an older `.oc2rec`)
        path: PathBuf,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Fuzz drops, rejoins, AI takeovers and copilot toggles over whole matches, then take each
    /// one through a `.pz2rec`; every world must stay bit-identical (source tree and cargo needed)
    FuzzRejoin(rejoin_fuzz::FuzzRejoinArgs),
    /// Headless AI-vs-AI soak test across all 5 armies and 5 official maps, asserting
    /// determinism, finite in-bounds units, exact popcap, no stuck squads and live tech/economy
    SoakTest {
        /// Simulation ticks per scenario (8 ticks = 1 s; 4800 = 10 minutes)
        #[arg(long, default_value_t = 4800)]
        ticks: u64,
        /// Run the full 20-minute soak (9600 ticks)
        #[arg(long)]
        full: bool,
        /// Milestone 62: run the extended soak instead (seven more matches: Red Ball Express,
        /// Steppes, Lienne Forest, General Mud and City 17 winter 4v4, Minsk Pocket and
        /// Langres 2v2, every army in different seats), with level 18 vs 16 AIs unless
        /// --ai-level-t0/--ai-level-t1 say otherwise
        #[arg(long)]
        extended: bool,
        /// Run every scenario twice and require identical final state hashes
        #[arg(long)]
        verify_determinism: bool,
        /// Only run scenarios whose name contains this text (langres, minsk, redball, city, nordwind)
        #[arg(long)]
        only: Option<String>,
        /// Deterministic RNG seed
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Milestone 71: run every scenario on this many seeds (`--seed`, `--seed` + 1, ...)
        #[arg(long, default_value_t = 1)]
        seeds: u64,
        /// With --seeds: matches played at the same time (a determinism check counts twice)
        #[arg(long, default_value_t = 10)]
        jobs: usize,
        /// Print every player's line and up to 40 violations per kind
        #[arg(long)]
        verbose: bool,
        /// Debug: print one squad's state every tick, as `squad_id:from_tick:to_tick`
        #[arg(long)]
        trace_squad: Option<String>,
        /// Debug: print every squad and building of one player, as `player_id:every_ticks`
        #[arg(long)]
        dump_player: Option<String>,
        /// Also record each scenario's AI commands into an `.oc2rec` replay, round-trip it
        /// through bytes, play it back on a fresh world and require a bit-identical end
        /// state (hash, VP, squads), over `--replay-ticks` ticks
        #[arg(long)]
        verify_replay: bool,
        /// Ticks of each `--verify-replay` match (8 ticks = 1 s)
        #[arg(long, default_value_t = 1600)]
        replay_ticks: u64,
        /// Milestone 45: play team 0 with self-paced level-N AIs (1-20; needs --ai-level-t1)
        #[arg(long, requires = "ai_level_t1")]
        ai_level_t0: Option<u8>,
        /// Milestone 45: play team 1 with self-paced level-N AIs (1-20; needs --ai-level-t0)
        #[arg(long, requires = "ai_level_t0")]
        ai_level_t1: Option<u8>,
    },
    /// Milestone 45: headless level-vs-level AI tournament. Every matchup runs with level A
    /// on each side (map side and army swapped), so only the level differs. Zero resource
    /// cheats: every level gets identical resources, income, popcap, stats and fog of war
    AiBench {
        /// Level A (1-20)
        #[arg(long, default_value_t = 20)]
        level_a: u8,
        /// Level B (1-20)
        #[arg(long, default_value_t = 5)]
        level_b: u8,
        /// Soak map name (langres, minsk, redball, city, nordwind) or a scenario query
        #[arg(long, default_value = "langres")]
        map: String,
        /// Comma-separated 1v1 army pairs (sov, ost, usf, okw, ukf)
        #[arg(long, default_value = "sov:ost,usf:ost,ukf:okw,okw:sov,usf:okw")]
        matchups: String,
        /// Seeds per matchup (first seed, first seed + 1, ...)
        #[arg(long, default_value_t = 1)]
        seeds: u64,
        /// First seed
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Ticks per match (8 ticks = 1 s; 9600 = 20 minutes)
        #[arg(long, default_value_t = 9600)]
        ticks: u64,
        /// Replay every match and require an identical final state hash
        #[arg(long)]
        verify_determinism: bool,
        /// Debug: print one player's economy and army, as `player_id:every_ticks`
        #[arg(long)]
        dump_player: Option<String>,
    },
    /// Milestone 74: 5×5 faction tournament, determinism, `.oc2rec` replay and mid-match save/load.
    ///
    /// No flags runs a short smoke. `--full` is the 20-minute 25-matchup matrix (1v1 Langreskaya,
    /// 2v2 Minsk Pocket, 4v4 Red Ball Express), the faction/mirror/4v4 determinism set, and the
    /// tick 2400/4800 save/load through tick 7200. Every seat is the same zero-cheat AI level.
    Tournament {
        /// Matrix tick count. `0` picks the phase default (smoke 200, full matrix 9600).
        #[arg(long, default_value_t = 0)]
        ticks: u64,
        /// 20-minute matrix, determinism/replay stress, and mid-match save/load
        #[arg(long)]
        full: bool,
        /// Only the 25-matchup matrix
        #[arg(long)]
        matrix: bool,
        /// Only the faction, mirror-team and 4v4 determinism / `.oc2rec` set
        #[arg(long)]
        stress: bool,
        /// Only the mid-match snapshot save/load
        #[arg(long)]
        save_load: bool,
        /// Milestone 85: twenty-minute matches at several seeds and AI levels, each played
        /// again, replayed from its `.oc2rec` and loaded at three ticks, every field of the
        /// world compared at 24 marks
        #[arg(long)]
        torture: bool,
        /// Seeds of the torture set
        #[arg(long, default_value_t = 4)]
        seeds: u64,
        /// Deterministic RNG seed
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Equal zero-cheat AI level for every seat (1-20)
        #[arg(long, default_value_t = 10)]
        level: u8,
        /// Matches played at once (`0` picks a cap from the machine)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Only matchups whose label contains this text
        #[arg(long)]
        only: Option<String>,
    },
    /// Milestone 85: how well the AIs fight, in numbers. Every army against every army (25
    /// pairings a seed): win record, the 5x5 matrix of victory-point leads, squads and
    /// vehicles lost, time in cover, blasts taken, gun facing, tech times, movement counts
    #[command(name = "gameplay-bench")]
    GameplayBench {
        /// AI level (1-20)
        #[arg(long, default_value_t = 10)]
        level_a: u8,
        /// AI level of the other side (1-20): each pairing is then played with either side
        /// on either level, and the figures are given per level
        #[arg(long)]
        level_b: Option<u8>,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Seeds per pairing
        #[arg(long, default_value_t = 1)]
        seeds: u64,
        /// Ticks per match (9600 = 20 minutes)
        #[arg(long, default_value_t = 9600)]
        ticks: u64,
        /// Scenario queries, comma-separated
        #[arg(long, value_delimiter = ',', default_value = "(2-4)_langres/langres")]
        maps: Vec<String>,
        /// Players a side
        #[arg(long, default_value_t = 1)]
        side: usize,
        /// Matches at once (`0`: up to 12)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Only pairings containing this text (`ukf:`, `sov:ost`)
        #[arg(long)]
        only: Option<String>,
        /// AIs without the map's cover, as the harness ran before BUG-482
        #[arg(long)]
        blind: bool,
        /// Print the first N movement jerks of each kind per match
        #[arg(long, default_value_t = 0)]
        cases: usize,
        /// Print every match
        #[arg(long)]
        verbose: bool,
        /// Debug: print one squad and its orders tick by tick, as `id:from_tick:to_tick`
        #[arg(long)]
        trace: Option<String>,
        /// Debug: print a player's points and squads at intervals, as `player:seconds`
        #[arg(long)]
        watch: Option<String>,
    },
    /// Milestone 86: what an AI change is worth. Every pairing is played twice with the two
    /// AIs in either seat; prints manpower bled, squads wiped, vehicles brought home, points
    /// and fuel held, resources left lying, tactics used, and one score out of a hundred
    #[command(name = "ai-rubric")]
    AiRubric {
        /// The AI judged: `default` or `none` (the rules of Milestone 85), then `+rule`,
        /// `-rule`, `L12`, `cmd=<server id>`, `strat=<key>`, `want=<role>:<after>:<many>`,
        /// `weights=<file>`, comma-separated
        #[arg(long, default_value = "default", allow_hyphen_values = true)]
        a: String,
        /// The AI it plays against
        #[arg(long, default_value = "none", allow_hyphen_values = true)]
        b: String,
        /// AI level of both, unless one says otherwise (1-20)
        #[arg(long, default_value_t = 20)]
        level: u8,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Seeds per pairing
        #[arg(long, default_value_t = 2)]
        seeds: u64,
        /// Ticks per match (9600 = 20 minutes)
        #[arg(long, default_value_t = 9600)]
        ticks: u64,
        /// Scenario queries, comma-separated
        #[arg(long, value_delimiter = ',', default_value = "(2-4)_langres/langres")]
        maps: Vec<String>,
        /// Players a side
        #[arg(long, default_value_t = 1)]
        side: usize,
        /// Matches at once (`0`: up to 12)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Only pairings containing this text (`ukf:`, `sov:ost`)
        #[arg(long)]
        only: Option<String>,
        /// Every army against every army, not only Allies against Axis
        #[arg(long)]
        all_pairs: bool,
        /// List the rules and the levels that play them
        #[arg(long)]
        rules: bool,
        /// Instead: try every commander (`commanders`) or strategy (`strategies`) of this
        /// army, as `commanders:usf`, against the usual enemies
        #[arg(long, conflicts_with_all = ["survey", "growth", "verbose", "a_army"])]
        choices: Option<String>,
        /// Also print the squad buttons that could have been pressed, and how often
        #[arg(long)]
        survey: bool,
        /// Only matches in which A plays this army
        #[arg(long = "as")]
        a_army: Option<String>,
        /// Also print how every army and its enemies grow: ground, squads, men, manpower
        #[arg(long)]
        growth: bool,
        /// Print one line per match
        #[arg(long)]
        verbose: bool,
        /// Also write every match and the sums of both sides to this file, as JSON
        #[arg(long)]
        json: Option<PathBuf>,
    },
    /// Teach the AI's decision model by self-play: every generation moves its weights at random,
    /// plays both ways against each other in either seat, and steps to where the rubric is higher
    #[command(name = "ai-evolve")]
    AiEvolve {
        /// `map:players a side:ticks:directions a generation[:weight]`, comma-separated
        #[arg(long, value_delimiter = ',')]
        fields: Vec<String>,
        #[arg(long, default_value_t = 4)]
        generations: u64,
        /// Weights to begin with: `game`, `untaught` or a file
        #[arg(long, default_value = "untaught")]
        from: String,
        /// Move only weights whose name holds one of these texts, comma-separated
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// How far a weight is moved to try it
        #[arg(long, default_value_t = 0.3)]
        sigma: f32,
        /// How far a generation steps, in parts of that
        #[arg(long, default_value_t = 0.5)]
        step: f32,
        /// How much of the generations before is remembered
        #[arg(long, default_value_t = 0.8)]
        keep: f32,
        #[arg(long, default_value_t = 7)]
        seed: u64,
        #[arg(long, default_value_t = 20)]
        level: u8,
        /// What both sides play besides, as for `ai-rubric --a`
        #[arg(long, default_value = "default", allow_hyphen_values = true)]
        rules: String,
        /// Folder for the weights of every generation
        #[arg(long, default_value = "weights")]
        out: PathBuf,
        /// Matches at once (`0`: up to 12)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Instead: print a file of weights as the source of `ai_decision_weights.rs`
        #[arg(long)]
        print: Option<String>,
    },
    /// Milestone 85: how smoothly infantry walks on Langres, Crossing in the Woods, Minsk
    /// Pocket and The Steppes: squads marching with nobody to fight, then AI matches
    #[command(name = "movement-bench")]
    MovementBench {
        /// Ticks per march and per match
        #[arg(long, default_value_t = 4800)]
        ticks: u64,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// AI level of the matches
        #[arg(long, default_value_t = 10)]
        level: u8,
        /// Scenario queries instead of the four audit maps, comma-separated
        #[arg(long, value_delimiter = ',')]
        maps: Vec<String>,
        /// Runs at once (`0`: up to 12)
        #[arg(long, default_value_t = 0)]
        jobs: usize,
        /// Print the first N jerks of each kind per run
        #[arg(long, default_value_t = 0)]
        cases: usize,
        /// Skip the AI matches
        #[arg(long)]
        march_only: bool,
        /// Debug: print one squad of every march tick by tick, as `id:from_tick:to_tick`
        #[arg(long)]
        trace: Option<String>,
        /// Instead: on every ranked map, squads of this army retreat home from all round
        /// every start position, and every one must get there
        #[arg(long)]
        homecoming: Option<String>,
        /// With --homecoming: every building of the army stands in each base, and a squad of
        /// every kind has to get out of it too
        #[arg(long)]
        full_base: bool,
    },
    /// Milestone 62: audit every map of the retail ranked pool (50 maps, 1v1 to 4v4) from
    /// the installed game: spawns, base exits, capture points, cross-map routes, bridges,
    /// garrison doors and wall coverage, for infantry and light, medium and heavy tanks
    #[command(name = "ranked-map-audit")]
    RankedMapAudit {
        /// Only audit maps whose file stem contains this text
        #[arg(long)]
        only: Option<String>,
        /// Print every finding and every unhandled prop stem
        #[arg(long)]
        verbose: bool,
        /// Also write the findings as JSON to this file
        #[arg(long)]
        json: Option<PathBuf>,
        /// Debug: instead of auditing, print the nav grid round a spot as `x,z,radius`
        #[arg(long, allow_hyphen_values = true)]
        picture: Option<String>,
        /// Also drive real units over every map: infantry, a T-70, a T-34/76 and a heavy
        /// tank from each team tour every capture point and both bases on the live sim
        #[arg(long)]
        walk: bool,
    },
    /// List all playable official CoH2 multiplayer maps discovered in the mounted VFS
    Maps {
        /// Optional player-count filter (2, 4, 6, 8)
        #[arg(long)]
        players: Option<u32>,
    },
    /// Index a directory of CoH2 `.rec` replays into JSON outside the git repo.
    ///
    /// Writes `replay-index.json` and `player-profiles.json`.
    #[command(name = "index-replays")]
    IndexReplays {
        /// Directory of `.rec` files.
        #[arg(long, value_parser = research_paths::parse_path, default_value = replay_index::DEFAULT_REPLAY_DIR)]
        dir: PathBuf,
        /// Output directory. Refuses any path inside the git repo.
        #[arg(long, value_parser = research_paths::parse_path, default_value = replay_index::DEFAULT_OUT_DIR)]
        out_dir: PathBuf,
    },
    /// Parse a real CoH2 `.rec` replay file (map, players, build orders, APM, chat)
    Replay {
        /// Path to a `.rec` replay file (or a directory of `.rec` files)
        path: PathBuf,
        /// Max build/construction events to print per replay
        #[arg(long, default_value_t = 30)]
        build_limit: usize,
    },
    /// Print all live-decoded unit, weapon, veterancy, squad-ability, and commander stats from AttribArchive.sga + UCS
    ///
    /// Read from your own installed game and printed, never stored. Do not commit the output.
    Stats {
        /// Print GitHub-flavored Markdown tables by faction: squads, HP / armor / ranges,
        /// weapons, veterancy and commanders
        #[arg(long)]
        markdown: bool,
        /// Only units whose name or retail blueprint contains this text (case-insensitive),
        /// from every faction
        #[arg(long, value_name = "SUBSTRING")]
        unit: Option<String>,
        /// Only the SHA-256 over every stat, and whether it is that of the unmodified retail
        /// game: what lobbies and ranked servers compare
        #[arg(long, conflicts_with_all = ["markdown", "unit"])]
        hash: bool,
    },
    /// Write the combat stats of your installed game for the encyclopedia of a `poz2-web` site
    /// (`poz2-web serve --stats-json`).
    ///
    /// Numbers and blueprint names only: no texts, no names and no icons of the game. Mods stay
    /// out, and anything but the unmodified retail stats is refused. Do not commit the file.
    #[command(name = "export-encyclopedia-stats")]
    ExportEncyclopediaStats {
        /// Output JSON path (parent directories are created). Refuses paths inside the git repo.
        #[arg(long)]
        out: PathBuf,
    },
    /// List discovered native POZ2 mods and retail Steam Workshop .sga packs
    Mods,
    /// Dump all-5-faction retail squad, building, commander, and bulletin truth as JSON.
    ///
    /// The file is written outside the git repo. The default path is the local audit cache.
    #[command(name = "export-truth")]
    ExportTruth {
        /// Output JSON path (parent directories are created). Refuses paths inside the git repo.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Dump retail movement, kinematics, and all five faction tech trees from AttribArchive.sga.
    ///
    /// Writes movement and tech JSON outside the git repo. Reverse speed is recorded only when
    /// the attribute exists: retail reverse is a turn-plan step, not a speed scalar.
    #[command(name = "export-movement-truth")]
    ExportMovementTruth {
        /// Movement JSON path. Refuses any path inside the git repo.
        #[arg(long)]
        movement_out: Option<PathBuf>,
        /// Tech-tree JSON path. Refuses any path inside the git repo.
        #[arg(long)]
        tech_out: Option<PathBuf>,
    },
    /// Dump every retail building upgrade, squad upgrade, and the 68 multiplayer commanders.
    ///
    /// Walks AttribArchive.sga for all five factions. The JSON is written outside the git repo.
    #[command(name = "export-upgrades-audit")]
    ExportUpgradesAudit {
        /// Output JSON path. Refuses any path inside the git repo.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Compare POZ2 sim tables with the all-faction retail truth JSON.
    ///
    /// Scores building costs, HQ tech, squad blueprints, signature abilities, and
    /// squad upgrades for Soviet, Wehrmacht, US Forces, OKW, and British Forces.
    /// The report is written outside the git repo.
    #[command(name = "parity-audit")]
    ParityAudit {
        /// Output JSON path (parent directories are created). Refuses paths inside the git repo.
        #[arg(long, value_parser = research_paths::parse_path, default_value = parity_audit::DEFAULT_REPORT_OUT)]
        out: PathBuf,
    },
    /// Full-spectrum retail deep audit of eight former blind spots.
    ///
    /// Grenades and mines, squad upgrades and slots, command-card ui_position, base stampers,
    /// off-map call-ins, caches and economy constants, weapon arcs and audio, and the Jaeger
    /// Command Squad, read live from AttribArchive.sga, Data/Art (.stamp, .rgm), coh2ui.gfx and
    /// Sound*.sga. The JSON is written outside the git repo.
    #[command(name = "deep-audit")]
    DeepAudit {
        /// Output JSON path. Refuses any path inside the git repo.
        #[arg(long, value_parser = research_paths::parse_path, default_value = deep_audit::DEFAULT_OUT)]
        out: PathBuf,
    },
    /// Per-squad retail kit audit of every playable multiplayer squad, diffed against POZ2.
    ///
    /// Reads each squad's abilities, upgrades, construction menus and crew / weapon slots from
    /// AttribArchive.sga (UCS names, coh2ui.gfx icons, barrage salvos and fire cycles), spawns
    /// the same squad in a headless sim, and diffs its live kit (squad_retail_abilities,
    /// squad_retail_upgrades, legacy and commander upgrade offers) by exact retail stem, plus
    /// mortar barrage cadence and the high-profile regression checks. The JSON is written
    /// outside the git repo.
    #[command(name = "squad-kit-audit")]
    SquadKitAudit {
        /// Output JSON path. Refuses any path inside the git repo.
        #[arg(long, value_parser = research_paths::parse_path, default_value = squad_kit_audit::DEFAULT_OUT)]
        out: PathBuf,
    },
    /// Milestone 76: create an Ed25519 release key pair (poz2-release.key, mode 0600, and
    /// poz2-release.pub). Prints only the public key; never writes inside a git work tree.
    Keygen {
        /// Folder for the two key files (default ~/.config/poz2/release-keys)
        #[arg(long)]
        out_dir: Option<PathBuf>,
        /// Replace an existing key pair
        #[arg(long)]
        force: bool,
    },
    /// Milestone 76: sign release files, writing <file>.sig beside each. The secret key
    /// comes from --key-file or $POZ2_RELEASE_SIGNING_KEY and is never printed.
    #[command(name = "sign-release")]
    SignRelease {
        /// Files to sign (binaries, manifest.json)
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// File holding the secret key (64 hex digits)
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Milestone 76: verify a release file against its Ed25519 signature; fails on any
    /// tampering. Uses the public key baked into this build unless one is given.
    #[command(name = "verify-release")]
    VerifyRelease {
        /// File to verify
        file: PathBuf,
        /// Signature file (default <file>.sig)
        #[arg(long)]
        sig: Option<PathBuf>,
        /// Public key as 64 hex digits
        #[arg(long)]
        pubkey: Option<String>,
        /// File holding the public key
        #[arg(long)]
        pubkey_file: Option<PathBuf>,
    },
}

/// The release commands need no game install: run them before mounting anything.
fn run_release_command(command: &Commands) -> Option<Result<()>> {
    Some(match command {
        Commands::Keygen { out_dir, force } => (|| {
            let dir = match out_dir {
                Some(d) => d.clone(),
                None => release_cmd::default_key_dir().context("no home folder; pass --out-dir")?,
            };
            let public = release_cmd::keygen(&dir, *force)?;
            println!("Release key pair written to {}", dir.display());
            println!("  secret: {} (keep it private; never commit it)", release_cmd::SECRET_KEY_FILE);
            println!("  public: {}", release_cmd::PUBLIC_KEY_FILE);
            println!();
            println!("Public key (bake it in with POZ2_RELEASE_PUBKEY=<this> at build time):");
            println!("{public}");
            Ok(())
        })(),
        Commands::SignRelease { files, key_file } => (|| {
            let key = release_cmd::load_signing_key(
                key_file.as_deref(),
                std::env::var(poz2_version::release::SIGNING_KEY_ENV).ok(),
            )?;
            println!("Signing with public key {}", poz2_version::release::hex(&key.public_key()));
            for file in files {
                let sig = release_cmd::sign_file(&key, file)?;
                println!("  signed {} -> {}", file.display(), sig.display());
            }
            Ok(())
        })(),
        Commands::VerifyRelease { file, sig, pubkey, pubkey_file } => (|| {
            let key = release_cmd::resolve_public_key(pubkey.as_deref(), pubkey_file.as_deref())?;
            release_cmd::verify_file(&key, file, sig.as_deref())?;
            println!("OK: {} carries a valid Ed25519 release signature", file.display());
            Ok(())
        })(),
        _ => return None,
    })
}

/// A `--trace` argument, `squad_id:from_tick:to_tick`.
fn squad_trace(text: &str) -> Option<(u32, u64, u64)> {
    let v: Vec<u64> = text.split(':').filter_map(|p| p.parse().ok()).collect();
    (v.len() == 3).then(|| (v[0] as u32, v[1], v[2]))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(result) = run_release_command(&cli.command) {
        return result;
    }
    if let Commands::MapCheck { path } | Commands::ModCheck { path } = &cli.command {
        // Works without the game, and better with it.
        let game = discover_coh2_install(cli.coh2_dir.as_deref())
            .ok()
            .and_then(|dir| Vfs::mount(&dir, &cli.locale).ok());
        return match &cli.command {
            Commands::ModCheck { .. } => mod_check::run(path, game.as_ref()),
            _ => map_check::run(path, game.as_ref()),
        };
    }
    if let Commands::FuzzRejoin(args) = &cli.command {
        return rejoin_fuzz::run(args, cli.coh2_dir.as_deref(), &cli.locale);
    }
    let install_dir = discover_coh2_install(cli.coh2_dir.as_deref())
        .context("failed to locate local Company of Heroes 2 installation")?;

    let t0 = Instant::now();
    let mut vfs = Vfs::mount(&install_dir, &cli.locale)
        .with_context(|| format!("failed to mount VFS from {}", install_dir.display()))?;

    // Retail truth and replay blueprint names come from the clean Steam mount,
    // before any mod overlay.
    if let Commands::ExportTruth { out } = &cli.command {
        let out = out
            .clone()
            .unwrap_or_else(|| research_paths::expand(truth_extract::DEFAULT_TRUTH_OUT));
        let summary = truth_extract::export_truth(&vfs, &install_dir, &cli.locale, &out)?;
        truth_extract::print_summary(&summary);
        return Ok(());
    }
    if let Commands::ExportEncyclopediaStats { out } = &cli.command {
        return encyclopedia_stats::export(&vfs, out);
    }
    if let Commands::IndexReplays { dir, out_dir } = &cli.command {
        let report = replay_index::index_replays(&vfs, dir, out_dir)?;
        replay_index::print_report(&report);
        return Ok(());
    }
    if let Commands::AuditReplay { path, json } = &cli.command {
        return audit_replay::run(path, &vfs, *json);
    }
    if let Commands::ParityAudit { out } = &cli.command {
        let report = parity_audit::run_parity_audit(
            &vfs,
            &research_paths::expand(truth_extract::DEFAULT_TRUTH_OUT),
            out,
        )?;
        parity_audit::print_summary(&report, out);
        return Ok(());
    }
    if let Commands::ExportMovementTruth {
        movement_out,
        tech_out,
    } = &cli.command
    {
        let movement_out = movement_out
            .clone()
            .unwrap_or_else(|| research_paths::expand(movement_truth::DEFAULT_MOVEMENT_OUT));
        let tech_out = tech_out
            .clone()
            .unwrap_or_else(|| research_paths::expand(movement_truth::DEFAULT_TECH_OUT));
        let summary = movement_truth::export_movement_truth(
            &vfs,
            &install_dir,
            &cli.locale,
            &movement_out,
            &tech_out,
        )?;
        movement_truth::print_summary(&summary);
        return Ok(());
    }
    if let Commands::DeepAudit { out } = &cli.command {
        let summary = deep_audit::export_deep_audit(&vfs, &install_dir, &cli.locale, out)?;
        deep_audit::print_summary(&summary);
        return Ok(());
    }
    if let Commands::SquadKitAudit { out } = &cli.command {
        let summary =
            squad_kit_audit::export_squad_kit_audit(&vfs, &install_dir, &cli.locale, out)?;
        squad_kit_audit::print_summary(&summary);
        return Ok(());
    }
    if let Commands::Tournament {
        ticks,
        full,
        matrix,
        stress,
        save_load,
        torture,
        seeds,
        seed,
        level,
        jobs,
        only,
    } = &cli.command
    {
        let opts = tournament::TournamentOpts {
            ticks: *ticks,
            full: *full,
            matrix: *matrix,
            stress: *stress,
            save_load: *save_load,
            torture: *torture,
            seeds: *seeds,
            seed: *seed,
            level: *level,
            jobs: *jobs,
            only: only.clone(),
        };
        // Retail archives only: this returns before the mod overlay.
        match tournament::execute(&vfs, &opts) {
            Ok(text) => print!("{text}"),
            Err(text) => {
                print!("{text}");
                anyhow::bail!("m74 tournament failed");
            }
        }
        return Ok(());
    }
    if let Commands::GameplayBench {
        level_a,
        level_b,
        seed,
        seeds,
        ticks,
        maps,
        side,
        jobs,
        only,
        blind,
        cases,
        verbose,
        trace,
        watch,
    } = &cli.command
    {
        let opts = ai_bench::GameplayOpts {
            levels: [
                (*level_a).clamp(1, 20),
                level_b.unwrap_or(*level_a).clamp(1, 20),
            ],
            seed: *seed,
            seeds: *seeds,
            ticks: *ticks,
            maps: maps.clone(),
            side: (*side).clamp(1, 4),
            jobs: *jobs,
            only: only.clone(),
            blind: *blind,
            cases: *cases,
            verbose: *verbose,
            trace: trace.as_deref().and_then(squad_trace),
            watch: watch.as_deref().and_then(|w| {
                let (pid, secs) = w.split_once(':')?;
                Some((pid.trim().parse().ok()?, secs.trim().parse().ok()?))
            }),
        };
        return ai_bench::run_gameplay(&vfs, &opts);
    }
    if let Commands::AiRubric {
        a,
        b,
        level,
        seed,
        seeds,
        ticks,
        maps,
        side,
        jobs,
        only,
        all_pairs,
        rules,
        choices,
        survey,
        growth,
        a_army,
        verbose,
        json,
    } = &cli.command
    {
        if *rules {
            ai_rubric::print_rules();
            return Ok(());
        }
        let opts = ai_rubric::RubricOpts {
            sides: [
                ai_rubric::Player::parse(a, *level)?,
                ai_rubric::Player::parse(b, *level)?,
            ],
            seed: *seed,
            seeds: *seeds,
            ticks: *ticks,
            maps: maps.clone(),
            side: (*side).clamp(1, 4),
            jobs: *jobs,
            only: only.clone(),
            all_pairs: *all_pairs,
            survey: *survey,
            growth: *growth,
            verbose: *verbose,
            json: json.clone(),
            a_army: match a_army {
                Some(q) => Some(ai_bench::army(q).with_context(|| format!("no army {q}"))?),
                None => None,
            },
        };
        return match choices {
            Some(c) => ai_rubric::run_choices(&vfs, c, &opts),
            None => ai_rubric::run(&vfs, &opts),
        };
    }
    if let Commands::AiEvolve {
        fields,
        generations,
        from,
        only,
        sigma,
        step,
        keep,
        seed,
        level,
        rules,
        out,
        jobs,
        print,
    } = &cli.command
    {
        if let Some(path) = print {
            return ai_evolve::print_source(path);
        }
        return ai_evolve::run(
            &vfs,
            &ai_evolve::EvolveOpts {
                fields: fields.clone(),
                generations: *generations,
                from: from.clone(),
                only: only.clone(),
                sigma: *sigma,
                step: *step,
                keep: *keep,
                seed: *seed,
                level: *level,
                rules: rules.clone(),
                out: out.clone(),
                jobs: *jobs,
            },
        );
    }
    if let Commands::MovementBench {
        ticks,
        seed,
        level,
        maps,
        jobs,
        cases,
        march_only,
        trace,
        homecoming,
        full_base,
    } = &cli.command
    {
        let opts = ai_bench::MovementOpts {
            ticks: *ticks,
            seed: *seed,
            level: (*level).clamp(1, 20),
            maps: maps.clone(),
            jobs: *jobs,
            cases: *cases,
            march_only: *march_only,
            trace: trace.as_deref().and_then(squad_trace),
        };
        if let Some(army) = homecoming {
            let army = ai_bench::army(army)
                .with_context(|| format!("no army {army}: sov, ost, usf, okw or ukf"))?;
            return ai_bench::run_homecoming(&vfs, army, *full_base, &opts);
        }
        return ai_bench::run_movement(&vfs, &opts);
    }
    if let Commands::ExportUpgradesAudit { out } = &cli.command {
        let out = out
            .clone()
            .unwrap_or_else(|| research_paths::expand(upgrades_audit::DEFAULT_OUT));
        let summary = upgrades_audit::export_upgrades_audit(&vfs, &install_dir, &cli.locale, &out)?;
        upgrades_audit::print_summary(&summary);
        return Ok(());
    }

    // Retail files only: before any mod is laid over them.
    if let Commands::PackAssets { out_dir, dry_run } = &cli.command {
        return pack_assets::pack(&vfs, &cli.locale, out_dir, *dry_run);
    }

    let mod_registry = ModRegistry::discover(Some(&install_dir));
    let mod_overlay_files = vfs.mount_mod_overlay(&mod_registry);
    let mod_tuning = mod_registry.merged_tuning_patch();
    let mount_ms = t0.elapsed().as_millis();

    match cli.command {
        Commands::Info => {
            println!("Install dir : {}", install_dir.display());
            println!("Mount time  : {mount_ms} ms");
            println!("Archives    : {}", vfs.archive_count());
            println!("VFS files   : {}", vfs.file_count());
            let map_count = vfs.iter().filter(|e| e.vfs_path.ends_with(".sgb")).count();
            let rgd_count = vfs.iter().filter(|e| e.vfs_path.ends_with(".rgd")).count();
            println!("RGD files   : {rgd_count}");
            println!("SGB maps    : {map_count}");
        }
        Commands::Ls { query, limit } => {
            let matches = if query.is_empty() {
                vfs.iter().take(limit).collect::<Vec<_>>()
            } else {
                vfs.find(&query).into_iter().take(limit).collect::<Vec<_>>()
            };
            for entry in &matches {
                println!("{:>10}  {}", entry.uncompressed_len, entry.vfs_path);
            }
            println!("(showing {} entries)", matches.len());
        }
        Commands::Extract { vfs_path, out } => {
            let bytes = vfs.read(&vfs_path)?;
            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&out, &bytes)?;
            println!(
                "Extracted {} ({} bytes, CRC32 OK) -> {}",
                vfs_path,
                bytes.len(),
                out.display()
            );
        }
        Commands::Rgd { vfs_path } => {
            let bytes = vfs.read(&vfs_path)?;
            let rgd = RgdFile::parse(&bytes)?;
            let dict = KeyDictionary::from_coh2_dir(&install_dir);
            let json = rgd.to_json(&dict);
            println!("{}", serde_json::to_string_pretty(&json)?);
        }
        Commands::Map { query, cols, rows } => {
            let map = ScenarioMap::load_from_vfs(&vfs, &query)?;
            println!("Scenario    : {}", map.vfs_base);
            println!("Name key    : {}", map.info.scenario_name);
            println!("Max players : {}", map.info.max_players);
            println!(
                "Playable    : {:.0}m x {:.0}m",
                map.info.playable_width, map.info.playable_height
            );
            println!(
                "Heightfield : {}x{} (cell {:.2}m, elev {:.2}m .. {:.2}m)",
                map.heightfield.width,
                map.heightfield.height,
                map.heightfield.cell_size,
                map.heightfield.min_height,
                map.heightfield.max_height
            );
            if let Some(ref im) = map.impass {
                println!(
                    "Impass grid : {}x{} ({:.1}% passable)",
                    im.width,
                    im.height,
                    im.passable_ratio() * 100.0
                );
            }
            println!("Map points  : {}", map.info.points.len());
            println!("\nLegend: H=HQ  V=Victory  F=Fuel  M=Munition  S=Strategic  X=Impassable");
            print!("{}", map.render_ascii_preview(cols, rows));
        }
        Commands::SimBench {
            query,
            ticks,
            seed,
            team0_faction,
            team1_faction,
            players,
            verify_determinism,
        } => {
            let map = ScenarioMap::load_from_vfs(&vfs, &query)?;
            let mut stats = ArmyStatsDb::load_from_vfs(&vfs);
            stats.apply_tuning_patch(&mod_tuning);
            let f0 = Faction::from_code(&team0_faction).unwrap_or(Faction::Soviet);
            let f1 = Faction::from_code(&team1_faction).unwrap_or(Faction::Wehrmacht);
            let count = (players.clamp(2, 8) / 2) * 2;
            let setup = MatchSetup {
                seed,
                players: (0..count)
                    .map(|i| {
                        let t = (i % 2) as u8;
                        (t, if t == 0 { f0 } else { f1 })
                    })
                    .collect(),
            };
            let (hash1, summary1, elapsed1) = run_bench(map.clone(), stats.clone(), ticks, &setup);
            let sim_secs = ticks as f64 / f64::from(SIM_TICK_HZ);
            let speedup = sim_secs / elapsed1.max(1e-6);
            println!("{summary1}");
            println!(
                "Bench       : {} ticks ({:.1}s sim time) in {:.2} ms ({:.0}x realtime)",
                ticks,
                sim_secs,
                elapsed1 * 1000.0,
                speedup
            );
            println!("State hash  : {hash1:#018x}");

            if verify_determinism {
                let (hash2, _, _) = run_bench(map, stats, ticks, &setup);
                if hash1 == hash2 {
                    println!("Determinism : PASS (identical hash {hash2:#018x})");
                } else {
                    anyhow::bail!("Determinism FAIL: run1={hash1:#018x} != run2={hash2:#018x}");
                }
            }
        }
        Commands::FuzzRejoin(_) => {
            unreachable!("fuzz-rejoin is handled before mounting the game");
        }
        Commands::SoakTest {
            ticks,
            full,
            extended,
            verify_determinism,
            only,
            seed,
            seeds,
            jobs,
            verbose,
            trace_squad,
            dump_player,
            verify_replay,
            replay_ticks,
            ai_level_t0,
            ai_level_t1,
        } => {
            let levels = ai_level_t0
                .zip(ai_level_t1)
                .map(|(a, b)| [a.clamp(1, 20), b.clamp(1, 20)])
                .or(extended.then_some([18, 16]));
            let dump = dump_player.as_deref().and_then(|t| {
                let v: Vec<u64> = t.split(':').filter_map(|p| p.parse().ok()).collect();
                (v.len() == 2).then(|| (v[0] as u8, v[1]))
            });
            let trace = trace_squad.as_deref().and_then(squad_trace);
            let ticks = if full { 9600 } else { ticks };
            let mut stats = ArmyStatsDb::load_from_vfs(&vfs);
            stats.apply_tuning_patch(&mod_tuning);
            let pool = if extended {
                soak_test::extended_scenarios()
            } else {
                soak_test::scenarios()
            };
            let houses = Some(&vfs);
            let chosen: Vec<soak_test::Scenario> = pool
                .into_iter()
                .filter(|s| only.as_deref().is_none_or(|q| s.name.contains(q)))
                .collect();
            anyhow::ensure!(!chosen.is_empty(), "no soak scenario matches {only:?}");
            let mut maps = Vec::new();
            for sc in &chosen {
                maps.push(ScenarioMap::load_from_vfs(&vfs, sc.query).with_context(|| sc.query)?);
            }
            println!(
                "Soak test: {} scenario(s), {ticks} ticks ({:.1} min sim) each, seed {seed}{}, determinism {}{}",
                chosen.len(),
                ticks as f64 / f64::from(SIM_TICK_HZ) / 60.0,
                if seeds > 1 {
                    format!(" to {}", seed + seeds - 1)
                } else {
                    String::new()
                },
                if verify_determinism { "on" } else { "off" },
                levels.map_or(String::new(), |l| format!(
                    ", AI levels T0 L{} vs T1 L{}",
                    l[0], l[1]
                ))
            );
            let replay_maps = if verify_replay {
                maps.clone()
            } else {
                Vec::new()
            };
            let t = Instant::now();
            // One seed plays every scenario at once; more seeds share `jobs` workers.
            let runs: Vec<(u64, usize)> = (seed..seed + seeds.max(1))
                .flat_map(|sd| (0..chosen.len()).map(move |i| (sd, i)))
                .collect();
            let workers = if seeds <= 1 {
                runs.len()
            } else {
                (jobs / (1 + usize::from(verify_determinism))).max(1)
            };
            let next = std::sync::atomic::AtomicUsize::new(0);
            let mut done: Vec<(usize, soak_test::ScenarioReport)> = std::thread::scope(|s| {
                let handles: Vec<_> = (0..workers.min(runs.len()))
                    .map(|_| {
                        s.spawn(|| {
                            let mut out = Vec::new();
                            loop {
                                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&(sd, i)) = runs.get(k) else {
                                    break out;
                                };
                                let (map, stats) = (maps[i].clone(), stats.clone());
                                let mut r = soak_test::run_scenario(
                                    &chosen[i],
                                    map,
                                    stats,
                                    ticks,
                                    sd,
                                    verify_determinism,
                                    trace,
                                    dump,
                                    levels,
                                    houses,
                                );
                                if seeds > 1 {
                                    r.name = format!("{}@{sd}", r.name);
                                }
                                out.push((k, r));
                            }
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().expect("soak scenario panicked"))
                    .collect()
            });
            done.sort_by_key(|d| d.0);
            let reports: Vec<soak_test::ScenarioReport> = done.into_iter().map(|d| d.1).collect();
            soak_test::print_reports(&reports, verbose);
            let failed = reports.iter().filter(|r| !r.passed()).count();
            println!(
                "\nSoak test: {}/{} scenarios PASS in {:.1}s",
                reports.len() - failed,
                reports.len(),
                t.elapsed().as_secs_f64()
            );
            if seeds > 1 {
                let stuck: u32 = reports.iter().map(|r| r.stuck).sum();
                let bounced: u32 = reports.iter().map(|r| r.bounced).sum();
                println!(
                    "Stuck squads over {seeds} seeds: {stuck} (the stall guard caught {bounced} more)"
                );
                for r in reports.iter().filter(|r| !r.passed()) {
                    println!("  FAIL {} ({} violation(s))", r.name, r.violations.len());
                }
            }
            let mut replay_failed = 0;
            if verify_replay {
                let t = Instant::now();
                let checks: Vec<(String, Result<replay_roundtrip::ReplayCheck>)> =
                    std::thread::scope(|s| {
                        let handles: Vec<_> = chosen
                            .iter()
                            .zip(replay_maps)
                            .map(|(sc, map)| {
                                let stats = stats.clone();
                                s.spawn(move || {
                                    let check = replay_roundtrip::verify_round_trip(
                                        map,
                                        stats,
                                        &sc.setup(seed),
                                        replay_ticks,
                                        sc.query,
                                        houses,
                                    );
                                    (sc.name.to_string(), check)
                                })
                            })
                            .collect();
                        handles
                            .into_iter()
                            .map(|h| h.join().expect("replay check panicked"))
                            .collect()
                    });
                println!();
                for (name, check) in &checks {
                    match check {
                        Ok(c) => {
                            println!("{}", replay_roundtrip::describe(name, c));
                            replay_failed += usize::from(!c.passed());
                        }
                        Err(e) => {
                            println!("replay {name}: ERROR {e:#}");
                            replay_failed += 1;
                        }
                    }
                }
                println!(
                    "Replay round trip: {}/{} scenarios bit-identical in {:.1}s",
                    checks.len() - replay_failed,
                    checks.len(),
                    t.elapsed().as_secs_f64()
                );
            }
            if failed > 0 {
                anyhow::bail!("soak test FAILED: {failed} scenario(s) broke an invariant");
            }
            if replay_failed > 0 {
                anyhow::bail!("replay round trip FAILED: {replay_failed} scenario(s) diverged");
            }
        }
        Commands::AiBench {
            level_a,
            level_b,
            map,
            matchups,
            seeds,
            seed,
            ticks,
            verify_determinism,
            dump_player,
        } => {
            let dump = dump_player.as_deref().and_then(|t| {
                let v: Vec<u64> = t.split(':').filter_map(|p| p.parse().ok()).collect();
                (v.len() == 2).then(|| (v[0] as u8, v[1]))
            });
            let (level_a, level_b) = (level_a.clamp(1, 20), level_b.clamp(1, 20));
            let pairs = soak_test::parse_matchups(&matchups).map_err(anyhow::Error::msg)?;
            anyhow::ensure!(!pairs.is_empty(), "no matchups");
            let query = soak_test::scenarios()
                .into_iter()
                .find(|s| s.name.contains(map.as_str()))
                .map_or(map.clone(), |s| s.query.to_string());
            let scenario_map =
                ScenarioMap::load_from_vfs(&vfs, &query).with_context(|| query.clone())?;
            let mut stats = ArmyStatsDb::load_from_vfs(&vfs);
            stats.apply_tuning_patch(&mod_tuning);
            // Every matchup and seed twice: level A as team 0, then as team 1. A mirror-level
            // run swaps the armies' map sides instead (BUG-024).
            let jobs = soak_test::bench_jobs(&pairs, level_a, level_b, seed, seeds);
            println!(
                "AI bench: L{level_a} vs L{level_b} on {query}, {} match(es) of {ticks} ticks ({:.1} min), zero resource cheats",
                jobs.len(),
                ticks as f64 / f64::from(SIM_TICK_HZ) / 60.0
            );
            let t = Instant::now();
            let threads = std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .max(1);
            let mut results: Vec<soak_test::BenchMatch> = Vec::new();
            for chunk in jobs.chunks(threads) {
                let done: Vec<soak_test::BenchMatch> = std::thread::scope(|s| {
                    let handles: Vec<_> = chunk
                        .iter()
                        .map(|&(armies, levels, sd)| {
                            let (m, st) = (scenario_map.clone(), stats.clone());
                            s.spawn(move || {
                                let (mut r, _) = soak_test::run_level_match_dump(
                                    m.clone(),
                                    st.clone(),
                                    armies,
                                    levels,
                                    sd,
                                    ticks,
                                    dump,
                                );
                                if verify_determinism {
                                    let (again, _) = soak_test::run_level_match(
                                        m, st, armies, levels, sd, ticks,
                                    );
                                    r.hash_check = Some(again.hash);
                                }
                                r
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().expect("bench match panicked"))
                        .collect()
                });
                for m in &done {
                    println!("{}", soak_test::describe_bench(m));
                }
                results.extend(done);
            }
            let wins = soak_test::bench_win_summary(&results, level_a, level_b);
            let decisive = results.iter().filter(|m| m.decisive).count();
            let det_fail = results
                .iter()
                .filter(|m| m.hash_check.is_some_and(|h| h != m.hash))
                .count();
            println!(
                "\nAI bench: {wins} ({decisive} ended by VP 0) in {:.1}s; identical starting resources: {}{}",
                t.elapsed().as_secs_f64(),
                if soak_test::identical_starts(&results) {
                    "yes"
                } else {
                    "NO"
                },
                if verify_determinism {
                    format!("; determinism failures: {det_fail}")
                } else {
                    String::new()
                }
            );
            anyhow::ensure!(
                det_fail == 0,
                "AI bench determinism FAILED in {det_fail} match(es)"
            );
        }
        Commands::RankedMapAudit {
            only,
            verbose,
            json,
            picture,
            walk,
        } => {
            let mut stats = ArmyStatsDb::load_from_vfs(&vfs);
            stats.apply_tuning_patch(&mod_tuning);
            let picture = picture.as_deref().and_then(|t| {
                let v: Vec<f32> = t.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                (v.len() == 3).then(|| (v[0], v[1], v[2]))
            });
            let clean = map_audit::run(
                &vfs,
                &stats,
                only.as_deref(),
                verbose,
                json.as_deref(),
                picture,
                walk,
            )?;
            anyhow::ensure!(clean, "ranked map audit found problems");
        }
        Commands::Maps { players } => {
            let ucs = UcsTable::load_from_coh2_dir(&install_dir, &cli.locale).ok();
            let lookup = |id: u32| {
                ucs.as_ref()
                    .and_then(|t| t.get(id as i32).map(str::to_string))
            };
            let maps = scan_official_mp_maps(&vfs, Some(&lookup));
            let filtered: Vec<_> = maps
                .into_iter()
                .filter(|m| players.map(|p| m.max_players == p).unwrap_or(true))
                .collect();
            for m in &filtered {
                println!(
                    "{}p | {:<6} | {:<32} | VP:{} F:{} M:{} | {}",
                    m.max_players,
                    if m.is_winter { "WINTER" } else { "SUMMER" },
                    m.display_name,
                    m.vp_count,
                    m.fuel_count,
                    m.mun_count,
                    m.scenario_path
                );
            }
            println!("Total official playable maps: {}", filtered.len());
        }
        Commands::Replay { path, build_limit } => {
            let pbg_index = PbgidIndex::build_from_vfs(&vfs);
            if path.is_dir() {
                let mut entries: Vec<PathBuf> = std::fs::read_dir(&path)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rec"))
                    .collect();
                entries.sort();
                let mut ok_count = 0usize;
                for fp in &entries {
                    match ReplayFile::from_file(fp) {
                        Ok(rep) => {
                            ok_count += 1;
                            let plist: Vec<String> = rep
                                .players
                                .iter()
                                .map(|p| format!("{}({})", p.name, p.faction))
                                .collect();
                            println!(
                                "{:<32} {:>5.1}m | {:<34} | {}",
                                fp.file_name().unwrap_or_default().to_string_lossy(),
                                rep.duration_secs / 60.0,
                                rep.map_vfs_path
                                    .rsplit('\\')
                                    .next()
                                    .unwrap_or(&rep.map_vfs_path),
                                plist.join(", ")
                            );
                        }
                        Err(err) => {
                            println!(
                                "{:<32} ERR: {}",
                                fp.file_name().unwrap_or_default().to_string_lossy(),
                                err
                            );
                        }
                    }
                }
                println!("Parsed {ok_count}/{} replays cleanly.", entries.len());
            } else {
                let rep = ReplayFile::from_file(&path)?;
                let mins = (rep.duration_secs as u32) / 60;
                let secs = (rep.duration_secs as u32) % 60;
                println!("Replay      : {}", path.display());
                println!("Timestamp   : {}", rep.timestamp);
                println!("Map         : {}", rep.map_vfs_path);
                println!(
                    "Duration    : {:02}:{:02} ({} ticks @ 8 Hz)",
                    mins, secs, rep.total_ticks
                );
                println!("Players     : {}", rep.players.len());
                let dur_min = (rep.duration_secs / 60.0).max(0.1);
                for p in &rep.players {
                    println!(
                        "  [P{} Team {}] {:<20} {:<12} ({} cmds, {:.0} APM)",
                        p.slot_index + 1,
                        p.team,
                        p.name,
                        p.faction,
                        p.total_actions,
                        p.total_actions as f32 / dur_min
                    );
                }
                println!("\nBuild Order & Constructions (first {build_limit}):");
                let mut shown = 0usize;
                for cmd in &rep.commands {
                    if !matches!(
                        cmd.kind,
                        ReplayCommandKind::BuildSquad | ReplayCommandKind::ConstructBuilding
                    ) {
                        continue;
                    }
                    let t_s = cmd.tick / 8;
                    let bp = cmd
                        .pbgid
                        .and_then(|id| pbg_index.resolve(cmd.kind, id).map(str::to_string))
                        .unwrap_or_else(|| format!("pbgid:{}", cmd.pbgid.unwrap_or(0)));
                    let tag = if cmd.kind == ReplayCommandKind::ConstructBuilding {
                        "BUILD"
                    } else {
                        "TRAIN"
                    };
                    let pname = rep
                        .players
                        .get(cmd.player_id.saturating_sub(1) as usize)
                        .map(|p| p.name.as_str())
                        .unwrap_or("?");
                    println!(
                        "  {:02}:{:02}  {:<16}  {:<5}  {}",
                        t_s / 60,
                        t_s % 60,
                        pname,
                        tag,
                        bp
                    );
                    shown += 1;
                    if shown >= build_limit {
                        break;
                    }
                }
                if !rep.chat.is_empty() {
                    println!("\nChat ({} messages):", rep.chat.len());
                    for m in rep.chat.iter().take(12) {
                        let t_s = m.tick / 8;
                        println!(
                            "  {:02}:{:02}  {}: {}",
                            t_s / 60,
                            t_s % 60,
                            m.sender,
                            m.message
                        );
                    }
                }
            }
        }
        Commands::Stats { markdown, unit, hash } => {
            let mut db = ArmyStatsDb::load_from_vfs(&vfs);
            db.apply_tuning_patch(&mod_tuning);
            if hash {
                return unit_stats::print_hash(&db);
            }
            if markdown || unit.is_some() {
                return unit_stats::print(&db, unit.as_deref(), markdown);
            }
            println!(
                "Live-decoded from AttribArchive.sga ({} RGDs) + RelicCoH2.English.ucs ({} strings)\n",
                db.rgds_loaded, db.ucs_loaded
            );
            println!(
                "{:<28} {:>3} {:>5} {:>9} {:>4} {:>4} {:>4} {:>11} | {:<24} {:>5} {:>4} {:>13} {:>11} {:>4} {:>5}",
                "UNIT",
                "MDL",
                "HP",
                "ARM F/R",
                "SZ",
                "SPD",
                "VIS",
                "COST MP/F/P",
                "WEAPON",
                "DMG",
                "RNG",
                "ACC N/M/F",
                "PEN N/M/F",
                "MOV",
                "REL"
            );
            println!("{}", "-".repeat(162));
            let units = [
                &db.soviet_engineer,
                &db.soviet_conscript,
                &db.soviet_maxim,
                &db.soviet_t34,
                &db.soviet_guards,
                &db.soviet_shocks,
                &db.soviet_hm120,
                &db.soviet_t34_85,
                &db.soviet_kv8,
                &db.soviet_kv1,
                &db.soviet_is2,
                &db.german_pioneer,
                &db.german_grenadier,
                &db.german_mg42,
                &db.german_panzer4,
            ];
            for u in units {
                let w = &u.weapon;
                println!(
                    "{:<28} {:>3} {:>5.0} {:>4.0}/{:<4.0} {:>4.1} {:>4.1} {:>4.0} {:>3.0}/{:>3.0}/{:>2}p | {:<24} {:>5.1} {:>4.0} {:>.2}/{:.2}/{:.2} {:>3.0}/{:>3.0}/{:>3.0} {:>4.2} {:>5.2}",
                    u.display_name.chars().take(28).collect::<String>(),
                    u.models,
                    u.hp_per_model,
                    u.armor_front,
                    u.armor_rear,
                    u.target_size,
                    u.speed,
                    u.vision_radius,
                    u.cost_mp,
                    u.cost_fuel,
                    u.popcap,
                    w.name.chars().take(24).collect::<String>(),
                    w.damage,
                    w.range_far,
                    w.acc_near,
                    w.acc_mid,
                    w.acc_far,
                    w.pen_near,
                    w.pen_mid,
                    w.pen_far,
                    w.moving_acc_mult,
                    w.reload_secs,
                );
                if !u.vet_ranks.is_empty() {
                    let vstr: Vec<String> = u
                        .vet_ranks
                        .iter()
                        .map(|r| {
                            format!(
                                "V{}({:.0}xp: acc×{:.2} rAcc×{:.2} cd×{:.2} rel×{:.2} arm×{:.2} spd×{:.2} pen×{:.2})",
                                r.rank,
                                r.xp_required,
                                r.accuracy_mult,
                                r.received_accuracy_mult,
                                r.cooldown_mult,
                                r.reload_mult,
                                r.armor_mult,
                                r.speed_mult,
                                r.penetration_mult
                            )
                        })
                        .collect();
                    println!("   Vet: {}", vstr.join(" | "));
                }
            }

            println!("\n=== SQUAD ABILITIES (Live RGD + UCS) ===");
            for ab in [
                &db.soviet_molotov,
                &db.soviet_at_grenade,
                &db.soviet_oorah,
                &db.german_rifle_grenade,
                &db.german_panzerfaust,
            ] {
                println!(
                    "  {:<28} {:>3.0} Mun | CD {:>4.0}s | Rng {:>4.0}m | {}",
                    ab.display_name, ab.cost_mun, ab.recharge_secs, ab.range, ab.icon_name
                );
            }

            println!("\n=== BASE-GAME SOVIET COMMANDERS (Live RGD + UCS) ===");
            for cid in [
                poz2_sim::CommanderId::GuardMotor,
                poz2_sim::CommanderId::ShockRifle,
                poz2_sim::CommanderId::CombinedArms,
            ] {
                if let Some(info) = db.commander_info(cid) {
                    println!("\n[{}] ({})", info.display_name, info.portrait_icon);
                    for ab in info.abilities {
                        if let Some(s) = db.commander_ability(ab) {
                            println!(
                                "  {:>2} CP | {:<32} | {:>3.0} MP {:>3.0} Mun {:>3.0} Fuel | CD {:>3.0}s | {}",
                                s.cp_required,
                                s.display_name,
                                s.cost_mp,
                                s.cost_mun,
                                s.cost_fuel,
                                s.recharge_secs,
                                s.icon_name
                            );
                        }
                    }
                }
            }
            println!(
                "\n(Showing {} mods, {} VFS file overrides)",
                mod_registry.mods.len(),
                mod_overlay_files
            );
        }
        Commands::PackAssets { .. } => {
            unreachable!("pack-assets is handled before the mod overlay");
        }
        Commands::MapCheck { .. } => {
            unreachable!("map-check is handled before mounting the game");
        }
        Commands::ModCheck { .. } => {
            unreachable!("mod-check is handled before mounting the game");
        }
        Commands::Tournament { .. } => {
            unreachable!("tournament is handled before the mod overlay");
        }
        Commands::GameplayBench { .. } => {
            unreachable!("gameplay-bench is handled before the mod overlay");
        }
        Commands::AiRubric { .. } | Commands::AiEvolve { .. } => {
            unreachable!("ai-rubric is handled before the mod overlay");
        }
        Commands::MovementBench { .. } => {
            unreachable!("movement-bench is handled before the mod overlay");
        }
        Commands::ExportTruth { .. } => {
            unreachable!("export-truth is handled before the mod overlay");
        }
        Commands::ExportEncyclopediaStats { .. } => {
            unreachable!("export-encyclopedia-stats is handled before the mod overlay");
        }
        Commands::IndexReplays { .. } => {
            unreachable!("index-replays is handled before the mod overlay");
        }
        Commands::AuditReplay { .. } => {
            unreachable!("audit-replay is handled before the mod overlay");
        }
        Commands::ParityAudit { .. } => {
            unreachable!("parity-audit is handled before the mod overlay");
        }
        Commands::ExportMovementTruth { .. } => {
            unreachable!("export-movement-truth is handled before the mod overlay");
        }
        Commands::ExportUpgradesAudit { .. } => {
            unreachable!("export-upgrades-audit is handled before the mod overlay");
        }
        Commands::DeepAudit { .. } => {
            unreachable!("deep-audit is handled before the mod overlay");
        }
        Commands::SquadKitAudit { .. } => {
            unreachable!("squad-kit-audit is handled before the mod overlay");
        }
        Commands::Keygen { .. } | Commands::SignRelease { .. } | Commands::VerifyRelease { .. } => {
            unreachable!("release commands are handled before mounting the game");
        }
        Commands::Mods => {
            println!("Native mods dir : {}", native_mods_dir().display());
            println!("Discovered mods : {}", mod_registry.mods.len());
            println!("Enabled mods    : {}", mod_registry.enabled().count());
            println!("VFS overrides   : {mod_overlay_files}");
            if mod_registry.mods.is_empty() {
                println!(
                    "\nNo mods found. Place native mods in {} (with mod.json + optional tuning.json / data/ / attrib/) or subscribe to Steam Workshop CoH2 mods.",
                    native_mods_dir().display()
                );
            } else {
                println!(
                    "\n{:<4} {:>5} {:<14} {:<10} {:<26} PATH",
                    "ON", "PRIO", "TYPE", "ORIGIN", "NAME"
                );
                println!("{}", "-".repeat(100));
                for m in &mod_registry.mods {
                    let origin = match m.origin {
                        ModOrigin::Native => "native",
                        ModOrigin::RetailSga => "retail-sga",
                    };
                    println!(
                        "{:<4} {:>5} {:<14} {:<10} {:<26} {}",
                        if m.manifest.enabled { "yes" } else { "no" },
                        m.manifest.priority,
                        m.manifest.mod_type.as_str(),
                        origin,
                        m.manifest.name,
                        m.root.display()
                    );
                }
            }
        }
    }

    Ok(())
}

fn run_bench(
    map: ScenarioMap,
    stats: ArmyStatsDb,
    ticks: u64,
    setup: &MatchSetup,
) -> (u64, String, f64) {
    let mut world = SimWorld::from_map_with_setup(map, stats, setup);
    let mut ais = soak_test::soak_ais(&world, None);

    let start = Instant::now();
    for _ in 0..ticks {
        if world.winner_team.is_some() {
            break;
        }
        // AI thinks every 4 ticks (0.5s reaction cadence) strictly from fog-of-war observations
        if world.tick.is_multiple_of(4) {
            let n = world.players.len();
            let mut all_cmds = Vec::with_capacity(n);
            for (pid, ai) in ais.iter_mut().enumerate().take(n) {
                let obs = world.observe(pid as u8);
                all_cmds.push((pid as u8, ai.decide(&obs)));
            }
            for (pid, cmds) in all_cmds {
                world.apply_commands(pid, &cmds);
            }
        }
        world.step();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let hash = world.state_hash();

    let mut lines = vec![
        format!("Map         : {}", world.map_name),
        format!(
            "Outcome     : VP {:?}, winner={:?} at tick {}",
            world.team_vp, world.winner_team, world.tick
        ),
    ];
    for p in &world.players {
        let sq_cnt = world.squads.values().filter(|s| s.owner == p.id).count();
        lines.push(format!(
            "Player {} ({:<17} T{}) : {} squads (built {}, lost {}), MP={:.0} Mun={:.0} Fuel={:.0}",
            p.id,
            p.faction.display_name(),
            p.team,
            sq_cnt,
            p.squads_produced,
            p.squads_lost,
            p.resources.manpower,
            p.resources.munitions,
            p.resources.fuel,
        ));
    }

    (hash, lines.join("\n"), elapsed)
}
