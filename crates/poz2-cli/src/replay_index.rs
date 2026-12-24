//! Index Company of Heroes 2 `.rec` replays into match and player-profile JSON.
//!
//! Field layout was measured on the retail playback pack (754 files), not guessed:
//! bytes `00 00` + u16 game build + `COH2_REC` + UTF-16LE timestamp, padded so the
//! first `Relic Chunky` starts at offset 76. `DATASDSC` (chunk version 2020) holds the
//! scenario path. `FOLDINFO` / `DATADATA` (chunk version 28) holds one player record per
//! human: UTF-16 name, team, faction, three commander loadout items (`server_id` matches
//! `RETAIL_COMMANDERS`), intel bulletins, then a profile id and Steam64 id.
//! The command stream after the chunkies is 8 Hz ticks. A build / upgrade / construct
//! part stores its PBGID at byte 14; `PCMD_SetCommander` stores the loadout
//! `selection_id` at byte 15, which is how a command slot is tied to a player.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use poz2_chunky::ChunkyFile;
use poz2_rgd::RgdFile;
use poz2_sim::protocol::{Faction, RETAIL_BULLETINS, RETAIL_COMMANDERS};
use poz2_vfs::Vfs;
use serde::Serialize;

pub const DEFAULT_REPLAY_DIR: &str = "~/data-home/ai-data/opencoh2-replays/playback";
pub const DEFAULT_OUT_DIR: &str = "~/data-home/ai-data/opencoh2-replays";
const TRUTH_JSON: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-truth-all-factions.json";
const TICK_HZ: f64 = 8.0;
const STEAM64_BASE: u64 = 76561197960265728;
const OPENING_STEPS: usize = 10;
const MIDGAME_STEPS: usize = 12;
const MIDGAME_SEC: f64 = 480.0;
const TOP_PLAYERS: usize = 25;
/// A player's openings on one army become AI archetypes only once they have played
/// that army this many times. Fewer games is a guess, not a playstyle.
pub const MIN_PROFILE_GAMES: u32 = 5;

const INDEX_SCHEMA: &str = "opencoh2.replay-index.v1";
const PROFILE_SCHEMA: &str = "opencoh2.player-profiles.v1";
const INDEX_NOTES: &str = "\
version is the u16 game build at file offset 2 (the four bytes before COH2_REC are 00 00 plus that build). \
command_slot is the id inside each command part; it is linked to a player by PCMD_SetCommander selection_id. \
winner_team is set only when every player on every other team issued PCMD_Surrender. \
The surrender part is 12 bytes and its command slot is byte 2 (byte 4 is 0). \
opening is the first 10 production steps: trained squads, base buildings, \
`attrib/upgrade` research, and vehicle call-ins. Fences, fields, mines, sandbags, \
and clicks on map props are left out. midgame is those steps at or after 8:00.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
enum StepKind {
    Train,
    Construct,
    Fence,
    Field,
    Upgrade,
    CallIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BpKind {
    Squad,
    Building,
    Entity,
    Upgrade,
}

struct Blueprint {
    path: String,
    stem: String,
    name: String,
    kind: BpKind,
}

#[derive(Debug, Clone, Serialize)]
struct CatalogItem {
    server_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct BuildStep {
    sec: f64,
    kind: StepKind,
    pbgid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    blueprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PlayerOut {
    name: String,
    faction: String,
    team: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    steam_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_slot: Option<u8>,
    commanders: Vec<CatalogItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_commander: Option<CatalogItem>,
    bulletins: Vec<CatalogItem>,
    opening: Vec<BuildStep>,
    midgame: Vec<BuildStep>,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayOut {
    file: String,
    version: u32,
    timestamp: String,
    map_path: String,
    map_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    map_name_id: Option<String>,
    map_players: u32,
    tick_count: u32,
    duration_sec: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    winner_team: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command_error: Option<String>,
    players: Vec<PlayerOut>,
}

#[derive(Debug, Serialize)]
struct ParseErrorRec {
    file: String,
    error: String,
}

#[derive(Debug, Serialize)]
struct MapStat {
    name: String,
    games: u32,
}

#[derive(Debug, Serialize)]
struct IndexFile {
    schema: String,
    notes: String,
    source_dir: String,
    replay_files: u32,
    parsed_ok: u32,
    parse_errors: Vec<ParseErrorRec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version_min: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version_max: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp_earliest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp_latest: Option<String>,
    maps: Vec<MapStat>,
    faction_picks: BTreeMap<String, u32>,
    faction_wins: BTreeMap<String, u32>,
    matches_with_winner: u32,
    replays: Vec<ReplayOut>,
}

#[derive(Debug, Clone, Serialize)]
struct CountedItem {
    server_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    games: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpeningStep {
    kind: StepKind,
    pbgid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    blueprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    median_sec: f64,
    games: u32,
}

#[derive(Debug, Clone, Serialize)]
struct OpeningPattern {
    games: u32,
    steps: Vec<OpeningStep>,
}

#[derive(Debug, Clone, Serialize)]
struct FactionProfile {
    games: u32,
    wins: u32,
    commanders: Vec<CountedItem>,
    bulletins: Vec<CountedItem>,
    openings: Vec<OpeningPattern>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerProfile {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    steam_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_id: Option<u32>,
    games: u32,
    wins: u32,
    factions: BTreeMap<String, FactionProfile>,
}

#[derive(Debug, Clone, Serialize)]
struct Archetype {
    id: String,
    player_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    steam_id: Option<String>,
    faction: String,
    /// Games in this opening.
    games: u32,
    /// Games this player has on this army: the combo the lobby filters on.
    faction_games: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    commander: Option<CatalogItem>,
    bulletins: Vec<CatalogItem>,
    opening: Vec<OpeningStep>,
}

#[derive(Debug, Serialize)]
struct ProfilesFile {
    schema: String,
    notes: String,
    player_count_in_pack: u32,
    top_n: u32,
    players: Vec<PlayerProfile>,
    /// Flat list `poz2-sim` can load as named AI archetypes. One entry is one
    /// player, faction, and common opening.
    archetypes: Vec<Archetype>,
}

pub struct SampleOpening {
    pub faction: String,
    pub faction_label: String,
    pub player: String,
    pub games: u32,
    pub steps: Vec<OpeningStep>,
}

pub struct IndexReport {
    pub total: usize,
    pub parsed_ok: usize,
    pub errors: Vec<(String, String)>,
    pub command_errors: usize,
    pub version_min: Option<u32>,
    pub version_max: Option<u32>,
    pub earliest: Option<String>,
    pub latest: Option<String>,
    pub faction_picks: BTreeMap<String, u32>,
    pub faction_wins: BTreeMap<String, u32>,
    pub matches_with_winner: u32,
    pub unique_players: u32,
    pub top_players: Vec<PlayerProfile>,
    pub samples: Vec<SampleOpening>,
    pub out_index: PathBuf,
    pub out_profiles: PathBuf,
    pub blueprints: usize,
    pub steps: u32,
    pub steps_named: u32,
}

#[derive(Debug)]
struct LoadoutItem {
    selection_id: u32,
    server_id: u32,
}

#[derive(Debug)]
struct ParsedPlayer {
    name: String,
    faction: String,
    team: u32,
    steam_id: Option<String>,
    profile_id: Option<u32>,
    commanders: Vec<LoadoutItem>,
    bulletins: Vec<LoadoutItem>,
}

#[derive(Debug)]
struct RawEvent {
    tick: u32,
    slot: u8,
    kind: StepKind,
    pbgid: u32,
}

#[derive(Debug)]
struct ParsedReplay {
    file: String,
    version: u32,
    timestamp: String,
    map_path: String,
    map_name: String,
    map_name_id: Option<String>,
    map_players: u32,
    tick_count: u32,
    players: Vec<ParsedPlayer>,
    events: Vec<RawEvent>,
    sets: Vec<(u8, u32)>,
    surrenders: Vec<u8>,
    command_error: Option<String>,
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.data.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        let b = self.data.get(self.pos..self.pos + 8)?;
        self.pos += 8;
        Some(u64::from_le_bytes(b.try_into().ok()?))
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        if self.remaining() < n {
            return None;
        }
        self.pos += n;
        Some(())
    }

    fn utf8(&mut self, n: usize) -> Option<String> {
        let b = self.data.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(String::from_utf8_lossy(b).into_owned())
    }

    fn utf16(&mut self, nchars: usize) -> Option<String> {
        if nchars > 10_000 || self.remaining() < nchars * 2 {
            return None;
        }
        let mut units = Vec::with_capacity(nchars);
        for _ in 0..nchars {
            units.push(self.u16()?);
        }
        Some(String::from_utf16_lossy(&units))
    }
}

pub fn index_replays(vfs: &Vfs, dir: &Path, out_dir: &Path) -> Result<IndexReport> {
    ensure_output_outside_repo(out_dir)?;
    if !dir.is_dir() {
        bail!("replay directory does not exist: {}", dir.display());
    }
    let files = list_recs(dir)?;
    if files.is_empty() {
        bail!("no .rec files in {}", dir.display());
    }

    eprintln!("indexing blueprint pbgids from the mounted CoH2 archives...");
    let blueprints = build_blueprint_index(vfs);
    eprintln!("blueprint pbgids: {}", blueprints.len());

    let total = files.len();
    let mut errors = Vec::new();
    let mut replays = Vec::with_capacity(total);
    for (i, path) in files.iter().enumerate() {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        match std::fs::read(path) {
            Ok(bytes) => match parse_replay_bytes(&name, &bytes) {
                Ok(parsed) => replays.push(finalize_replay(parsed, &blueprints)),
                Err(err) => errors.push((name, err)),
            },
            Err(err) => errors.push((name, err.to_string())),
        }
        if (i + 1) % 100 == 0 || i + 1 == total {
            eprintln!("parsed {}/{total} replays", i + 1);
        }
    }

    let index = build_index_file(dir, total, &errors, &replays);
    let (profiles, unique_players) = build_profiles(&replays);
    let report = make_report(&index, &profiles, unique_players, &blueprints, out_dir);

    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    write_json(&report.out_index, &index)?;
    write_json(&report.out_profiles, &profiles)?;
    Ok(report)
}

pub fn print_report(report: &IndexReport) {
    println!("Parsed cleanly: {} / {}", report.parsed_ok, report.total);
    if !report.errors.is_empty() {
        println!("Header parse errors: {}", report.errors.len());
        for (file, err) in report.errors.iter().take(10) {
            println!("  {file}: {err}");
        }
    }
    if report.command_errors > 0 {
        println!("Command-stream errors: {}", report.command_errors);
    }
    if let (Some(lo), Some(hi)) = (report.version_min, report.version_max) {
        println!("Game build range: {lo} .. {hi}");
    }
    if let (Some(a), Some(b)) = (&report.earliest, &report.latest) {
        println!("Timestamp range: {a} .. {b}");
    }
    println!(
        "Blueprint pbgids: {}  production steps: {}  named: {}",
        report.blueprints, report.steps, report.steps_named
    );
    println!("Faction picks:");
    for (fac, n) in &report.faction_picks {
        let wins = report.faction_wins.get(fac).copied().unwrap_or(0);
        println!("  {fac:<12} picks {n:<5} wins {wins}");
    }
    println!(
        "Matches with a surrender-inferred winner: {}",
        report.matches_with_winner
    );
    println!(
        "Unique players: {}  (profiles cover the top {})",
        report.unique_players,
        report.top_players.len()
    );
    println!("Top {} players:", report.top_players.len().min(10));
    for (i, player) in report.top_players.iter().take(10).enumerate() {
        let mix: Vec<String> = player
            .factions
            .iter()
            .map(|(fac, row)| format!("{fac} {}", row.games))
            .collect();
        println!(
            "  {:>2}. {:<28} {:>4} games  {}",
            i + 1,
            player.name,
            player.games,
            mix.join(", ")
        );
    }
    println!("Sample openings:");
    for sample in &report.samples {
        println!(
            "  {} ({}) — {} ({} games in this opening)",
            sample.faction_label, sample.faction, sample.player, sample.games
        );
        for (i, step) in sample.steps.iter().enumerate() {
            let label = step
                .name
                .clone()
                .or(step.stem.clone())
                .unwrap_or_else(|| format!("pbgid:{}", step.pbgid));
            println!(
                "    {:>2}. {}  {:<10} {}",
                i + 1,
                fmt_sec(step.median_sec),
                kind_label(step.kind),
                label
            );
        }
    }
    println!("Wrote {}", report.out_index.display());
    println!("Wrote {}", report.out_profiles.display());
}

fn list_recs(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("rec") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn build_blueprint_index(vfs: &Vfs) -> HashMap<u32, Blueprint> {
    let mut out = HashMap::new();
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !is_blueprint_rgd(path) {
            continue;
        }
        let Ok(bytes) = vfs.read(path) else {
            continue;
        };
        let Ok(rgd) = RgdFile::parse(&bytes) else {
            continue;
        };
        let Some(id) = rgd.pbgid() else {
            continue;
        };
        if id <= 0 {
            continue;
        }
        let kind = bp_kind(path);
        let id = id as u32;
        if out
            .get(&id)
            .is_some_and(|existing: &Blueprint| kind_rank(kind) >= kind_rank(existing.kind))
        {
            continue;
        }
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".rgd")
            .to_string();
        out.insert(
            id,
            Blueprint {
                name: stem.clone(),
                stem,
                path: path.to_string(),
                kind,
            },
        );
    }
    if let Ok(text) = std::fs::read_to_string(crate::research_paths::expand(TRUTH_JSON))
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
    {
        let mut names = HashMap::<u32, String>::new();
        collect_truth_names(&value, &mut names);
        for (id, name) in names {
            if let Some(bp) = out.get_mut(&id)
                && !name.is_empty()
            {
                bp.name = name;
            }
        }
    }
    out
}

fn is_blueprint_rgd(path: &str) -> bool {
    path.ends_with(".rgd")
        && (path.starts_with("attrib/sbps/")
            || path.starts_with("attrib/ebps/")
            || path.starts_with("attrib/upgrade/"))
}

fn bp_kind(path: &str) -> BpKind {
    if path.contains("/sbps/") {
        BpKind::Squad
    } else if path.contains("/upgrade/") {
        BpKind::Upgrade
    } else if path.contains("/ebps/races/") && path.contains("/buildings/") {
        BpKind::Building
    } else {
        BpKind::Entity
    }
}

/// Squad and building rows beat an upgrade that reuses the same PBGID, so a call-in
/// still resolves when the archive lists both.
fn kind_rank(kind: BpKind) -> u8 {
    match kind {
        BpKind::Squad => 0,
        BpKind::Building => 1,
        BpKind::Entity => 2,
        BpKind::Upgrade => 3,
    }
}

fn collect_truth_names(value: &serde_json::Value, out: &mut HashMap<u32, String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let (Some(id), Some(name)) = (
                map.get("pbgid").and_then(|v| v.as_i64()),
                map.get("display_name").and_then(|v| v.as_str()),
            ) && id > 0
                && !name.is_empty()
            {
                out.entry(id as u32).or_insert_with(|| name.to_string());
            }
            for child in map.values() {
                collect_truth_names(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                collect_truth_names(child, out);
            }
        }
        _ => {}
    }
}

fn parse_replay_bytes(file: &str, data: &[u8]) -> Result<ParsedReplay, String> {
    if data.len() < 76 || &data[4..12] != b"COH2_REC" {
        return Err("missing COH2_REC header".into());
    }
    let version = u16::from_le_bytes([data[2], data[3]]) as u32;
    let timestamp = decode_timestamp(&data[12..]);
    let (chunks, stream_at) = read_chunkies(data)?;
    let mut map_path = String::new();
    let mut map_name_id = None;
    let mut map_players = 0u32;
    let mut players = Vec::new();
    let mut saw_players = false;
    for chunk in &chunks {
        if chunk.id == "SDSC" {
            let map = parse_sdsc(chunk.version, chunk.data);
            map_path = map.path;
            map_name_id = map.name_id;
            map_players = map.players;
        } else if chunk.id == "INFO"
            && let Some(data_chunk) = chunk.children.iter().find(|c| c.id == "DATA")
        {
            players = parse_players(data_chunk.data)?;
            saw_players = true;
        }
    }
    if map_path.is_empty() {
        return Err("missing scenario path".into());
    }
    if !saw_players {
        return Err("missing player block".into());
    }
    let stream = parse_command_stream(&data[stream_at..]);
    Ok(ParsedReplay {
        file: file.to_string(),
        version,
        timestamp,
        map_name: map_leaf(&map_path),
        map_path,
        map_name_id,
        map_players,
        tick_count: stream.tick_count,
        players,
        events: stream.events,
        sets: stream.sets,
        surrenders: stream.surrenders,
        command_error: stream.error,
    })
}

struct FoundChunk<'a> {
    id: String,
    version: u32,
    data: &'a [u8],
    children: Vec<FoundChunk<'a>>,
}

fn read_chunkies(data: &[u8]) -> Result<(Vec<FoundChunk<'_>>, usize), String> {
    let mut at = data
        .windows(12)
        .position(|w| w == b"Relic Chunky")
        .ok_or_else(|| "missing Relic Chunky".to_string())?;
    if at > 4096 {
        return Err("Relic Chunky header is not in the file prefix".into());
    }
    let mut chunks = Vec::new();
    let stream_at = loop {
        let end = chunky_end(data, at).ok_or_else(|| "truncated Relic Chunky".to_string())?;
        let slice = &data[at..end];
        let parsed = match ChunkyFile::parse(slice) {
            Ok(file) => chunks_from_chunky(&file),
            Err(_) => walk_chunks(slice.get(36..).unwrap_or(&[])),
        };
        chunks.extend(parsed);
        if end + 12 <= data.len() && &data[end..end + 12] == b"Relic Chunky" {
            at = end;
        } else {
            break end;
        }
    };
    Ok((chunks, stream_at))
}

fn chunky_end(data: &[u8], start: usize) -> Option<usize> {
    if start + 36 > data.len() || &data[start..start + 12] != b"Relic Chunky" {
        return None;
    }
    let mut pos = start + 36;
    while pos + 28 <= data.len() {
        let kind = &data[pos..pos + 4];
        if kind != b"FOLD" && kind != b"DATA" {
            break;
        }
        let clen = u32::from_le_bytes(data[pos + 12..pos + 16].try_into().ok()?) as usize;
        let nlen = u32::from_le_bytes(data[pos + 16..pos + 20].try_into().ok()?) as usize;
        let body = pos.checked_add(28 + nlen)?;
        let end = body.checked_add(clen)?;
        if end > data.len() {
            return None;
        }
        pos = end;
    }
    Some(pos)
}

fn chunks_from_chunky<'a>(file: &ChunkyFile<'a>) -> Vec<FoundChunk<'a>> {
    file.chunks.iter().map(found_from_lib).collect()
}

fn found_from_lib<'a>(chunk: &poz2_chunky::Chunk<'a>) -> FoundChunk<'a> {
    FoundChunk {
        id: chunk.id_str().to_string(),
        version: chunk.version,
        data: chunk.data,
        children: chunk.children.iter().map(found_from_lib).collect(),
    }
}

fn walk_chunks(data: &[u8]) -> Vec<FoundChunk<'_>> {
    let mut pos = 0;
    let mut out = Vec::new();
    while pos + 28 <= data.len() {
        let kind = &data[pos..pos + 4];
        if kind != b"FOLD" && kind != b"DATA" {
            break;
        }
        let id = String::from_utf8_lossy(&data[pos + 4..pos + 8]).into_owned();
        let version = u32::from_le_bytes(data[pos + 8..pos + 12].try_into().unwrap());
        let clen = u32::from_le_bytes(data[pos + 12..pos + 16].try_into().unwrap()) as usize;
        let nlen = u32::from_le_bytes(data[pos + 16..pos + 20].try_into().unwrap()) as usize;
        let body = pos + 28 + nlen;
        let end = body + clen;
        if end > data.len() {
            break;
        }
        let slice = &data[body..end];
        let children = if kind == b"FOLD" {
            walk_chunks(slice)
        } else {
            Vec::new()
        };
        out.push(FoundChunk {
            id,
            version,
            data: slice,
            children,
        });
        pos = end;
    }
    out
}

struct MapBits {
    path: String,
    name_id: Option<String>,
    players: u32,
}

fn parse_sdsc(version: u32, body: &[u8]) -> MapBits {
    if version == 0x7E4
        && let Some(map) = parse_sdsc_v2020(body)
    {
        return map;
    }
    parse_sdsc_scan(body)
}

fn parse_sdsc_v2020(body: &[u8]) -> Option<MapBits> {
    let mut c = Cursor::new(body);
    c.u32()?;
    c.u32()?;
    c.u32()?;
    if c.u32()? != 3 {
        return None;
    }
    c.u32()?;
    c.u32()?;
    c.u32()?;
    let path_len = c.u32()? as usize;
    if path_len > 1024 {
        return None;
    }
    let path = c.utf8(path_len)?;
    if !path.to_ascii_lowercase().contains("scenario") {
        return None;
    }
    c.skip(16)?;
    let name = read_counted_utf16(&mut c)?;
    let _long = read_counted_utf16(&mut c)?;
    let _desc = read_counted_utf16(&mut c)?;
    let players = c.u32().unwrap_or(0);
    let name_id = if name.starts_with('$') && !name.is_empty() {
        Some(name)
    } else {
        None
    };
    Some(MapBits {
        path,
        name_id,
        players,
    })
}

fn read_counted_utf16(c: &mut Cursor<'_>) -> Option<String> {
    let n = c.u32()? as usize;
    if n > 4096 {
        return None;
    }
    c.utf16(n)
}

fn parse_sdsc_scan(body: &[u8]) -> MapBits {
    let prefixes: [&[u8]; 2] = [b"DATA:scenarios", b"data:scenarios"];
    for prefix in prefixes {
        if let Some(at) = find_bytes(body, prefix) {
            let path = if at >= 4 {
                let decl = u32::from_le_bytes(body[at - 4..at].try_into().unwrap()) as usize;
                if decl >= prefix.len() && at + decl <= body.len() {
                    String::from_utf8_lossy(&body[at..at + decl]).into_owned()
                } else {
                    ascii_run(body, at)
                }
            } else {
                ascii_run(body, at)
            };
            return MapBits {
                path,
                name_id: None,
                players: 0,
            };
        }
    }
    MapBits {
        path: String::new(),
        name_id: None,
        players: 0,
    }
}

fn ascii_run(body: &[u8], start: usize) -> String {
    let mut end = start;
    while end < body.len() && (body[end].is_ascii_graphic() || body[end] == b' ') {
        end += 1;
    }
    String::from_utf8_lossy(&body[start..end]).into_owned()
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn map_leaf(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

fn parse_players(body: &[u8]) -> Result<Vec<ParsedPlayer>, String> {
    let mut c = Cursor::new(body);
    c.u32().ok_or("player block truncated")?;
    c.skip(4).ok_or("player block truncated")?;
    c.u32().ok_or("player block truncated")?;
    c.u16().ok_or("player block truncated")?;
    c.u32().ok_or("player block truncated")?;
    let n = c.u32().ok_or("player block truncated")? as usize;
    if n > 8 {
        return Err(format!("player count {n} is outside 0..=8"));
    }
    let mut players = Vec::with_capacity(n);
    for _ in 0..n {
        players.push(parse_player(&mut c)?);
    }
    Ok(players)
}

fn parse_player(c: &mut Cursor<'_>) -> Result<ParsedPlayer, String> {
    c.u8().ok_or("player truncated")?;
    let name_len = c.u32().ok_or("player truncated")? as usize;
    if name_len > 80 {
        return Err(format!("player name length {name_len}"));
    }
    let name = c.utf16(name_len).ok_or("player name truncated")?;
    let team = c.u32().ok_or("player truncated")?;
    let fac_len = c.u32().ok_or("player truncated")? as usize;
    if fac_len > 32 {
        return Err(format!("faction length {fac_len}"));
    }
    let faction = c.utf8(fac_len).ok_or("faction truncated")?;
    c.u32().ok_or("player truncated")?;
    c.u32().ok_or("player truncated")?;
    let mode_len = c.u32().ok_or("player truncated")? as usize;
    if mode_len > 64 {
        return Err(format!("mode length {mode_len}"));
    }
    c.utf8(mode_len).ok_or("mode truncated")?;
    c.skip(8).ok_or("player truncated")?;
    c.u32().ok_or("player truncated")?;
    c.u32().ok_or("player truncated")?;
    c.u16().ok_or("player truncated")?;
    for _ in 0..3 {
        parse_item(c)?;
    }
    c.u16().ok_or("player truncated")?;
    let profile = c.u32().ok_or("player truncated")?;
    c.u32().ok_or("player truncated")?;
    let steam = c.u64().ok_or("player truncated")?;
    for _ in 0..3 {
        parse_item(c)?;
    }
    let n_cmd = c.u32().ok_or("player truncated")? as usize;
    if n_cmd > 8 {
        return Err(format!("commander count {n_cmd}"));
    }
    let mut commanders = Vec::new();
    for _ in 0..n_cmd {
        if let Some(item) = parse_item(c)? {
            commanders.push(item);
        }
    }
    let n_bul = c.u32().ok_or("player truncated")? as usize;
    if n_bul > 16 {
        return Err(format!("bulletin count {n_bul}"));
    }
    let mut bulletins = Vec::new();
    for _ in 0..n_bul {
        if let Some(item) = parse_item(c)? {
            bulletins.push(item);
        }
    }
    c.u32().ok_or("player truncated")?;
    c.skip(8).ok_or("player truncated")?;
    Ok(ParsedPlayer {
        name,
        faction,
        team,
        steam_id: steam_id_of(steam),
        profile_id: if profile == 0 || profile == u32::MAX {
            None
        } else {
            Some(profile)
        },
        commanders,
        bulletins,
    })
}

fn parse_item(c: &mut Cursor<'_>) -> Result<Option<LoadoutItem>, String> {
    let label = c.u16().ok_or("item truncated")?;
    match label {
        0x1 => Ok(None),
        0x109 => {
            let selection_id = c.u32().ok_or("item truncated")?;
            c.u32().ok_or("item truncated")?;
            let server_id = c.u32().ok_or("item truncated")?;
            c.u32().ok_or("item truncated")?;
            let extra = c.u16().ok_or("item truncated")? as usize;
            if extra > 4096 {
                return Err(format!("item blob {extra}"));
            }
            c.skip(extra).ok_or("item truncated")?;
            Ok(Some(LoadoutItem {
                selection_id,
                server_id,
            }))
        }
        0x206 => {
            c.u8().ok_or("item truncated")?;
            c.u32().ok_or("item truncated")?;
            Ok(None)
        }
        0x216 => {
            c.skip(21).ok_or("item truncated")?;
            Ok(None)
        }
        other => Err(format!("unknown item label {other:#x}")),
    }
}

fn steam_id_of(steam: u64) -> Option<String> {
    if steam > STEAM64_BASE && steam < STEAM64_BASE + (1u64 << 32) {
        Some(steam.to_string())
    } else {
        None
    }
}

struct CommandParse {
    tick_count: u32,
    events: Vec<RawEvent>,
    sets: Vec<(u8, u32)>,
    surrenders: Vec<u8>,
    error: Option<String>,
}

fn parse_command_stream(data: &[u8]) -> CommandParse {
    let mut c = Cursor::new(data);
    let mut out = CommandParse {
        tick_count: 0,
        events: Vec::new(),
        sets: Vec::new(),
        surrenders: Vec::new(),
        error: None,
    };
    while c.remaining() >= 8 {
        let Some(kind) = c.u32() else { break };
        let Some(size) = c.u32() else { break };
        if size == 0 {
            break;
        }
        if c.remaining() < size as usize {
            out.error = Some("truncated tick".into());
            break;
        }
        let body = &c.data[c.pos..c.pos + size as usize];
        c.pos += size as usize;
        if kind == 0 {
            match parse_action_tick(body, &mut out) {
                Ok(()) => {}
                Err(err) => {
                    out.error = Some(err);
                    break;
                }
            }
        }
    }
    out
}

fn parse_action_tick(body: &[u8], out: &mut CommandParse) -> Result<(), String> {
    let mut c = Cursor::new(body);
    c.u8().ok_or("short action tick")?;
    let tick = c.u32().ok_or("short action tick")?;
    c.u32().ok_or("short action tick")?;
    let bundles = c.u32().ok_or("short action tick")?;
    if bundles > 100_000 {
        return Err(format!("bundle count {bundles}"));
    }
    out.tick_count = out.tick_count.max(tick);
    for _ in 0..bundles {
        c.skip(8).ok_or("truncated bundle")?;
        let blen = c.u32().ok_or("truncated bundle")?;
        let check = c.u8().ok_or("truncated bundle")?;
        if check as u32 != blen % 256 {
            return Err(format!(
                "bundle check {check} does not match length {}",
                blen % 256
            ));
        }
        if c.remaining() < blen as usize {
            return Err("bundle extends past tick".into());
        }
        let bundle = &c.data[c.pos..c.pos + blen as usize];
        c.pos += blen as usize;
        parse_bundle(tick, bundle, out)?;
    }
    Ok(())
}

fn parse_bundle(tick: u32, bundle: &[u8], out: &mut CommandParse) -> Result<(), String> {
    let mut idx = 0usize;
    while idx < bundle.len() {
        let plen = bundle[idx] as usize;
        if plen == 0 || idx + plen > bundle.len() {
            return Err("command part length does not fit the bundle".into());
        }
        let part = &bundle[idx + 1..idx + plen];
        idx += plen;
        if part.len() < 5 {
            continue;
        }
        let action = part[1];
        let slot = part[4];
        let sub = if part.len() > 11 { part[11] } else { 0 };
        match (action, sub) {
            (3 | 4, 0x14) => push_pbg(out, tick, slot, StepKind::Train, part)?,
            (15 | 16, 0x14) | (45 | 58, 0x13) => {
                push_pbg(out, tick, slot, StepKind::Upgrade, part)?
            }
            (79, 0x19) => push_pbg(out, tick, slot, StepKind::Construct, part)?,
            (91, 0x1A) => push_pbg(out, tick, slot, StepKind::Fence, part)?,
            (92, 0x1B) => push_pbg(out, tick, slot, StepKind::Field, part)?,
            (13, 0x22) | (48, 0x22 | 0x23) | (86, 0x23 | 0x28) => {
                push_pbg(out, tick, slot, StepKind::CallIn, part)?
            }
            (99, 0x16) if part.len() >= 19 => {
                let sel = u32::from_le_bytes(part[15..19].try_into().unwrap());
                out.sets.push((slot, sel));
            }
            (100, _) => {
                // Every retail surrender part is 12 bytes. The command slot sits at
                // byte 2. Byte 4, which is the slot on long build commands, is 0.
                let who = if part.len() == 12 { part[2] } else { slot };
                out.surrenders.push(who);
            }
            _ => {}
        }
    }
    Ok(())
}

fn push_pbg(
    out: &mut CommandParse,
    tick: u32,
    slot: u8,
    kind: StepKind,
    part: &[u8],
) -> Result<(), String> {
    if part.len() < 18 {
        return Ok(());
    }
    let pbgid = u32::from_le_bytes(part[14..18].try_into().unwrap());
    out.events.push(RawEvent {
        tick,
        slot,
        kind,
        pbgid,
    });
    Ok(())
}

fn finalize_replay(parsed: ParsedReplay, blueprints: &HashMap<u32, Blueprint>) -> ReplayOut {
    let mut selection_owner: HashMap<u32, usize> = HashMap::new();
    for (pi, player) in parsed.players.iter().enumerate() {
        for item in &player.commanders {
            selection_owner.entry(item.selection_id).or_insert(pi);
        }
    }
    let mut slot_owner: HashMap<u8, usize> = HashMap::new();
    let mut owner_slot: HashMap<usize, u8> = HashMap::new();
    let mut selected: HashMap<usize, u32> = HashMap::new();
    for (slot, sel) in &parsed.sets {
        let Some(&owner) = selection_owner.get(sel) else {
            continue;
        };
        slot_owner.entry(*slot).or_insert(owner);
        owner_slot.entry(owner).or_insert(*slot);
        selected.entry(owner).or_insert(*sel);
    }
    let unused_slots: Vec<u8> = {
        let mut slots: Vec<u8> = parsed
            .events
            .iter()
            .map(|ev| ev.slot)
            .chain(parsed.surrenders.iter().copied())
            .filter(|slot| !slot_owner.contains_key(slot))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        slots
    };
    let unused_players: Vec<usize> = (0..parsed.players.len())
        .filter(|pi| !owner_slot.contains_key(pi))
        .collect();
    if unused_slots.len() == 1 && unused_players.len() == 1 {
        slot_owner.insert(unused_slots[0], unused_players[0]);
        owner_slot.insert(unused_players[0], unused_slots[0]);
    }

    let mut steps_by_player: Vec<Vec<BuildStep>> = vec![Vec::new(); parsed.players.len()];
    for ev in &parsed.events {
        let Some(&pi) = slot_owner.get(&ev.slot) else {
            continue;
        };
        let Some(mut step) = resolve_step(ev, blueprints) else {
            continue;
        };
        promote_vehicle_call_in(&mut step, blueprints);
        if !counts_as_build_order(&step, blueprints) {
            continue;
        }
        steps_by_player[pi].push(step);
    }

    let surrendered: std::collections::HashSet<usize> = parsed
        .surrenders
        .iter()
        .filter_map(|slot| slot_owner.get(slot).copied())
        .collect();
    let winner_team = infer_winner(&parsed.players, &surrendered);

    let players = parsed
        .players
        .into_iter()
        .enumerate()
        .map(|(pi, player)| {
            let steps = &steps_by_player[pi];
            let opening = steps.iter().take(OPENING_STEPS).cloned().collect();
            let midgame = steps
                .iter()
                .filter(|step| step.sec >= MIDGAME_SEC)
                .take(MIDGAME_STEPS)
                .cloned()
                .collect();
            let selected_commander = selected.get(&pi).and_then(|sel| {
                player
                    .commanders
                    .iter()
                    .find(|item| item.selection_id == *sel)
                    .map(|item| catalog_from_server(item.server_id, Some(item.selection_id)))
            });
            PlayerOut {
                commanders: player
                    .commanders
                    .iter()
                    .map(|item| catalog_from_server(item.server_id, Some(item.selection_id)))
                    .collect(),
                bulletins: player
                    .bulletins
                    .iter()
                    .map(|item| catalog_from_server(item.server_id, Some(item.selection_id)))
                    .collect(),
                selected_commander,
                command_slot: owner_slot.get(&pi).copied(),
                name: player.name,
                faction: player.faction,
                team: player.team,
                steam_id: player.steam_id,
                profile_id: player.profile_id,
                opening,
                midgame,
            }
        })
        .collect();

    ReplayOut {
        file: parsed.file,
        version: parsed.version,
        timestamp: parsed.timestamp,
        map_path: parsed.map_path,
        map_name: parsed.map_name,
        map_name_id: parsed.map_name_id,
        map_players: parsed.map_players,
        tick_count: parsed.tick_count,
        duration_sec: parsed.tick_count as f64 / TICK_HZ,
        winner_team,
        command_error: parsed.command_error,
        players,
    }
}

/// Off-map vehicles (B-4, IL-2, Stuka) are issued with the upgrade opcode but their
/// PBGID is a vehicle squad. Count those as call-ins. Clicks on a soldier or a map
/// prop use the same opcode and are dropped later.
fn promote_vehicle_call_in(step: &mut BuildStep, blueprints: &HashMap<u32, Blueprint>) {
    let Some(bp) = blueprints.get(&step.pbgid) else {
        return;
    };
    if step.kind == StepKind::Upgrade
        && bp.path.contains("/sbps/")
        && bp.path.contains("/vehicles/")
    {
        step.kind = StepKind::CallIn;
    }
}

fn counts_as_build_order(step: &BuildStep, blueprints: &HashMap<u32, Blueprint>) -> bool {
    let Some(bp) = blueprints.get(&step.pbgid) else {
        // Unit tests parse with an empty catalog. Keep the production opcodes.
        return matches!(
            step.kind,
            StepKind::Train | StepKind::Construct | StepKind::Upgrade
        );
    };
    let path = bp.path.as_str();
    let stem = bp.stem.to_ascii_lowercase();
    match step.kind {
        StepKind::Fence | StepKind::Field => false,
        StepKind::Train => path.contains("/sbps/") && !path.contains("/campaign/"),
        StepKind::Construct => {
            path.contains("/ebps/races/")
                && path.contains("/buildings/")
                && !stem.contains("mine")
                && !stem.contains("sand_bag")
                && !stem.contains("sandbag")
        }
        StepKind::Upgrade => path.contains("/upgrade/"),
        StepKind::CallIn => path.contains("/sbps/") && !path.contains("/campaign/"),
    }
}

fn resolve_step(ev: &RawEvent, blueprints: &HashMap<u32, Blueprint>) -> Option<BuildStep> {
    let bp = blueprints.get(&ev.pbgid);
    if ev.kind == StepKind::CallIn {
        match bp.map(|row| row.kind) {
            Some(BpKind::Squad | BpKind::Building) => {}
            _ => return None,
        }
    }
    Some(BuildStep {
        sec: ev.tick as f64 / TICK_HZ,
        kind: ev.kind,
        pbgid: ev.pbgid,
        blueprint: bp.map(|row| row.path.clone()),
        stem: bp.map(|row| row.stem.clone()),
        name: bp.map(|row| row.name.clone()),
    })
}

fn catalog_from_server(server_id: u32, selection_id: Option<u32>) -> CatalogItem {
    if let Some(row) = RETAIL_COMMANDERS
        .iter()
        .find(|row| row.server_id == server_id)
    {
        return CatalogItem {
            server_id,
            selection_id,
            name: Some(row.name.to_string()),
            key: Some(row.key().to_string()),
        };
    }
    if let Some(row) = RETAIL_BULLETINS
        .iter()
        .find(|row| row.server_id == server_id)
    {
        return CatalogItem {
            server_id,
            selection_id,
            name: Some(row.name.to_string()),
            key: Some(row.key().to_string()),
        };
    }
    CatalogItem {
        server_id,
        selection_id,
        name: None,
        key: None,
    }
}

fn infer_winner(
    players: &[ParsedPlayer],
    surrendered: &std::collections::HashSet<usize>,
) -> Option<u32> {
    if surrendered.is_empty() {
        return None;
    }
    let mut teams: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (pi, player) in players.iter().enumerate() {
        teams.entry(player.team).or_default().push(pi);
    }
    let mut alive = Vec::new();
    let mut dead = 0u32;
    for (team, members) in &teams {
        if !members.is_empty() && members.iter().all(|pi| surrendered.contains(pi)) {
            dead += 1;
        } else {
            alive.push(*team);
        }
    }
    if dead >= 1 && alive.len() == 1 {
        Some(alive[0])
    } else {
        None
    }
}

fn build_index_file(
    dir: &Path,
    total: usize,
    errors: &[(String, String)],
    replays: &[ReplayOut],
) -> IndexFile {
    let mut version_min = None;
    let mut version_max = None;
    let mut earliest: Option<(TimestampKey, String)> = None;
    let mut latest: Option<(TimestampKey, String)> = None;
    let mut map_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut faction_picks = BTreeMap::new();
    let mut faction_wins = BTreeMap::new();
    let mut matches_with_winner = 0u32;
    let mut parsed_ok = 0u32;
    for replay in replays {
        if replay.command_error.is_none() {
            parsed_ok += 1;
        }
        version_min = Some(version_min.map_or(replay.version, |v: u32| v.min(replay.version)));
        version_max = Some(version_max.map_or(replay.version, |v: u32| v.max(replay.version)));
        if let Some(key) = timestamp_key(&replay.timestamp) {
            match &earliest {
                Some((prev, _)) if key >= *prev => {}
                _ => earliest = Some((key, replay.timestamp.clone())),
            }
            match &latest {
                Some((prev, _)) if key <= *prev => {}
                _ => latest = Some((key, replay.timestamp.clone())),
            }
        }
        *map_counts.entry(replay.map_name.clone()).or_insert(0) += 1;
        if replay.winner_team.is_some() {
            matches_with_winner += 1;
        }
        for player in &replay.players {
            *faction_picks.entry(player.faction.clone()).or_insert(0) += 1;
            if Some(player.team) == replay.winner_team {
                *faction_wins.entry(player.faction.clone()).or_insert(0) += 1;
            }
        }
    }
    let mut maps: Vec<MapStat> = map_counts
        .into_iter()
        .map(|(name, games)| MapStat { name, games })
        .collect();
    maps.sort_by(|a, b| b.games.cmp(&a.games).then_with(|| a.name.cmp(&b.name)));
    IndexFile {
        schema: INDEX_SCHEMA.to_string(),
        notes: INDEX_NOTES.to_string(),
        source_dir: dir.display().to_string(),
        replay_files: total as u32,
        parsed_ok,
        parse_errors: errors
            .iter()
            .map(|(file, error)| ParseErrorRec {
                file: file.clone(),
                error: error.clone(),
            })
            .collect(),
        version_min,
        version_max,
        timestamp_earliest: earliest.map(|(_, raw)| raw),
        timestamp_latest: latest.map(|(_, raw)| raw),
        maps,
        faction_picks,
        faction_wins,
        matches_with_winner,
        replays: replays.to_vec(),
    }
}

type TimestampKey = (i32, u32, u32, u32, u32);

fn timestamp_key(raw: &str) -> Option<TimestampKey> {
    let mut parts = raw.split_whitespace();
    let date = parts.next()?;
    let time = parts.next()?;
    let ampm = parts.next()?;
    let (year, month, day) = if date.contains('-') {
        let mut it = date.split('-');
        let year = it.next()?.parse().ok()?;
        let month = it.next()?.parse().ok()?;
        let day = it.next()?.parse().ok()?;
        (year, month, day)
    } else if date.contains('/') {
        let mut it = date.split('/');
        let month = it.next()?.parse().ok()?;
        let day = it.next()?.parse().ok()?;
        let year = it.next()?.parse().ok()?;
        (year, month, day)
    } else {
        return None;
    };
    let mut hm = time.split(':');
    let mut hour: u32 = hm.next()?.parse().ok()?;
    let minute: u32 = hm.next()?.parse().ok()?;
    if ampm.eq_ignore_ascii_case("AM") {
        if hour == 12 {
            hour = 0;
        }
    } else if ampm.eq_ignore_ascii_case("PM") {
        if hour != 12 {
            hour = hour.saturating_add(12);
        }
    } else {
        return None;
    }
    if hour > 23 || minute > 59 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some((year, month, day, hour, minute))
}

struct GameView<'a> {
    won: bool,
    player: &'a PlayerOut,
}

fn build_profiles(replays: &[ReplayOut]) -> (ProfilesFile, u32) {
    let mut games: BTreeMap<String, Vec<GameView<'_>>> = BTreeMap::new();
    for replay in replays {
        for player in &replay.players {
            let key = player
                .steam_id
                .clone()
                .map(|id| format!("steam:{id}"))
                .unwrap_or_else(|| format!("name:{}", player.name.to_lowercase()));
            let won = replay.winner_team == Some(player.team);
            games.entry(key).or_default().push(GameView { won, player });
        }
    }
    let unique_players = games.len() as u32;
    let mut ranked: Vec<(u32, String, &Vec<GameView<'_>>)> = games
        .iter()
        .map(|(key, rows)| (rows.len() as u32, key.clone(), rows))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let players: Vec<PlayerProfile> = ranked
        .iter()
        .take(TOP_PLAYERS)
        .map(|(_, _, rows)| profile_of(rows))
        .collect();
    let mut archetypes = Vec::new();
    for player in &players {
        archetypes.extend(archetypes_of(player));
    }
    let file = ProfilesFile {
        schema: PROFILE_SCHEMA.to_string(),
        notes: "\
archetypes[].opening is the most common first 8-10 build steps for that player and faction, \
with the median timestamp of each step. commander and bulletins are retail server ids \
(RETAIL_COMMANDERS / RETAIL_BULLETINS) when the id is known. \
Load this list directly as named AI player archetypes."
            .to_string(),
        player_count_in_pack: unique_players,
        top_n: players.len() as u32,
        players,
        archetypes,
    };
    (file, unique_players)
}

fn profile_of(rows: &[GameView<'_>]) -> PlayerProfile {
    let mut name_counts: HashMap<&str, u32> = HashMap::new();
    for row in rows {
        *name_counts.entry(row.player.name.as_str()).or_insert(0) += 1;
    }
    let name = name_counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)))
        .map(|(name, _)| name.to_string())
        .unwrap_or_default();
    let steam_id = rows.iter().find_map(|row| row.player.steam_id.clone());
    let profile_id = rows.iter().find_map(|row| row.player.profile_id);
    let mut by_faction: BTreeMap<String, Vec<&GameView<'_>>> = BTreeMap::new();
    let mut wins = 0u32;
    for row in rows {
        if row.won {
            wins += 1;
        }
        by_faction
            .entry(row.player.faction.clone())
            .or_default()
            .push(row);
    }
    let factions = by_faction
        .into_iter()
        .map(|(faction, games)| (faction, faction_profile(&games)))
        .collect();
    PlayerProfile {
        name,
        steam_id,
        profile_id,
        games: rows.len() as u32,
        wins,
        factions,
    }
}

fn faction_profile(rows: &[&GameView<'_>]) -> FactionProfile {
    let mut commanders: HashMap<u32, u32> = HashMap::new();
    let mut bulletins: HashMap<u32, u32> = HashMap::new();
    let mut wins = 0u32;
    let mut openings: Vec<&[BuildStep]> = Vec::new();
    for row in rows {
        if row.won {
            wins += 1;
        }
        if let Some(selected) = &row.player.selected_commander {
            *commanders.entry(selected.server_id).or_insert(0) += 1;
        } else {
            for item in &row.player.commanders {
                *commanders.entry(item.server_id).or_insert(0) += 1;
            }
        }
        for item in &row.player.bulletins {
            *bulletins.entry(item.server_id).or_insert(0) += 1;
        }
        if !row.player.opening.is_empty() {
            openings.push(row.player.opening.as_slice());
        }
    }
    FactionProfile {
        games: rows.len() as u32,
        wins,
        commanders: counted_items(commanders),
        bulletins: counted_items(bulletins),
        openings: opening_patterns(&openings, rows.len() as u32),
    }
}

fn counted_items(counts: HashMap<u32, u32>) -> Vec<CountedItem> {
    let mut rows: Vec<CountedItem> = counts
        .into_iter()
        .map(|(server_id, games)| {
            let item = catalog_from_server(server_id, None);
            CountedItem {
                server_id,
                name: item.name,
                key: item.key,
                games,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.games
            .cmp(&a.games)
            .then_with(|| a.server_id.cmp(&b.server_id))
    });
    rows.truncate(8);
    rows
}

fn step_sig(step: &BuildStep) -> (StepKind, String) {
    let name = step
        .stem
        .clone()
        .unwrap_or_else(|| format!("pbgid:{}", step.pbgid));
    (step.kind, name)
}

fn opening_patterns(openings: &[&[BuildStep]], faction_games: u32) -> Vec<OpeningPattern> {
    let usable: Vec<&[BuildStep]> = if openings.iter().any(|steps| steps.len() >= 4) {
        openings
            .iter()
            .copied()
            .filter(|steps| steps.len() >= 4)
            .collect()
    } else {
        openings.to_vec()
    };
    let mut groups: HashMap<Vec<(StepKind, String)>, Vec<&[BuildStep]>> = HashMap::new();
    for steps in usable {
        let sig: Vec<(StepKind, String)> = steps.iter().take(8).map(step_sig).collect();
        groups.entry(sig).or_default().push(steps);
    }
    #[allow(
        clippy::type_complexity,
        reason = "local snapshot tuple, used only in this function"
    )]
    let mut ranked: Vec<(Vec<(StepKind, String)>, Vec<&[BuildStep]>)> =
        groups.into_iter().collect();
    ranked.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let mut patterns = Vec::new();
    for (index, (_, members)) in ranked.into_iter().enumerate() {
        if members.is_empty() {
            continue;
        }
        // A one-off line is not a "common" opening once the player has a real sample
        // of that faction. The most frequent line is always kept.
        if index > 0 && faction_games >= 4 && members.len() < 2 {
            continue;
        }
        if patterns.len() == 3 {
            break;
        }
        let pattern = OpeningPattern {
            games: members.len() as u32,
            steps: consensus_steps(&members),
        };
        if !pattern.steps.is_empty() {
            patterns.push(pattern);
        }
    }
    patterns
}

fn consensus_steps(members: &[&[BuildStep]]) -> Vec<OpeningStep> {
    let mut out = Vec::new();
    for index in 0..OPENING_STEPS {
        let mut groups: HashMap<(StepKind, String), Vec<&BuildStep>> = HashMap::new();
        for steps in members {
            let Some(step) = steps.get(index) else {
                continue;
            };
            groups.entry(step_sig(step)).or_default().push(step);
        }
        let mut ranked: Vec<((StepKind, String), Vec<&BuildStep>)> = groups.into_iter().collect();
        ranked.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        let Some((_, steps)) = ranked.into_iter().next() else {
            break;
        };
        if steps.is_empty() {
            break;
        }
        let mut secs: Vec<f64> = steps.iter().map(|step| step.sec).collect();
        let proto = steps[0];
        out.push(OpeningStep {
            kind: proto.kind,
            pbgid: proto.pbgid,
            blueprint: proto.blueprint.clone(),
            stem: proto.stem.clone(),
            name: proto.name.clone(),
            median_sec: median(&mut secs),
            games: steps.len() as u32,
        });
    }
    out
}

fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}

/// One archetype per common opening, for each army the player has at least
/// [`MIN_PROFILE_GAMES`] games on.
fn archetypes_of(player: &PlayerProfile) -> Vec<Archetype> {
    let mut out = Vec::new();
    for (faction, row) in &player.factions {
        if row.games < MIN_PROFILE_GAMES {
            continue;
        }
        for (index, pattern) in row.openings.iter().enumerate() {
            if pattern.steps.is_empty() {
                continue;
            }
            let commander = row.commanders.first().map(|item| CatalogItem {
                server_id: item.server_id,
                selection_id: None,
                name: item.name.clone(),
                key: item.key.clone(),
            });
            let bulletins = row
                .bulletins
                .iter()
                .take(3)
                .map(|item| CatalogItem {
                    server_id: item.server_id,
                    selection_id: None,
                    name: item.name.clone(),
                    key: item.key.clone(),
                })
                .collect();
            out.push(Archetype {
                id: format!("{}__{faction}__{index}", slug(&player.name)),
                player_name: player.name.clone(),
                steam_id: player.steam_id.clone(),
                faction: faction.clone(),
                games: pattern.games,
                faction_games: row.games,
                commander,
                bulletins,
                opening: pattern.steps.clone(),
            });
        }
    }
    out
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut prev_us = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_us = false;
        } else if !prev_us && !out.is_empty() {
            out.push('_');
            prev_us = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        "player".to_string()
    } else {
        trimmed
    }
}

fn make_report(
    index: &IndexFile,
    profiles: &ProfilesFile,
    unique_players: u32,
    blueprints: &HashMap<u32, Blueprint>,
    out_dir: &Path,
) -> IndexReport {
    let mut steps = 0u32;
    let mut steps_named = 0u32;
    let mut command_errors = 0usize;
    for replay in &index.replays {
        if replay.command_error.is_some() {
            command_errors += 1;
        }
        for player in &replay.players {
            for step in player.opening.iter().chain(player.midgame.iter()) {
                steps += 1;
                if step.name.is_some() {
                    steps_named += 1;
                }
            }
        }
    }
    let mut samples = Vec::new();
    for code in ["soviet", "german", "aef", "west_german", "british"] {
        let Some(best) = profiles
            .archetypes
            .iter()
            .filter(|row| row.faction == code)
            .max_by_key(|row| row.games)
        else {
            continue;
        };
        let label = Faction::from_code(code)
            .map(Faction::display_name)
            .unwrap_or(code)
            .to_string();
        samples.push(SampleOpening {
            faction: code.to_string(),
            faction_label: label,
            player: best.player_name.clone(),
            games: best.games,
            steps: best.opening.clone(),
        });
    }
    IndexReport {
        total: index.replay_files as usize,
        parsed_ok: index.parsed_ok as usize,
        errors: index
            .parse_errors
            .iter()
            .map(|row| (row.file.clone(), row.error.clone()))
            .collect(),
        command_errors,
        version_min: index.version_min,
        version_max: index.version_max,
        earliest: index.timestamp_earliest.clone(),
        latest: index.timestamp_latest.clone(),
        faction_picks: index.faction_picks.clone(),
        faction_wins: index.faction_wins.clone(),
        matches_with_winner: index.matches_with_winner,
        unique_players,
        top_players: profiles.players.clone(),
        samples,
        out_index: out_dir.join("replay-index.json"),
        out_profiles: out_dir.join("player-profiles.json"),
        blueprints: blueprints.len(),
        steps,
        steps_named,
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let file = File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn decode_timestamp(bytes: &[u8]) -> String {
    let mut units = Vec::new();
    for pair in bytes.as_chunks::<2>().0 {
        let v = u16::from_le_bytes([pair[0], pair[1]]);
        if v == 0 || units.len() == 128 {
            break;
        }
        units.push(v);
    }
    String::from_utf16_lossy(&units)
}

fn fmt_sec(sec: f64) -> String {
    let whole = sec.round().max(0.0) as u32;
    format!("{:02}:{:02}", whole / 60, whole % 60)
}

fn kind_label(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Train => "train",
        StepKind::Construct => "construct",
        StepKind::Fence => "fence",
        StepKind::Field => "field",
        StepKind::Upgrade => "upgrade",
        StepKind::CallIn => "callin",
    }
}

fn repo_root() -> PathBuf {
    normalize_path(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

fn normalize_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn output_is_inside_repo(path: &Path) -> bool {
    normalize_path(path).starts_with(repo_root())
}

fn ensure_output_outside_repo(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("index-replays output directory is empty");
    }
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write replay index inside the git repo ({})",
            normalize_path(path).display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u16(buf: &mut Vec<u8>, v: u16) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_u64(buf: &mut Vec<u8>, v: u64) {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn push_utf8(buf: &mut Vec<u8>, text: &str) {
        push_u32(buf, text.len() as u32);
        buf.extend_from_slice(text.as_bytes());
    }
    fn push_utf16(buf: &mut Vec<u8>, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        push_u32(buf, units.len() as u32);
        for unit in units {
            push_u16(buf, unit);
        }
    }
    fn push_empty_item(buf: &mut Vec<u8>) {
        push_u16(buf, 1);
    }
    fn push_item(buf: &mut Vec<u8>, selection: u32, server: u32) {
        push_u16(buf, 0x109);
        push_u32(buf, selection);
        push_u32(buf, 0);
        push_u32(buf, server);
        push_u32(buf, 0);
        push_u16(buf, 0);
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "flat helper: bundling its inputs into a struct would only move the list"
    )]
    fn push_player(
        buf: &mut Vec<u8>,
        name: &str,
        team: u32,
        faction: &str,
        steam: u64,
        profile: u32,
        commander_sel: u32,
        commander_sid: u32,
        bulletin_sid: u32,
    ) {
        buf.push(1);
        push_utf16(buf, name);
        push_u32(buf, team);
        push_utf8(buf, faction);
        push_u32(buf, 5);
        push_u32(buf, 0);
        push_utf8(buf, "default");
        push_u32(buf, 0);
        push_u32(buf, 1);
        push_u32(buf, 0);
        push_u32(buf, 5);
        push_u16(buf, 1);
        for _ in 0..3 {
            push_empty_item(buf);
        }
        push_u16(buf, 1);
        push_u32(buf, profile);
        push_u32(buf, 0);
        push_u64(buf, steam);
        for _ in 0..3 {
            push_empty_item(buf);
        }
        push_u32(buf, 1);
        push_item(buf, commander_sel, commander_sid);
        push_u32(buf, 1);
        push_item(buf, 7, bulletin_sid);
        push_u32(buf, 0);
        push_u64(buf, 0);
    }

    fn chunk(kind: &[u8; 4], id: &[u8; 4], version: u32, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(kind);
        out.extend_from_slice(id);
        push_u32(&mut out, version);
        push_u32(&mut out, body.len() as u32);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        out.extend_from_slice(body);
        out
    }

    fn bundle(part: &[u8]) -> Vec<u8> {
        let blen = (part.len() + 1) as u32;
        let mut out = Vec::new();
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, blen);
        out.push((blen % 256) as u8);
        out.push((part.len() + 1) as u8);
        out.extend_from_slice(part);
        out
    }

    fn tick(tick_id: u32, part: &[u8]) -> Vec<u8> {
        let bundled = bundle(part);
        let mut body = Vec::new();
        body.push(0x20);
        push_u32(&mut body, tick_id);
        push_u32(&mut body, 0);
        push_u32(&mut body, 1);
        body.extend_from_slice(&bundled);
        let mut out = Vec::new();
        push_u32(&mut out, 0);
        push_u32(&mut out, body.len() as u32);
        out.extend_from_slice(&body);
        out
    }

    fn part_pbg(slot: u8, action: u8, sub: u8, pbgid: u32) -> Vec<u8> {
        let mut part = vec![0, action, slot, 1, slot, 1, 0, 0x10, 3, 0, 0, sub, 0x0a, 1];
        part.extend_from_slice(&pbgid.to_le_bytes());
        part.extend_from_slice(&[0, 0]);
        part
    }

    fn part_set(slot: u8, selection: u32) -> Vec<u8> {
        let mut part = vec![
            0, 99, slot, 1, slot, 1, 0, 0, 0, 3, 0xe9, 0x16, 0x0a, 0x09, 0x01,
        ];
        part.extend_from_slice(&selection.to_le_bytes());
        part
    }

    fn part_surrender(slot: u8) -> Vec<u8> {
        // Retail layout: slot at byte 2, and a non-zero decoy at byte 4.
        let mut part = vec![0, 100, slot, 0, 0, 0, 0, 0, 0, 3, 0xec, 0xff];
        part[4] = 0x7f;
        part
    }

    fn synthetic_replay() -> Vec<u8> {
        let path = "DATA:scenarios\\mp\\test_map\\test_map";
        let mut sdsc = Vec::new();
        for value in [0u32, 0, 1, 3, 0, 0, 0] {
            push_u32(&mut sdsc, value);
        }
        push_utf8(&mut sdsc, path);
        sdsc.extend_from_slice(&[0u8; 16]);
        push_utf16(&mut sdsc, "$111");
        push_u32(&mut sdsc, 0);
        push_u32(&mut sdsc, 0);
        push_u32(&mut sdsc, 2);
        push_u32(&mut sdsc, 256);
        push_u32(&mut sdsc, 256);

        let mut players = Vec::new();
        push_u32(&mut players, 1);
        push_u32(&mut players, 0);
        push_u32(&mut players, 0);
        push_u16(&mut players, 0);
        push_u32(&mut players, 99);
        push_u32(&mut players, 2);
        push_player(
            &mut players,
            "Tester",
            0,
            "soviet",
            STEAM64_BASE + 12345,
            4242,
            0x1111_1111,
            5575,
            5857,
        );
        push_player(
            &mut players,
            "Other",
            1,
            "german",
            STEAM64_BASE + 99,
            7,
            0x2222_2222,
            5572,
            5857,
        );
        let info = chunk(b"DATA", b"DATA", 28, &players);
        let fold = chunk(b"FOLD", b"INFO", 4, &info);
        let scenario = chunk(b"DATA", b"SDSC", 2020, &sdsc);

        let mut chunky = b"Relic Chunky\r\n\x1a\0".to_vec();
        for value in [3u32, 1, 36, 28, 1] {
            push_u32(&mut chunky, value);
        }
        chunky.extend_from_slice(&scenario);
        chunky.extend_from_slice(&fold);

        let mut file = vec![0, 0, 0x20, 0x4E];
        file.extend_from_slice(b"COH2_REC");
        for unit in "1/2/2020 3:04 PM".encode_utf16() {
            push_u16(&mut file, unit);
        }
        push_u16(&mut file, 0);
        file.resize(76, 0);
        file.extend_from_slice(&chunky);
        file.extend_from_slice(&tick(80, &part_pbg(0, 3, 0x14, 108)));
        file.extend_from_slice(&tick(96, &part_set(0, 0x1111_1111)));
        file.extend_from_slice(&tick(800, &part_surrender(0)));
        file
    }

    #[test]
    fn parses_header_chunky_players_and_build_step() {
        let bytes = synthetic_replay();
        assert_eq!(&bytes[4..12], b"COH2_REC");
        let chunky_at = bytes
            .windows(12)
            .position(|w| w == b"Relic Chunky")
            .unwrap();
        assert_eq!(chunky_at, 76);
        let end = chunky_end(&bytes, chunky_at).unwrap();
        let chunky = ChunkyFile::parse(&bytes[chunky_at..end]).expect("chunky");
        assert!(chunky.chunks.iter().any(|chunk| chunk.id_str() == "SDSC"));
        assert!(chunky.chunks.iter().any(|chunk| chunk.id_str() == "INFO"));

        let parsed = parse_replay_bytes("synthetic.rec", &bytes).expect("parse");
        assert_eq!(parsed.version, 0x4E20);
        assert_eq!(parsed.timestamp, "1/2/2020 3:04 PM");
        assert_eq!(parsed.map_name, "test_map");
        assert!(parsed.map_path.contains("test_map"));
        assert_eq!(parsed.map_name_id.as_deref(), Some("$111"));
        assert!(parsed.command_error.is_none());
        assert_eq!(parsed.players.len(), 2);
        assert_eq!(parsed.players[0].name, "Tester");
        assert_eq!(parsed.players[0].faction, "soviet");
        assert_eq!(parsed.players[0].team, 0);
        assert_eq!(
            parsed.players[0].steam_id.as_deref(),
            Some("76561197960278073")
        );
        assert_eq!(parsed.players[0].commanders[0].server_id, 5575);
        assert_eq!(parsed.players[1].faction, "german");

        let done = finalize_replay(parsed, &HashMap::new());
        assert_eq!(done.winner_team, Some(1));
        assert_eq!(done.players[0].command_slot, Some(0));
        let selected = done.players[0].selected_commander.as_ref().unwrap();
        assert_eq!(selected.server_id, 5575);
        assert_eq!(
            selected.name.as_deref(),
            Some("Guard Motor Coordination Tactics")
        );
        assert_eq!(
            selected.key.as_deref(),
            Some("guard_motor_coordination_tactics")
        );
        assert_eq!(
            done.players[0].bulletins[0].name.as_deref(),
            Some("Artillery Production I")
        );
        assert_eq!(done.players[0].opening.len(), 1);
        assert_eq!(done.players[0].opening[0].kind, StepKind::Train);
        assert_eq!(done.players[0].opening[0].pbgid, 108);
        assert_eq!(done.players[0].opening[0].sec, 10.0);
        assert!(done.players[1].opening.is_empty());
    }

    #[test]
    fn rejects_a_file_without_the_replay_magic() {
        let err = parse_replay_bytes("nope.rec", b"not a replay").unwrap_err();
        assert!(err.contains("COH2_REC"));
    }

    #[test]
    fn refuses_an_output_directory_inside_the_repo() {
        let inside = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("replay-out");
        assert!(output_is_inside_repo(&inside));
        assert!(ensure_output_outside_repo(&inside).is_err());
        let outside = crate::research_paths::expand(DEFAULT_OUT_DIR);
        assert!(!output_is_inside_repo(&outside));
        assert!(ensure_output_outside_repo(&outside).is_ok());
    }

    #[test]
    fn median_and_timestamp_keys() {
        let mut odds = vec![1.0, 9.0, 3.0];
        assert_eq!(median(&mut odds), 3.0);
        let mut evens = vec![1.0, 3.0];
        assert_eq!(median(&mut evens), 2.0);
        assert!(timestamp_key("1/2/2020 3:04 PM") < timestamp_key("2024-05-30 3:03 PM"));
        assert!(timestamp_key("2020-10-21 11:53 PM") < timestamp_key("6/8/2026 9:29 PM"));
    }

    #[test]
    fn smoke_real_playback_file() {
        let dir = crate::research_paths::expand(DEFAULT_REPLAY_DIR);
        if !dir.is_dir() {
            return;
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("rec") {
                files.push(path);
            }
        }
        files.sort();
        assert!(!files.is_empty());
        let bytes = std::fs::read(&files[0]).unwrap();
        let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
        let parsed = parse_replay_bytes(&name, &bytes).unwrap_or_else(|err| {
            panic!("smoke parse {}: {err}", files[0].display());
        });
        assert!(parsed.version >= 19545, "build {}", parsed.version);
        assert!(parsed.map_path.to_ascii_lowercase().contains("scenario"));
        assert!(!parsed.map_name.is_empty());
        assert!(parsed.players.len() >= 2);
        assert!(parsed.command_error.is_none(), "{:?}", parsed.command_error);
        assert!(parsed.tick_count > 0);
        assert!(
            parsed
                .players
                .iter()
                .any(|player| player.steam_id.is_some())
        );
        assert!(
            parsed
                .players
                .iter()
                .any(|player| !player.commanders.is_empty())
        );
        let done = finalize_replay(parsed, &HashMap::new());
        assert!(done.duration_sec > 0.0);
        assert!(
            done.players
                .iter()
                .any(|player| player.command_slot.is_some())
        );
        assert!(done.players.iter().any(|player| !player.opening.is_empty()));
    }

    #[test]
    fn winner_requires_the_whole_team_to_surrender() {
        let players = vec![
            player_stub(0),
            player_stub(0),
            player_stub(1),
            player_stub(1),
        ];
        let one: std::collections::HashSet<usize> = [0].into_iter().collect();
        assert_eq!(infer_winner(&players, &one), None);
        let team: std::collections::HashSet<usize> = [0, 1].into_iter().collect();
        assert_eq!(infer_winner(&players, &team), Some(1));
    }

    fn player_stub(team: u32) -> ParsedPlayer {
        ParsedPlayer {
            name: "x".into(),
            faction: "soviet".into(),
            team,
            steam_id: None,
            profile_id: None,
            commanders: Vec::new(),
            bulletins: Vec::new(),
        }
    }

    fn faction_row(games: u32, opening_games: &[u32]) -> FactionProfile {
        FactionProfile {
            games,
            wins: 0,
            commanders: Vec::new(),
            bulletins: Vec::new(),
            openings: opening_games
                .iter()
                .map(|count| OpeningPattern {
                    games: *count,
                    steps: vec![OpeningStep {
                        kind: StepKind::Construct,
                        pbgid: 1,
                        blueprint: None,
                        stem: Some("barracks".into()),
                        name: None,
                        median_sec: 30.0,
                        games: *count,
                    }],
                })
                .collect(),
        }
    }

    #[test]
    fn archetypes_need_five_games_on_that_army() {
        assert_eq!(MIN_PROFILE_GAMES, 5);
        let mut factions = BTreeMap::new();
        // Four Soviet games: not enough for a playstyle.
        factions.insert("soviet".to_string(), faction_row(4, &[4]));
        // Exactly five Wehrmacht games: kept, both openings, even the two-game one.
        factions.insert("german".to_string(), faction_row(5, &[3, 2]));
        // Twelve US games: kept.
        factions.insert("aef".to_string(), faction_row(12, &[9]));
        // One British game: dropped.
        factions.insert("british".to_string(), faction_row(1, &[1]));
        let player = PlayerProfile {
            name: "Tester".into(),
            steam_id: None,
            profile_id: None,
            games: 22,
            wins: 0,
            factions,
        };
        let rows = archetypes_of(&player);
        let kept: Vec<(&str, u32, u32)> = rows
            .iter()
            .map(|row| (row.faction.as_str(), row.games, row.faction_games))
            .collect();
        assert_eq!(kept, [("aef", 9, 12), ("german", 3, 5), ("german", 2, 5)]);
        assert!(
            rows.iter()
                .all(|row| row.faction_games >= MIN_PROFILE_GAMES)
        );
        assert!(
            !rows
                .iter()
                .any(|row| row.faction == "soviet" || row.faction == "british")
        );
        let json = serde_json::to_value(&rows[0]).unwrap();
        assert_eq!(json["faction_games"], 12);
        assert_eq!(json["games"], 9);
    }
}
