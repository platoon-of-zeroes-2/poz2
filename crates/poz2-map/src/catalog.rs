//! Official multiplayer map catalog.
//!
//! Walks `data/scenarios/mp/*.sgb` and reads only the small `.info` / `.options`
//! sidecars (plus a VFS existence check for the minimap TGA). Scenario terrain
//! is never parsed. [`crate::community_maps`] reads the same row out of a map archive that is
//! not mounted.

use poz2_vfs::Vfs;

use crate::{ScenarioInfo, parse_info_lua};

/// Where a scenario's sidecar files are read from, by VFS path.
pub(crate) trait ScenarioFiles {
    /// The file's bytes, or `None` when it is missing or unreadable.
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    fn has_file(&self, path: &str) -> bool;
}

impl ScenarioFiles for Vfs {
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.read(path).ok()
    }

    fn has_file(&self, path: &str) -> bool {
        self.get(path).is_some()
    }
}

/// One official multiplayer scenario under `data/scenarios/mp/`.
#[derive(Debug, Clone)]
pub struct MapCatalogEntry {
    /// VFS path of the scenario, e.g. `data/scenarios/mp/(2-4)_langres/langres.sgb`.
    pub scenario_path: String,
    /// Readable name. `$locid` values are resolved through `ucs_lookup`; otherwise
    /// the folder or file slug is cleaned (`8p_tundra` → `Tundra`, `(2) Langreskaya` → `Langreskaya`).
    pub display_name: String,
    /// Playable slots: `max(info.maxplayers, HQ spawn count)`, snapped to 2, 4, 6, or 8.
    pub max_players: u32,
    /// Snow / winter climate. `uses_ice`, or a winter/snow hint in the path or name.
    pub is_winter: bool,
    /// `visible_in_lobby` from the `.options` sidecar. Missing options count as hidden.
    pub lobby_visible: bool,
    pub vp_count: usize,
    pub fuel_count: usize,
    pub mun_count: usize,
    /// Companion minimap, preferring `<stem>_mm_high.tga`, then `_mm.tga`, then `_mm_low.tga`.
    pub minimap_path: Option<String>,
}

impl MapCatalogEntry {
    /// A Relic multiplayer scenario, not a community or tooling layout.
    /// See [`is_official_scenario_path`].
    pub fn is_official(&self) -> bool {
        is_official_scenario_path(&self.scenario_path)
    }

    /// Whether this scenario belongs to the official CoH2 (patch 4.0.24336.0) automatch
    /// rotation lineup.
    pub fn is_automatch(&self) -> bool {
        is_automatch_scenario_path(&self.scenario_path)
    }
}

/// One ranked automatch queue of the retail game (`matchTypeID` 1 to 4 in
/// `data/game/automatchmaps.lua`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AutomatchBracket {
    OneVOne,
    TwoVTwo,
    ThreeVThree,
    FourVFour,
}

impl AutomatchBracket {
    pub const ALL: [AutomatchBracket; 4] = [
        AutomatchBracket::OneVOne,
        AutomatchBracket::TwoVTwo,
        AutomatchBracket::ThreeVThree,
        AutomatchBracket::FourVFour,
    ];

    /// Relic's `matchTypeID` for the queue (1 = 1v1 ... 4 = 4v4).
    pub fn match_type_id(self) -> u32 {
        match self {
            AutomatchBracket::OneVOne => 1,
            AutomatchBracket::TwoVTwo => 2,
            AutomatchBracket::ThreeVThree => 3,
            AutomatchBracket::FourVFour => 4,
        }
    }

    pub fn from_match_type_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.match_type_id() == id)
    }

    /// Players per side.
    pub fn team_size(self) -> u32 {
        self.match_type_id()
    }

    pub fn label(self) -> &'static str {
        match self {
            AutomatchBracket::OneVOne => "1v1",
            AutomatchBracket::TwoVTwo => "2v2",
            AutomatchBracket::ThreeVThree => "3v3",
            AutomatchBracket::FourVFour => "4v4",
        }
    }
}

const AM_1: u8 = 1;
const AM_2: u8 = 2;
const AM_3: u8 = 4;
const AM_4: u8 = 8;

/// The final ranked automatch map pool of retail CoH2 4.0.24336.0.
///
/// Built from two sources. The base is `data/game/automatchmaps.lua` in the live
/// install (254 rows, the 2015 lineup): only `matchTypeID` 1 to 4 are the ranked
/// player-versus-player queues; 0 is the custom-game list and 5 to 16 are the
/// versus-AI queues, so those rows are left out (28 maps). On top come the maps the
/// later ladder pools added (Red Ball Express, Whiteball Express, Nordwind, General
/// Mud, Port of Hamburg, Hill 400, City 17 Winter, Eindhoven Country, Poltava
/// Station, Arnhem Checkpoint, Vilshanka, Nexus, Alliance of Defiance). Every stem
/// was checked against JD's live `MPScenarios.sga` (2026-12-08), so each one is a
/// real installed scenario file; retail spells some of them oddly
/// (`4p_einhoven_country`, `aod`, `(2-4)_compound` for Poltava Station).
///
/// Each entry is the scenario file stem (lower case, as it sits under
/// `data/scenarios/mp/`) and a bit mask of its brackets (1v1 = 1, 2v2 = 2,
/// 3v3 = 4, 4v4 = 8). 44 maps: 14 in 1v1, 15 in 2v2, 16 in 3v3, 13 in 4v4.
pub const RETAIL_AUTOMATCH_LINEUP: &[(&str, u8)] = &[
    // 1v1
    ("2p_coh2_resistance", AM_1),
    ("2p_crossing_in_the_woods", AM_1 | AM_2),
    ("2p_faymonville_approach", AM_1),
    ("2p_kholodnaya_ferma_battlefield", AM_1),
    ("2p_kholodnaya_ferma_spring_frontline", AM_1),
    ("2p_la_gleize_breakout", AM_1),
    ("4p_minsk_pocket_frontline", AM_1 | AM_2),
    ("4p_road_to_kharkov", AM_1 | AM_2),
    ("4p_semois", AM_1 | AM_2),
    ("4p_semois_winter", AM_1 | AM_2),
    ("langres", AM_1),
    ("2p_arnhem_checkpoint", AM_1),
    ("vilshanka", AM_1),
    ("nexus", AM_1),
    // 2v2
    ("4p_hurtgen_forest", AM_2),
    ("4p_moscow_outskirts_fall_frontline", AM_2),
    ("4p_moscow_outskirts_frontline", AM_2),
    ("4p_rails_and_metal", AM_2),
    ("4p_rzhev_frontline", AM_2 | AM_3),
    ("4p_trois_pont", AM_2),
    ("4p_vaux_farmlands", AM_2),
    ("6p_ettelbruck_station", AM_2 | AM_3),
    ("4p_einhoven_country", AM_2),
    ("aod", AM_2),
    // 3v3
    ("4_6_rostov", AM_3 | AM_4),
    ("4p_coh2_okariver_frontline", AM_3),
    ("6p_angermuende", AM_3),
    ("6p_lazenrath_ambush", AM_3 | AM_4),
    ("8p_coh2_city_17_spring_frontline", AM_3 | AM_4),
    ("8p_coh2_thesteppes_frontline", AM_3 | AM_4),
    ("8p_la_gleize", AM_3 | AM_4),
    ("8p_lienne_forest", AM_3 | AM_4),
    ("anotherstalingrad", AM_3),
    ("(2-4)_compound", AM_3),
    ("6p_general_mud", AM_3),
    ("6p_port_of_hamburg", AM_3),
    ("6p_hill_400", AM_3),
    ("8p_coh2_city_17_winter_battlefield", AM_3 | AM_4),
    // 4v4
    ("8p_redball_express", AM_4),
    ("8p_whiteball_express", AM_4),
    ("8p_nordwind", AM_4),
    ("8p_general_mud", AM_4),
    ("8p_port_of_hamburg", AM_4),
    ("8p_hill_400", AM_4),
];

fn scenario_stem(path: &str) -> String {
    let p = path.to_ascii_lowercase().replace('\\', "/");
    let file = p.rsplit('/').next().unwrap_or(&p);
    file.trim_end_matches(".sgb").to_string()
}

/// Ranked automatch brackets the scenario at `path` is played in, empty when it is
/// not in the retail lineup. `path` may be a full VFS path or a bare scenario stem.
pub fn automatch_brackets(path: &str) -> Vec<AutomatchBracket> {
    let p = path.to_ascii_lowercase().replace('\\', "/");
    if p.contains('/') && !is_official_scenario_path(&p) {
        return Vec::new();
    }
    let stem = scenario_stem(&p);
    let Some(&(_, mask)) = RETAIL_AUTOMATCH_LINEUP
        .iter()
        .find(|(name, _)| *name == stem)
    else {
        return Vec::new();
    };
    AutomatchBracket::ALL
        .into_iter()
        .enumerate()
        .filter(|(i, _)| mask & (1u8 << i) != 0)
        .map(|(_, b)| b)
        .collect()
}

/// Official CoH2 ranked automatch lineup check: the scenario appears in at least one
/// of the 1v1, 2v2, 3v3 or 4v4 queues of retail `automatchmaps.lua`.
pub fn is_automatch_scenario_path(path: &str) -> bool {
    !automatch_brackets(path).is_empty()
}

/// Every stem in the ranked lineup for one bracket.
pub fn automatch_lineup(bracket: AutomatchBracket) -> Vec<&'static str> {
    RETAIL_AUTOMATCH_LINEUP
        .iter()
        .filter(|(_, mask)| mask & (1u8 << (bracket.match_type_id() - 1)) != 0)
        .map(|(name, _)| *name)
        .collect()
}

/// Official Relic multiplayer layout: under `data/scenarios/mp/`, not under
/// `mp/community/` (workshop maps such as Archipelagos, `community/deathmatch`, or
/// `community/testrangemap`, which arrive through a mod overlay), and not an AI-battle,
/// test or `_ro` working copy (`4p_road_to_kharkov_ai_battle`, `donriveraibattle`,
/// `german_industry_test_map`, `4p_hurtgen_forest_tree_test`, `6p_mudroad311_ro`).
/// Lobby visibility is not used: `2p_sturzdorf` is official but hidden in the lobby.
pub fn is_official_scenario_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase().replace('\\', "/");
    if !p.starts_with("data/scenarios/mp/") || p.contains("/community/") {
        return false;
    }
    let stem = p.rsplit('/').next().unwrap_or(&p).trim_end_matches(".sgb");
    if stem.contains("aibattle") || stem.contains("ai_battle") || stem.ends_with("_ro") {
        return false;
    }
    let junk_tokens = [
        "test",
        "deathmatch",
        "archipelago",
        "archipelagos",
        "testrange",
    ];
    !stem
        .split(['_', ' ', '-'])
        .any(|token| junk_tokens.contains(&token))
        && !is_test_map(&p)
}

/// Official multiplayer rotation, 1v1 to 4v4, as the lobby offers it.
///
/// [`scan_all_mp_maps`] filtered to [`MapCatalogEntry::is_official`]. Ordered by
/// `(max_players, display_name, scenario_path)`: every 2-player map, then 4, 6 and 8.
pub fn scan_official_mp_maps(
    vfs: &Vfs,
    ucs_lookup: Option<&dyn Fn(u32) -> Option<String>>,
) -> Vec<MapCatalogEntry> {
    let mut rows = scan_all_mp_maps(vfs, ucs_lookup);
    rows.retain(MapCatalogEntry::is_official);
    rows
}

/// Every playable multiplayer scenario in the mounted VFS, community and mod maps included.
///
/// Skips scenarios with no `.info` (editor temps, `outsourcing_winter`, `8p_port_of_hamburg_2`),
/// scenarios with no capture points, and test layouts (`specialtest`, `bacon_mirage`).
/// Results are ordered by `(max_players, display_name, scenario_path)`.
pub fn scan_all_mp_maps(
    vfs: &Vfs,
    ucs_lookup: Option<&dyn Fn(u32) -> Option<String>>,
) -> Vec<MapCatalogEntry> {
    let mut rows = Vec::new();
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !is_mp_scenario(path) || is_test_map(path) {
            continue;
        }
        let Some(row) = catalog_row(vfs, path, ucs_lookup) else {
            continue;
        };
        rows.push(row);
    }
    rows.sort_by(catalog_ord);
    rows
}

fn is_mp_scenario(path: &str) -> bool {
    path.starts_with("data/scenarios/mp/") && path.ends_with(".sgb")
}

fn is_test_map(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("specialtest") || p.contains("bacon_mirage")
}

fn catalog_row(
    vfs: &Vfs,
    scenario_path: &str,
    ucs_lookup: Option<&dyn Fn(u32) -> Option<String>>,
) -> Option<MapCatalogEntry> {
    let base = scenario_path.trim_end_matches(".sgb");
    let info_text = read_info(vfs, base)?;
    let info = parse_info_lua(&info_text);
    // No victory, fuel, munition, or strategic points → not a playable layout.
    if count_points(&info.points).capture == 0 {
        return None;
    }
    Some(catalog_entry(vfs, scenario_path, &info_text, &info, ucs_lookup))
}

/// The text of the scenario's `.info`; `base` is its path without `.sgb`.
pub(crate) fn read_info(files: &dyn ScenarioFiles, base: &str) -> Option<String> {
    let bytes = files.read_file(&format!("{base}.info"))?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The catalog row of a scenario whose `.info` text and its parse are at hand.
pub(crate) fn catalog_entry(
    files: &dyn ScenarioFiles,
    scenario_path: &str,
    info_text: &str,
    info: &ScenarioInfo,
    ucs_lookup: Option<&dyn Fn(u32) -> Option<String>>,
) -> MapCatalogEntry {
    let base = scenario_path.trim_end_matches(".sgb");
    let counts = count_points(&info.points);

    let raw_name = scenario_name_token(info_text);
    let stem = base.rsplit('/').next().unwrap_or(base);
    let display_name = resolve_display_name(&raw_name, stem, ucs_lookup);
    let (uses_ice, lobby_visible) = read_options(files, base);
    let is_winter = winter_climate(uses_ice, scenario_path, &display_name, &raw_name);

    MapCatalogEntry {
        scenario_path: scenario_path.to_string(),
        display_name,
        max_players: clamp_player_slots(info.max_players.max(counts.hq)),
        is_winter,
        lobby_visible,
        vp_count: counts.vp,
        fuel_count: counts.fuel,
        mun_count: counts.mun,
        minimap_path: find_minimap(files, base),
    }
}

pub(crate) struct PointCounts {
    pub hq: u32,
    pub vp: usize,
    pub fuel: usize,
    pub mun: usize,
    /// Every point that can be captured, those above and the plain ones.
    pub capture: usize,
}

pub(crate) fn count_points(points: &[crate::MapPoint]) -> PointCounts {
    let mut counts = PointCounts {
        hq: 0,
        vp: 0,
        fuel: 0,
        mun: 0,
        capture: 0,
    };
    for point in points {
        let name = point.ebp_name.to_ascii_lowercase();
        if name.contains("starting_position") {
            counts.hq = counts.hq.saturating_add(1);
            continue;
        }
        if name.contains("victory") {
            counts.vp += 1;
            counts.capture += 1;
        } else if name.contains("fuel") {
            counts.fuel += 1;
            counts.capture += 1;
        } else if name.contains("munition") {
            counts.mun += 1;
            counts.capture += 1;
        } else if name.contains("territory") {
            counts.capture += 1;
        }
    }
    counts
}

/// `maxplayers` on `8p_tundra` is 2 while eight HQ spawns are listed. Snap the
/// larger of those two onto the lobby brackets Relic actually ships.
fn clamp_player_slots(n: u32) -> u32 {
    const SLOTS: [u32; 4] = [2, 4, 6, 8];
    if SLOTS.contains(&n) {
        return n;
    }
    let n = n.max(1);
    let mut best = 2u32;
    let mut best_dist = u32::MAX;
    for slot in SLOTS {
        let dist = n.abs_diff(slot);
        if dist < best_dist || (dist == best_dist && slot > best) {
            best = slot;
            best_dist = dist;
        }
    }
    best
}

fn read_options(files: &dyn ScenarioFiles, base: &str) -> (bool, bool) {
    let Some(bytes) = files.read_file(&format!("{base}.options")) else {
        return (false, false);
    };
    let text = String::from_utf8_lossy(&bytes);
    (
        lua_bool(&text, "uses_ice").unwrap_or(false),
        lua_bool(&text, "visible_in_lobby").unwrap_or(false),
    )
}

fn lua_bool(text: &str, key: &str) -> Option<bool> {
    for raw in text.lines() {
        let Some((k, rhs)) = raw.split_once('=') else {
            continue;
        };
        if k.trim() != key {
            continue;
        }
        return match rhs.trim().trim_end_matches(',').trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        };
    }
    None
}

fn winter_climate(uses_ice: bool, scenario_path: &str, display_name: &str, raw_name: &str) -> bool {
    if uses_ice {
        return true;
    }
    let path = scenario_path.to_ascii_lowercase();
    let stem = path
        .rsplit('/')
        .next()
        .unwrap_or(&path)
        .trim_end_matches(".sgb");
    if path.contains("winter") || path.contains("snow") || stem.ends_with("wx") {
        return true;
    }
    let name = display_name.to_ascii_lowercase();
    let raw = raw_name.to_ascii_lowercase();
    name.contains("winter")
        || name.contains("snow")
        || raw.contains("winter")
        || raw.contains("snow")
}

fn find_minimap(files: &dyn ScenarioFiles, base: &str) -> Option<String> {
    for suffix in ["_mm_high.tga", "_mm.tga", "_mm_low.tga"] {
        let path = format!("{base}{suffix}");
        if files.has_file(&path) {
            return Some(path);
        }
    }
    None
}

/// Pull `scenarioname` even when the closing quote is missing (`deutz.info`).
fn scenario_name_token(text: &str) -> String {
    for raw in text.lines() {
        let Some((key, rhs)) = raw.split_once('=') else {
            continue;
        };
        if key.trim() != "scenarioname" {
            continue;
        }
        let rhs = rhs.trim();
        let rhs = rhs.strip_prefix('"').unwrap_or(rhs);
        let end = rhs.find('"').unwrap_or(rhs.len());
        return rhs[..end].trim().trim_end_matches(',').trim().to_string();
    }
    String::new()
}

fn resolve_display_name(
    scenario_name: &str,
    stem: &str,
    ucs_lookup: Option<&dyn Fn(u32) -> Option<String>>,
) -> String {
    if let Some(id) = parse_loc_id(scenario_name) {
        if let Some(lookup) = ucs_lookup
            && let Some(text) = lookup(id)
        {
            let cleaned = clean_display_name(&text);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
        return fallback_name(stem);
    }
    let cleaned = clean_display_name(scenario_name);
    if !cleaned.is_empty() {
        return cleaned;
    }
    fallback_name(stem)
}

fn fallback_name(stem: &str) -> String {
    let cleaned = clean_display_name(stem);
    if cleaned.is_empty() {
        stem.to_string()
    } else {
        cleaned
    }
}

fn parse_loc_id(raw: &str) -> Option<u32> {
    let token = raw.trim().trim_matches('"').trim().trim_end_matches(',');
    let num = token.strip_prefix('$')?.trim();
    if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    num.parse().ok().filter(|id| *id != 0)
}

/// Turn a scenario key or file slug into a lobby label.
///
/// Size decorations (`(2)`, `(6 - 8)`, `(6–8)`, `8p_`, `2-4_`) are dropped because
/// `max_players` is stored separately. Underscores become spaces. A slug with no
/// capital letters is title-cased; an already-localized string keeps its casing.
fn clean_display_name(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() || parse_loc_id(trimmed).is_some() {
        return String::new();
    }
    let stripped = strip_size_prefix(trimmed);
    let spaced = stripped.replace('_', " ");
    let collapsed = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return String::new();
    }
    if collapsed.chars().any(|c| c.is_uppercase()) {
        collapsed
    } else {
        title_case(&collapsed)
    }
}

fn strip_size_prefix(input: &str) -> &str {
    let mut rest = input.trim();
    if let Some(after) = strip_paren_range(rest) {
        rest = after.trim().trim_start_matches(['_', '-', ' ']);
    }
    if let Some(after) = strip_np_prefix(rest) {
        return after.trim().trim_start_matches(['_', '-', ' ']);
    }
    if let Some(after) = strip_digit_range_prefix(rest) {
        return after.trim().trim_start_matches(['_', '-', ' ']);
    }
    rest
}

fn strip_paren_range(input: &str) -> Option<&str> {
    let body = input.strip_prefix('(')?;
    let end = body.find(')')?;
    if !is_player_range_token(&body[..end]) {
        return None;
    }
    Some(&body[end + 1..])
}

fn is_player_range_token(token: &str) -> bool {
    let token = token.trim();
    if token.is_empty() {
        return false;
    }
    let mut parts = token.split(['-', '–', '—']);
    let Some(first) = parts.next() else {
        return false;
    };
    if !is_player_number(first.trim()) {
        return false;
    }
    if let Some(second) = parts.next()
        && (!is_player_number(second.trim()) || parts.next().is_some())
    {
        return false;
    }
    true
}

fn is_player_number(token: &str) -> bool {
    let token = token.trim().trim_end_matches(['p', 'P']);
    !token.is_empty() && token.chars().all(|c| c.is_ascii_digit())
}

fn strip_np_prefix(input: &str) -> Option<&str> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i >= bytes.len() {
        return None;
    }
    if bytes[i] != b'p' && bytes[i] != b'P' {
        return None;
    }
    let rest = &input[i + 1..];
    if rest.starts_with(['_', '-', ' ']) || rest.is_empty() {
        Some(rest)
    } else {
        None
    }
}

fn strip_digit_range_prefix(input: &str) -> Option<&str> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i >= bytes.len() {
        return None;
    }
    if bytes[i] != b'-' && bytes[i] != b'_' {
        return None;
    }
    let mut j = i + 1;
    let digits_at = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == digits_at {
        return None;
    }
    if j < bytes.len() && (bytes[j] == b'p' || bytes[j] == b'P') {
        j += 1;
    }
    let rest = input.get(j..)?;
    if rest.starts_with(['_', '-', ' ']) {
        Some(rest)
    } else {
        None
    }
}

fn title_case(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut out: String = first.to_uppercase().collect();
                    out.push_str(&chars.as_str().to_lowercase());
                    out
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn catalog_ord(a: &MapCatalogEntry, b: &MapCatalogEntry) -> std::cmp::Ordering {
    a.max_players
        .cmp(&b.max_players)
        .then_with(|| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        })
        .then_with(|| a.scenario_path.cmp(&b.scenario_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(path: &str, display_name: &str, max_players: u32) -> MapCatalogEntry {
        MapCatalogEntry {
            scenario_path: path.to_string(),
            display_name: display_name.to_string(),
            max_players,
            is_winter: false,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 1,
            mun_count: 1,
            minimap_path: None,
        }
    }

    #[test]
    fn display_name_cleanup_and_sort_order() {
        let lookup = |id: u32| -> Option<String> {
            match id {
                11051242 => Some("(2) Langreskaya".into()),
                11054227 => Some("(6 - 8) Lazur Factory".into()),
                11164226 => Some("(1) Deutz".into()),
                _ => None,
            }
        };

        assert_eq!(
            resolve_display_name("$11051242", "langres", Some(&lookup)),
            "Langreskaya"
        );
        assert_eq!(
            resolve_display_name("$11054227", "anotherstalingrad", Some(&lookup)),
            "Lazur Factory"
        );
        // deutz.info is missing the closing quote: `scenarioname = "$11164226,`
        let broken = "HeaderInfo = {\n\tscenarioname = \"$11164226,\n\tmaxplayers = 2,\n}\n";
        assert_eq!(scenario_name_token(broken), "$11164226");
        assert_eq!(
            resolve_display_name(&scenario_name_token(broken), "deutz", Some(&lookup)),
            "Deutz"
        );
        assert_eq!(
            resolve_display_name("$11059999", "deutz", Some(&lookup)),
            "Deutz"
        );
        assert_eq!(resolve_display_name("", "deutz", None), "Deutz");

        assert_eq!(clean_display_name("8p_tundra"), "Tundra");
        assert_eq!(clean_display_name("4p_another_city"), "Another City");
        assert_eq!(clean_display_name("4p_Pump_Station"), "Pump Station");
        assert_eq!(
            clean_display_name("German_Industry_Test_Map"),
            "German Industry Test Map"
        );
        assert_eq!(
            clean_display_name("(6-8) Whiteball Express"),
            "Whiteball Express"
        );
        assert_eq!(clean_display_name("(6 – 8) Brody"), "Brody");
        assert_eq!(clean_display_name("2-4_langres_winter"), "Langres Winter");
        assert_eq!(clean_display_name("6_8_brody"), "Brody");
        assert_eq!(clean_display_name("Amilly Fields"), "Amilly Fields");
        assert_eq!(
            clean_display_name("Ploiesti Outskirts"),
            "Ploiesti Outskirts"
        );

        assert_eq!(clamp_player_slots(2), 2);
        assert_eq!(clamp_player_slots(8), 8);
        assert_eq!(clamp_player_slots(6), 6);
        assert_eq!(clamp_player_slots(3), 4);
        assert_eq!(clamp_player_slots(5), 6);
        assert_eq!(clamp_player_slots(7), 8);
        assert_eq!(clamp_player_slots(0), 2);
        assert_eq!(clamp_player_slots(9), 8);

        assert!(winter_climate(
            true,
            "data/scenarios/mp/x/faymonville.sgb",
            "Faymonville Approach",
            ""
        ));
        assert!(winter_climate(
            false,
            "data/scenarios/mp/2-4_langres_winter/2-4_langres_winter.sgb",
            "Langreskaya",
            "$1"
        ));
        assert!(winter_climate(
            false,
            "data/scenarios/mp/crossroads_winter/crossroadswx.sgb",
            "Crossroads",
            "crossroadswx"
        ));
        assert!(winter_climate(
            false,
            "data/scenarios/mp/6p_rzhev_frontline/6p_rzhev_frontline.sgb",
            "Rzhev Winter",
            "$11050392"
        ));
        assert!(!winter_climate(
            false,
            "data/scenarios/mp/2p_faymonville_approach/2p_faymonville_approach.sgb",
            "Faymonville Approach",
            "$2"
        ));

        let mut rows = [
            named("data/scenarios/mp/8p_tundra/8p_tundra.sgb", "Tundra", 8),
            named(
                "data/scenarios/mp/(2-4)_langres/langres.sgb",
                "Langreskaya",
                2,
            ),
            named(
                "data/scenarios/mp/2p_angoville_farms/2p_angoville_farms.sgb",
                "Angoville",
                2,
            ),
            named(
                "data/scenarios/mp/8p_stalingrad/anotherstalingrad.sgb",
                "Lazur Factory",
                8,
            ),
            named("data/scenarios/mp/4p_semois/4p_semois.sgb", "Semoskiy", 4),
            named("data/scenarios/mp/2p_bayeux/2p_bayeux.sgb", "Bayeux", 2),
        ];
        rows.sort_by(catalog_ord);
        let order: Vec<_> = rows.iter().map(|row| row.display_name.as_str()).collect();
        assert_eq!(
            order,
            vec![
                "Angoville",
                "Bayeux",
                "Langreskaya",
                "Semoskiy",
                "Lazur Factory",
                "Tundra"
            ]
        );
        assert!(
            rows.windows(2)
                .all(|pair| { catalog_ord(&pair[0], &pair[1]) != std::cmp::Ordering::Greater })
        );
    }

    #[test]
    fn scans_installed_roster_when_present() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let ucs = load_english_ucs(&dir);
        let lookup = |id: u32| ucs.get(&id).cloned();
        let rows = scan_all_mp_maps(&vfs, Some(&lookup));

        // 156 `.sgb` files under mp, minus 5 with no `.info` and 2 test layouts.
        // The 156th is `4p_alliance of defiance/aod.sgb` (a space in the folder).
        assert_eq!(rows.len(), 149, "playable official mp scenarios");
        assert!(
            rows.windows(2)
                .all(|pair| { catalog_ord(&pair[0], &pair[1]) != std::cmp::Ordering::Greater })
        );
        assert!(
            rows.iter()
                .all(|row| matches!(row.max_players, 2 | 4 | 6 | 8))
        );
        assert_eq!(rows.iter().filter(|row| row.lobby_visible).count(), 124);

        let skipped = [
            "specialtest",
            "bacon_mirage",
            "outsourcing_winter.sgb",
            "8p_port_of_hamburg_2.sgb",
            "_temp.sgb",
        ];
        assert!(rows.iter().all(|row| {
            skipped
                .iter()
                .all(|needle| !row.scenario_path.contains(needle))
        }));

        let langres = rows
            .iter()
            .find(|row| row.scenario_path.ends_with("/(2-4)_langres/langres.sgb"))
            .expect("langres");
        assert_eq!(langres.display_name, "Langreskaya");
        assert_eq!(langres.max_players, 2);
        assert!(!langres.is_winter);
        assert!(langres.lobby_visible);
        assert_eq!(langres.vp_count, 3);
        assert_eq!(langres.fuel_count, 2);
        assert_eq!(langres.mun_count, 2);
        assert_eq!(
            langres.minimap_path.as_deref(),
            Some("data/scenarios/mp/(2-4)_langres/langres_mm_high.tga")
        );

        let tundra = rows
            .iter()
            .find(|row| row.scenario_path.ends_with("/8p_tundra/8p_tundra.sgb"))
            .expect("tundra");
        assert_eq!(tundra.display_name, "Tundra");
        assert_eq!(tundra.max_players, 8);
        assert!(!tundra.is_winter);
        assert!(tundra.lobby_visible);
        assert_eq!(tundra.vp_count, 3);
        assert_eq!(
            tundra.minimap_path.as_deref(),
            Some("data/scenarios/mp/8p_tundra/8p_tundra_mm.tga")
        );

        let winter = rows
            .iter()
            .find(|row| {
                row.scenario_path
                    .ends_with("/2-4_langres_winter/2-4_langres_winter.sgb")
            })
            .expect("langres winter");
        assert!(winter.is_winter);
        assert!(winter.display_name.contains("Langreskaya"));

        let rzhev = rows
            .iter()
            .find(|row| {
                row.scenario_path
                    .ends_with("/6p_rzhev_frontline/6p_rzhev_frontline.sgb")
            })
            .expect("rzhev");
        assert!(rzhev.is_winter, "name was {}", rzhev.display_name);
        assert!(rzhev.display_name.contains("Rzhev"));

        let fay = rows
            .iter()
            .find(|row| row.scenario_path.ends_with("2p_faymonville_approach.sgb"))
            .expect("faymonville");
        assert!(!fay.is_winter);
        assert_eq!(fay.max_players, 2);

        let stalingrad = rows
            .iter()
            .find(|row| {
                row.scenario_path
                    .ends_with("/8p_stalingrad/anotherstalingrad.sgb")
            })
            .expect("stalingrad");
        assert_eq!(stalingrad.display_name, "Lazur Factory");
        assert_eq!(stalingrad.max_players, 8);
        assert!(stalingrad.is_winter);

        let deutz = rows
            .iter()
            .find(|row| row.scenario_path.ends_with("/2p_deutz/deutz.sgb"))
            .expect("deutz");
        assert_eq!(deutz.display_name, "Deutz");

        let aod = rows
            .iter()
            .find(|row| {
                row.scenario_path
                    .ends_with("/4p_alliance of defiance/aod.sgb")
            })
            .expect("alliance of defiance");
        assert_eq!(aod.display_name, "Alliance of Defiance");
        assert_eq!(aod.max_players, 4);
        assert!(aod.lobby_visible);
        assert!(!aod.is_winter);
        assert_eq!(
            aod.minimap_path.as_deref(),
            Some("data/scenarios/mp/4p_alliance of defiance/aod_mm.tga")
        );
    }

    #[test]
    fn official_filter_drops_community_ai_battle_and_test_layouts() {
        for path in [
            "data/scenarios/mp/8p_city_17_spring_frontline_primary/8p_coh2_city_17_spring_frontline.sgb",
            "data/scenarios/mp/8p_redball_express/8p_redball_express.sgb",
            "data/scenarios/mp/(2)_resistence_dlc_1_test/2p_coh2_resistance.sgb",
            "data/scenarios/mp/2p_sturzdorf/2p_sturzdorf.sgb",
            "data/scenarios/mp/4p_alliance of defiance/aod.sgb",
        ] {
            assert!(is_official_scenario_path(path), "{path}");
        }
        for path in [
            "data/scenarios/mp/community/deathmatch/deathmatch.sgb",
            "data/scenarios/mp/community/testrangemap/testrangemap.sgb",
            "data/scenarios/mp/community/8p_redball_express_remake_final/8p_redball_express_remake_final.sgb",
            "data/scenarios/mp/4p_road_to_kharkov/4p_road_to_kharkov_ai_battle.sgb",
            "data/scenarios/mp/2p_don_river/donriveraibattle.sgb",
            "data/scenarios/mp/german_industry_test_map/german_industry_test_map.sgb",
            "data/scenarios/mp/4p_hurtgen_forest/4p_hurtgen_forest_tree_test.sgb",
            "data/scenarios/mp/6_mud_road_331/6p_mudroad311_ro.sgb",
            "data/scenarios/mp/specialtest/specialtest.sgb",
            "data/scenarios/tow/scenarios/brody/brody.sgb",
        ] {
            assert!(!is_official_scenario_path(path), "{path}");
        }
        let archipelagos = named(
            "data/scenarios/mp/community/deathmatch/deathmatch.sgb",
            "(1v1 1v1 1v1 1v1) Archipelagos",
            8,
        );
        assert!(!archipelagos.is_official());
    }

    /// The official 1v1-4v4 rotation JD asked for is all there, sorted 2p, 4p, 6p, 8p
    /// then by name, with the community / AI-battle / test layouts gone.
    #[test]
    fn installed_official_rotation_has_the_3v3_and_4v4_maps() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let ucs = load_english_ucs(&dir);
        let lookup = |id: u32| ucs.get(&id).cloned();
        let all = scan_all_mp_maps(&vfs, Some(&lookup));
        let rows = scan_official_mp_maps(&vfs, Some(&lookup));
        assert!(rows.iter().all(MapCatalogEntry::is_official));
        assert_eq!(
            all.iter().filter(|r| r.is_official()).count(),
            rows.len(),
            "official is a filter over all"
        );
        assert_eq!(
            rows.len(),
            144,
            "149 playable mp layouts minus 5 tooling copies"
        );
        assert!(
            rows.windows(2)
                .all(|pair| catalog_ord(&pair[0], &pair[1]) != std::cmp::Ordering::Greater)
        );
        let by_size = |n: u32| rows.iter().filter(|r| r.max_players == n).count();
        assert_eq!(
            (by_size(2), by_size(4), by_size(6), by_size(8)),
            (37, 56, 21, 30),
            "1v1 / 2v2 / 3v3 / 4v4 counts"
        );

        let sizes_of = |name: &str| -> std::collections::BTreeSet<u32> {
            rows.iter()
                .filter(|r| r.display_name.eq_ignore_ascii_case(name))
                .map(|r| r.max_players)
                .collect()
        };
        for (name, players) in [
            ("Red Ball Express", 8),
            ("Whiteball Express", 8),
            ("Nordwind", 8),
            ("City 17", 8),
            ("Steppes", 8),
            ("Road to Arnhem", 8),
            ("Lienne Forest", 8),
            ("Hill 331", 8),
            ("Road to Kharkov", 2),
            ("Road to Ligneuville", 4),
            ("Langreskaya", 2),
            ("Faymonville Approach", 2),
            ("Kholodny Ferma", 2),
            ("Minsk Pocket", 2),
            ("Angoville", 2),
            ("Vilshanka", 2),
            ("Sturzdorf", 2),
            ("Semoskiy", 4),
            ("Crossing in the Woods", 4),
            ("Ettelbruck Station", 4),
        ] {
            let sizes = sizes_of(name);
            assert!(sizes.contains(&players), "{name}: {sizes:?}");
        }
        for name in [
            "Port of Hamburg",
            "General Mud",
            "Road to Kharkov",
            "Ettelbruck Station",
            "Crossing in the Woods",
        ] {
            let sizes = sizes_of(name);
            assert!(sizes.len() >= 2, "{name} ships in several sizes: {sizes:?}");
        }
        assert!(rows.iter().all(|r| !r.display_name.contains("Archipelagos")
            && !r.scenario_path.contains("/community/")
            && !r.scenario_path.contains("ai_battle")
            && !r.display_name.contains("Test")));
    }

    #[test]
    fn automatch_lineup_is_a_curated_subset_with_all_four_brackets() {
        let counts: Vec<usize> = AutomatchBracket::ALL
            .iter()
            .map(|b| automatch_lineup(*b).len())
            .collect();
        assert_eq!(counts, vec![14, 15, 16, 13], "1v1/2v2/3v3/4v4 pool sizes");
        assert_eq!(RETAIL_AUTOMATCH_LINEUP.len(), 44);
        assert!(RETAIL_AUTOMATCH_LINEUP.iter().all(|(_, mask)| *mask != 0));
        let stems: std::collections::BTreeSet<&str> =
            RETAIL_AUTOMATCH_LINEUP.iter().map(|(n, _)| *n).collect();
        assert_eq!(stems.len(), RETAIL_AUTOMATCH_LINEUP.len(), "no stem twice");

        let langres = named(
            "data/scenarios/mp/(2-4)_langres/langres.sgb",
            "Langreskaya",
            2,
        );
        assert!(langres.is_automatch());
        assert_eq!(
            automatch_brackets(&langres.scenario_path),
            vec![AutomatchBracket::OneVOne]
        );
        let ettel = "data/scenarios/mp/6p_ettelbruck_station/6p_ettelbruck_station.sgb";
        assert_eq!(
            automatch_brackets(ettel),
            vec![AutomatchBracket::TwoVTwo, AutomatchBracket::ThreeVThree]
        );
        let city17 = "data/scenarios/mp/8p_city_17_spring_frontline_primary/8p_coh2_city_17_spring_frontline.sgb";
        assert!(is_automatch_scenario_path(city17));
        assert!(automatch_brackets(city17).contains(&AutomatchBracket::FourVFour));
        assert!(is_automatch_scenario_path("4P_Road_to_Kharkov"));

        // The later ladder maps: Red Ball and Whiteball Express are 4v4 queue maps.
        let four = automatch_lineup(AutomatchBracket::FourVFour);
        for stem in [
            "8p_redball_express",
            "8p_whiteball_express",
            "8p_nordwind",
            "8p_general_mud",
            "8p_port_of_hamburg",
            "8p_hill_400",
            "8p_coh2_city_17_winter_battlefield",
        ] {
            assert!(four.contains(&stem), "{stem} in 4v4");
        }
        assert_eq!(
            automatch_brackets("data/scenarios/mp/8p_redball_express/8p_redball_express.sgb"),
            vec![AutomatchBracket::FourVFour]
        );
        assert_eq!(
            automatch_brackets("data/scenarios/mp/8p_whiteball_express/8p_whiteball_express.sgb"),
            vec![AutomatchBracket::FourVFour]
        );
        assert!(automatch_brackets(
            "data/scenarios/mp/8p_city_17_winter_battlefield_primary/8p_coh2_city_17_winter_battlefield.sgb"
        )
        .contains(&AutomatchBracket::ThreeVThree));
        assert!(automatch_lineup(AutomatchBracket::TwoVTwo).contains(&"aod"));
        assert!(automatch_lineup(AutomatchBracket::TwoVTwo).contains(&"4p_einhoven_country"));
        for stem in ["2p_arnhem_checkpoint", "vilshanka", "nexus"] {
            assert!(
                automatch_lineup(AutomatchBracket::OneVOne).contains(&stem),
                "{stem}"
            );
        }
        assert!(is_automatch_scenario_path(
            "data/scenarios/mp/4p_alliance of defiance/aod.sgb"
        ));

        for path in [
            // Official, but custom-lobby or versus-AI only.
            "data/scenarios/mp/6p_hill_331/6p_hill_331.sgb",
            "data/scenarios/mp/2p_sturzdorf/2p_sturzdorf.sgb",
            "data/scenarios/mp/8p_tundra/8p_tundra.sgb",
            // Tooling copies of lineup maps never count.
            "data/scenarios/mp/4p_road_to_kharkov/4p_road_to_kharkov_ai_battle.sgb",
            "data/scenarios/mp/community/4p_semois/4p_semois.sgb",
            "data/scenarios/mp/community/8p_redball_express/8p_redball_express.sgb",
        ] {
            assert!(!is_automatch_scenario_path(path), "{path}");
        }
        assert_eq!(
            AutomatchBracket::from_match_type_id(3),
            Some(AutomatchBracket::ThreeVThree)
        );
        assert_eq!(AutomatchBracket::from_match_type_id(0), None);
        assert_eq!(AutomatchBracket::FourVFour.label(), "4v4");
    }

    /// The retail 2015 `data/game/automatchmaps.lua` in JD's live install is part of the
    /// baked pool (every row, every bracket), and every pool stem resolves to exactly one
    /// installed official scenario in `MPScenarios.sga`.
    #[test]
    fn installed_automatch_lua_matches_the_baked_lineup() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let Ok(bytes) = vfs.read("data/game/automatchmaps.lua") else {
            return;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut live: std::collections::BTreeMap<String, u8> = Default::default();
        let mut rows = 0;
        for block in text.split('{').skip(1) {
            let field = |key: &str| -> Option<String> {
                let at = block.find(key)?;
                let rest = block[at + key.len()..].trim_start().strip_prefix('=')?;
                let end = rest.find(',').unwrap_or(rest.len());
                Some(rest[..end].trim().trim_matches('"').to_string())
            };
            let (Some(mt), Some(name)) = (field("matchTypeID"), field("name")) else {
                continue;
            };
            rows += 1;
            let Some(bracket) = mt
                .parse()
                .ok()
                .and_then(AutomatchBracket::from_match_type_id)
            else {
                continue;
            };
            *live.entry(name.to_ascii_lowercase()).or_default() |=
                1u8 << (bracket.match_type_id() - 1);
        }
        assert_eq!(rows, 254, "automatchmaps.lua rows");
        assert_eq!(live.len(), 28, "the 2015 file's ranked maps");
        let baked: std::collections::BTreeMap<String, u8> = RETAIL_AUTOMATCH_LINEUP
            .iter()
            .map(|(n, m)| (n.to_string(), *m))
            .collect();
        for (stem, mask) in &live {
            let have = baked.get(stem).copied().unwrap_or(0);
            assert_eq!(have & mask, *mask, "{stem}: lua brackets kept in the pool");
        }

        let official = scan_official_mp_maps(&vfs, None);
        let automatch: Vec<_> = official.iter().filter(|r| r.is_automatch()).collect();
        for (stem, _) in RETAIL_AUTOMATCH_LINEUP {
            let n = automatch
                .iter()
                .filter(|r| scenario_stem(&r.scenario_path) == *stem)
                .count();
            assert_eq!(n, 1, "{stem} is installed in MPScenarios.sga exactly once");
        }
        assert_eq!(
            automatch.len(),
            RETAIL_AUTOMATCH_LINEUP.len(),
            "every pool map is installed once"
        );
        assert!(automatch.len() < official.len());
        for bracket in AutomatchBracket::ALL {
            let n = automatch
                .iter()
                .filter(|r| automatch_brackets(&r.scenario_path).contains(&bracket))
                .count();
            assert_eq!(n, automatch_lineup(bracket).len(), "{}", bracket.label());
        }
        let has = |suffix: &str| automatch.iter().any(|r| r.scenario_path.ends_with(suffix));
        assert!(has("/(2-4)_langres/langres.sgb"));
        assert!(has("/2p_faymonville_approach/2p_faymonville_approach.sgb"));
        assert!(has("/8p_stalingrad/anotherstalingrad.sgb"));
        assert!(has("/8p_redball_express/8p_redball_express.sgb"));
        assert!(has("/8p_whiteball_express/8p_whiteball_express.sgb"));
        let four_v_four: Vec<&str> = automatch
            .iter()
            .filter(|r| automatch_brackets(&r.scenario_path).contains(&AutomatchBracket::FourVFour))
            .map(|r| r.display_name.as_str())
            .collect();
        assert_eq!(four_v_four.len(), 13, "{four_v_four:?}");
        // Without the UCS table the names come from the file stems.
        assert!(four_v_four.contains(&"Redball Express"), "{four_v_four:?}");
        assert!(
            four_v_four.contains(&"Whiteball Express"),
            "{four_v_four:?}"
        );
    }

    fn load_english_ucs(root: &std::path::Path) -> std::collections::HashMap<u32, String> {
        let path = root
            .join("CoH2")
            .join("Locale")
            .join("English")
            .join("RelicCoH2.English.ucs");
        let Ok(bytes) = std::fs::read(&path) else {
            return std::collections::HashMap::new();
        };
        let start = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
            2
        } else {
            0
        };
        let mut units = Vec::with_capacity((bytes.len() - start) / 2);
        for chunk in bytes[start..].as_chunks::<2>().0 {
            units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        let text = String::from_utf16_lossy(&units);
        let mut entries = std::collections::HashMap::new();
        for line in text.lines() {
            let Some((id_str, value)) = line.split_once('\t') else {
                continue;
            };
            if let Ok(id) = id_str.trim().parse::<u32>()
                && id != 0
            {
                entries.insert(id, value.trim_end_matches('\r').to_string());
            }
        }
        entries
    }
}
