//! Scenario scripts: a TOML or JSON file of rules, each "when this happens, do that".
//!
//! A script is data. It names triggers and actions from the two closed lists below
//! ([`ScenarioTrigger`], [`ScenarioAction`]) and can do nothing else: no code, no expressions,
//! no file or network access. `poz2_sim::scenario_script` runs it in lockstep.
//!
//! A mod pack carries its scripts in its [`SCENARIO_DIR`] folder. Both the pack's content
//! hash (`mod_manifest`) and each script's own hash ([`ScenarioFile::sha256`]) cover them.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, de};

use crate::mod_manifest::check_mod_id;
use crate::{ModManifestError, ModOverrideFile};

/// Script format this build reads. A script states it as `format = 1`.
pub const SCENARIO_FORMAT: u32 = 1;
/// Folder of a mod pack that holds its scripts.
pub const SCENARIO_DIR: &str = "scenarios";

const HASH_TAG: &[u8] = b"poz2-scenario-v1";
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_RULES: usize = 256;
const MAX_ACTIONS: usize = 32;
const MAX_TEXT_CHARS: usize = 200;
const MAX_FIRES: u32 = 10_000;
const MAX_PLAYERS: u8 = 8;
const MAX_GRANT: f32 = 100_000.0;
/// No map is anywhere near this wide; the match checks the real edges.
const MAX_COORDINATE_M: f32 = 10_000.0;

/// One script, as written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioManifest {
    /// Always [`SCENARIO_FORMAT`].
    pub format: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Maps the script is for, by file name (`4p_my_map`). Empty: any map.
    #[serde(default)]
    pub maps: Vec<String>,
    /// Players the match must have, both teams together. `None`: any number.
    #[serde(default)]
    pub players: Option<u32>,
    /// In the order they act when several are due on one tick.
    pub rules: Vec<ScenarioRule>,
}

/// When `when` happens, do everything in `then`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioRule {
    pub id: String,
    pub when: ScenarioTrigger,
    pub then: Vec<ScenarioAction>,
}

/// Every trigger but [`Self::OnInterval`] fires once in a match. Teams are 0 and 1, and a
/// second of play is 8 ticks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScenarioTrigger {
    OnTick {
        tick: u64,
    },
    /// On every tick divisible by `every_ticks`, `max_fires` times at most.
    OnInterval {
        every_ticks: u64,
        max_fires: u32,
    },
    /// `team` takes the point from the other side or from nobody.
    OnSectorCaptured {
        sector: SectorRef,
        team: u8,
    },
    /// `team` has lost `min_count` squads since the match began.
    OnSquadKilled {
        team: u8,
        min_count: u32,
    },
    /// `team` has fewer than `threshold` victory points left.
    OnVpBelow {
        team: u8,
        threshold: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScenarioAction {
    /// A squad for `player` (0 is the first), free of charge but within the population cap,
    /// on the open ground nearest to `x`, `z` (metres from the middle of the map).
    SpawnSquad {
        player: u8,
        blueprint: String,
        x: f32,
        z: f32,
    },
    GrantResources {
        player: u8,
        #[serde(default)]
        mp: f32,
        #[serde(default)]
        mun: f32,
        #[serde(default)]
        fuel: f32,
    },
    ShowBanner {
        text: String,
    },
    /// Add objective `id` to the list, or change the one that is there.
    SetObjective {
        id: String,
        text: String,
        #[serde(default)]
        completed: bool,
    },
    DeclareVictory {
        team: u8,
    },
}

/// The capture point a trigger watches: `"vp"` for any victory point, `"vp2"` for the second
/// one of the map, or a territory sector's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectorRef {
    AnyVp,
    /// From 1, in the map's own order.
    Vp(u8),
    Sector(u8),
}

impl SectorRef {
    fn parse(text: &str) -> Result<Self, String> {
        let number = |digits: &str| digits.parse::<u8>().ok().filter(|_| !digits.starts_with('+'));
        let found = match text.strip_prefix("vp") {
            Some("") => Some(Self::AnyVp),
            Some(digits) => number(digits).filter(|n| *n > 0).map(Self::Vp),
            None => number(text).map(Self::Sector),
        };
        found.ok_or_else(|| {
            format!("'{text}' is not a sector: use \"vp\", \"vp1\", \"vp2\"... or a sector number")
        })
    }
}

impl fmt::Display for SectorRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AnyVp => f.write_str("vp"),
            Self::Vp(n) => write!(f, "vp{n}"),
            Self::Sector(n) => write!(f, "{n}"),
        }
    }
}

impl Serialize for SectorRef {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SectorRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl de::Visitor<'_> for Visitor {
            type Value = SectorRef;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("\"vp\", \"vp1\", \"vp2\"... or a sector number")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<SectorRef, E> {
                SectorRef::parse(v).map_err(E::custom)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<SectorRef, E> {
                SectorRef::parse(&v.to_string()).map_err(E::custom)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<SectorRef, E> {
                SectorRef::parse(&v.to_string()).map_err(E::custom)
            }
        }
        // A world snapshot does not say what type comes next, so it is asked for the string.
        if deserializer.is_human_readable() {
            deserializer.deserialize_any(Visitor)
        } else {
            deserializer.deserialize_str(Visitor)
        }
    }
}

impl ScenarioManifest {
    /// Check everything that needs neither the game's stats nor a map. The error is the field
    /// and what is wrong with it.
    pub fn validate(&self) -> Result<(), (String, String)> {
        let bad = |field: &str, message: String| Err((field.to_string(), message));
        if self.format != SCENARIO_FORMAT {
            let message = format!("this build reads scenario format {SCENARIO_FORMAT}, the file says {}", self.format);
            return bad("format", message);
        }
        check_mod_id(&self.id).map_err(|m| ("id".to_string(), m))?;
        check_text(&self.name).map_err(|m| ("name".to_string(), m))?;
        if self.maps.iter().any(|map| map.trim().is_empty()) {
            return bad("maps", "has an empty name".into());
        }
        if self.players.is_some_and(|n| !(2..=u32::from(MAX_PLAYERS)).contains(&n)) {
            return bad("players", format!("must be 2 to {MAX_PLAYERS}"));
        }
        if !(1..=MAX_RULES).contains(&self.rules.len()) {
            return bad("rules", format!("needs 1 to {MAX_RULES} rules, has {}", self.rules.len()));
        }
        let mut ids = BTreeSet::new();
        for (i, rule) in self.rules.iter().enumerate() {
            let at = format!("rules[{i}]");
            check_mod_id(&rule.id).map_err(|m| (format!("{at}.id"), m))?;
            let at = format!("{at} '{}'", rule.id);
            if !ids.insert(rule.id.as_str()) {
                return bad(&format!("{at}.id"), "another rule has this id".into());
            }
            rule.when.validate().map_err(|(field, m)| (format!("{at}.when.{field}"), m))?;
            if !(1..=MAX_ACTIONS).contains(&rule.then.len()) {
                return bad(&format!("{at}.then"), format!("needs 1 to {MAX_ACTIONS} actions, has {}", rule.then.len()));
            }
            for (k, action) in rule.then.iter().enumerate() {
                action.validate().map_err(|(field, m)| (format!("{at}.then[{k}].{field}"), m))?;
                if let Some(players) = self.players
                    && let Some(player) = action.player()
                    && u32::from(player) >= players
                {
                    let message = format!("{player} is not in a match of {players}: players count from 0");
                    return bad(&format!("{at}.then[{k}].player"), message);
                }
            }
        }
        Ok(())
    }

    /// Whether the script is for a match of `players` players on `map` (a path or a name).
    pub fn fits(&self, map: &str, players: usize) -> Result<(), String> {
        let stem = map_stem(map);
        if !self.maps.is_empty() && !self.maps.iter().any(|m| map_stem(m) == stem) {
            return Err(format!("it is for the map {}, not {stem}", self.maps.join(" or ")));
        }
        match self.players {
            Some(want) if want as usize != players => Err(format!("it is for {want} players, not {players}")),
            _ => Ok(()),
        }
    }
}

/// `4p_my_map` from `data/scenarios/mp/community/4P_My_Map.sgb`.
fn map_stem(map: &str) -> String {
    let path = crate::normalize_vfs_path(map.trim());
    let name = path.rsplit('/').next().unwrap_or_default();
    name.strip_suffix(".sgb").unwrap_or(name).to_string()
}

fn check_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("must not be empty".into());
    }
    if text.chars().any(char::is_control) {
        return Err("must be one line".into());
    }
    let chars = text.chars().count();
    if chars > MAX_TEXT_CHARS {
        return Err(format!("has {chars} characters; the limit is {MAX_TEXT_CHARS}"));
    }
    Ok(())
}

fn check_team(team: u8) -> Result<(), String> {
    if team <= 1 { Ok(()) } else { Err(format!("{team} is not a team: use 0 or 1")) }
}

impl ScenarioTrigger {
    fn validate(&self) -> Result<(), (String, String)> {
        let at = |field: &str| {
            let field = field.to_string();
            move |message: String| (field, message)
        };
        let positive = |field: &str, ok: bool| {
            if ok { Ok(()) } else { Err(at(field)("must be 1 or more".into())) }
        };
        match self {
            Self::OnTick { tick } => positive("on_tick.tick", *tick > 0),
            Self::OnInterval { every_ticks, max_fires } => {
                positive("on_interval.every_ticks", *every_ticks > 0)?;
                if (1..=MAX_FIRES).contains(max_fires) {
                    return Ok(());
                }
                Err(at("on_interval.max_fires")(format!("must be 1 to {MAX_FIRES}")))
            }
            Self::OnSectorCaptured { team, .. } => check_team(*team).map_err(at("on_sector_captured.team")),
            Self::OnSquadKilled { team, min_count } => {
                check_team(*team).map_err(at("on_squad_killed.team"))?;
                positive("on_squad_killed.min_count", *min_count > 0)
            }
            Self::OnVpBelow { team, threshold } => {
                check_team(*team).map_err(at("on_vp_below.team"))?;
                positive("on_vp_below.threshold", *threshold > 0)
            }
        }
    }
}

impl ScenarioAction {
    /// The player the action is for, when it is for one.
    pub fn player(&self) -> Option<u8> {
        match self {
            Self::SpawnSquad { player, .. } | Self::GrantResources { player, .. } => Some(*player),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), (String, String)> {
        let at = |field: &str| {
            let field = field.to_string();
            move |message: String| (field, message)
        };
        let check_player = |field: &str, player: u8| {
            if player < MAX_PLAYERS {
                return Ok(());
            }
            Err(at(field)(format!("{player} is not a player: use 0 to {}", MAX_PLAYERS - 1)))
        };
        match self {
            Self::SpawnSquad { player, blueprint, x, z } => {
                check_player("spawn_squad.player", *player)?;
                if blueprint.trim().is_empty() {
                    return Err(at("spawn_squad.blueprint")("must not be empty".into()));
                }
                for (field, v) in [("spawn_squad.x", *x), ("spawn_squad.z", *z)] {
                    // A NaN is in no range, so it is refused as well.
                    if !(-MAX_COORDINATE_M..=MAX_COORDINATE_M).contains(&v) {
                        return Err(at(field)(format!("{v} is not on any map")));
                    }
                }
                Ok(())
            }
            Self::GrantResources { player, mp, mun, fuel } => {
                check_player("grant_resources.player", *player)?;
                for (field, v) in [("mp", *mp), ("mun", *mun), ("fuel", *fuel)] {
                    if !(0.0..=MAX_GRANT).contains(&v) {
                        let message = format!("{v} is out of range (0 to {MAX_GRANT})");
                        return Err(at(&format!("grant_resources.{field}"))(message));
                    }
                }
                if *mp + *mun + *fuel == 0.0 {
                    return Err(at("grant_resources")("grants nothing: set mp, mun or fuel".into()));
                }
                Ok(())
            }
            Self::ShowBanner { text } => check_text(text).map_err(at("show_banner.text")),
            Self::SetObjective { id, text, .. } => {
                check_mod_id(id).map_err(at("set_objective.id"))?;
                check_text(text).map_err(at("set_objective.text"))
            }
            Self::DeclareVictory { team } => check_team(*team).map_err(at("declare_victory.team")),
        }
    }
}

/// A script read from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioFile {
    pub path: PathBuf,
    pub manifest: ScenarioManifest,
    /// SHA-256 of the text, whatever its line ends: 64 lower-case hex digits.
    pub sha256: String,
}

impl ScenarioFile {
    /// Read and validate the `.toml` or `.json` script at `path`.
    pub fn load(path: &Path) -> Result<Self, ModManifestError> {
        let fail = |message: String| ModManifestError::Read { path: path.to_path_buf(), message };
        let size = std::fs::metadata(path).map_err(|e| fail(format!("cannot read the file: {e}")))?.len();
        if size > MAX_FILE_BYTES {
            return Err(fail(format!("is {size} bytes; the limit is {MAX_FILE_BYTES}")));
        }
        let text = std::fs::read_to_string(path).map_err(|e| fail(format!("cannot read the file: {e}")))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text).replace("\r\n", "\n");
        let sha256 = crate::sha256_parts_hex([HASH_TAG, text.as_bytes()]);
        let file = ModOverrideFile { path: path.to_string_lossy().into_owned(), text };
        let manifest: ScenarioManifest =
            file.parse().map_err(|message| ModManifestError::Parse { path: path.to_path_buf(), message })?;
        manifest.validate().map_err(|(field, message)| ModManifestError::Invalid {
            path: path.to_path_buf(),
            field,
            message,
        })?;
        Ok(Self { path: path.to_path_buf(), manifest, sha256 })
    }

    /// Every script of the mod pack in `pack_root`, in file name order, and why the broken
    /// ones were refused. A pack without a [`SCENARIO_DIR`] has none.
    pub fn load_pack(pack_root: &Path) -> (Vec<Self>, Vec<ModManifestError>) {
        let dir = pack_root.join(SCENARIO_DIR);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
            Err(e) => {
                let message = format!("cannot list the folder: {e}");
                return (Vec::new(), vec![ModManifestError::Read { path: dir, message }]);
            }
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|entry| Some(entry.ok()?.path())).collect();
        paths.retain(|path| path.extension().is_some_and(|ext| ext == "toml" || ext == "json"));
        paths.sort();
        let mut found: Vec<Self> = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            match Self::load(&path) {
                Err(e) => errors.push(e),
                Ok(file) => match found.iter().find(|f| f.manifest.id == file.manifest.id) {
                    Some(first) => errors.push(ModManifestError::Invalid {
                        path,
                        field: "id".into(),
                        message: format!("'{}' is also the id of {}", file.manifest.id, first.path.display()),
                    }),
                    None => found.push(file),
                },
            }
        }
        (found, errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &str = r#"
        format = 1
        id = "everything"
        name = "Everything"
        maps = ["4p_My_Map"]
        players = 4

        [[rules]]
        id = "start"
        when = { on_tick = { tick = 8 } }
        then = [
          { spawn_squad = { player = 3, blueprint = "conscripts", x = -10, z = 4.5 } },
          { grant_resources = { player = 0, mp = 100 } },
          { show_banner = { text = "Go" } },
          { set_objective = { id = "hold", text = "Hold on" } },
        ]

        [[rules]]
        id = "drip"
        when.on_interval = { every_ticks = 480, max_fires = 3 }
        then = [{ grant_resources = { player = 1, fuel = 5 } }]

        [[rules]]
        id = "sector"
        when = { on_sector_captured = { sector = 12, team = 0 } }
        then = [{ set_objective = { id = "hold", text = "Hold on", completed = true } }]

        [[rules]]
        id = "vp"
        when = { on_sector_captured = { sector = "vp2", team = 1 } }
        then = [{ show_banner = { text = "Lost" } }]

        [[rules]]
        id = "losses"
        when = { on_squad_killed = { team = 1, min_count = 5 } }
        then = [{ show_banner = { text = "Broken" } }]

        [[rules]]
        id = "end"
        when = { on_vp_below = { team = 0, threshold = 100 } }
        then = [{ declare_victory = { team = 1 } }]
    "#;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-scenario-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(SCENARIO_DIR)).unwrap();
        dir
    }

    fn load_text(name: &str, text: &str) -> Result<ScenarioFile, ModManifestError> {
        let dir = temp(name);
        let path = dir.join("a.toml");
        std::fs::write(&path, text).unwrap();
        let result = ScenarioFile::load(&path);
        std::fs::remove_dir_all(dir).unwrap();
        result
    }

    #[test]
    fn every_trigger_and_action_reads_from_toml_and_json() {
        let file = load_text("all", ALL).unwrap();
        let rules = &file.manifest.rules;
        assert_eq!(rules.len(), 6);
        assert_eq!(rules[1].when, ScenarioTrigger::OnInterval { every_ticks: 480, max_fires: 3 });
        assert_eq!(rules[2].when, ScenarioTrigger::OnSectorCaptured { sector: SectorRef::Sector(12), team: 0 });
        assert_eq!(rules[3].when, ScenarioTrigger::OnSectorCaptured { sector: SectorRef::Vp(2), team: 1 });
        let json = serde_json::to_string(&file.manifest).unwrap();
        assert_eq!(serde_json::from_str::<ScenarioManifest>(&json).unwrap(), file.manifest);
        // Windows line ends are the same script.
        assert_eq!(load_text("crlf", &ALL.replace('\n', "\r\n")).unwrap().sha256, file.sha256);
        assert_ne!(load_text("edit", &ALL.replace("Go", "No")).unwrap().sha256, file.sha256);
    }

    #[test]
    fn a_script_knows_its_match() {
        let script = load_text("fits", ALL).unwrap().manifest;
        assert_eq!(script.fits("data/scenarios/mp/community/4P_my_map.sgb", 4), Ok(()));
        assert!(script.fits("4p_other", 4).unwrap_err().contains("not 4p_other"));
        assert!(script.fits("4p_my_map", 2).unwrap_err().contains("4 players, not 2"));
    }

    #[test]
    fn mistakes_name_the_file_the_rule_and_the_field() {
        for (i, (from, to, want)) in [
            ("format = 1", "format = 2", "format: this build reads scenario format 1"),
            ("on_tick", "on_tock", "unknown variant `on_tock`"),
            ("tick = 8", "tock = 8", "tock"),
            ("tick = 8", "tick = 0", "rules[0] 'start'.when.on_tick.tick: must be 1 or more"),
            ("show_banner = { text = \"Go\"", "run_code = { text = \"Go\"", "unknown variant `run_code`"),
            ("player = 3", "player = 9", "rules[0] 'start'.then[0].spawn_squad.player: 9 is not a player"),
            ("player = 3", "player = 4", "4 is not in a match of 4"),
            ("x = -10", "x = nan", "then[0].spawn_squad.x: NaN"),
            ("mp = 100", "mp = -5", "grant_resources.mp: -5 is out of range"),
            ("mp = 100", "mp = 0", "grants nothing"),
            ("\"Go\"", "\" \"", "show_banner.text: must not be empty"),
            ("max_fires = 3", "max_fires = 0", "rules[1] 'drip'.when.on_interval.max_fires"),
            ("sector = 12", "sector = 300", "'300' is not a sector"),
            ("\"vp2\"", "\"vp0\"", "'vp0' is not a sector"),
            ("team = 1, min", "team = 2, min", "2 is not a team"),
            ("id = \"drip\"", "id = \"start\"", "another rule has this id"),
            ("threshold = 100", "threshold = -1", "on_vp_below.threshold: must be 1 or more"),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(ALL.contains(from), "{from}");
            let error = load_text(&format!("bad{i}"), &ALL.replacen(from, to, 1)).unwrap_err().to_string();
            assert!(error.contains("a.toml") && error.contains(want), "{to}: {error}");
        }
    }

    #[test]
    fn a_pack_gives_its_scripts_in_name_order_and_reports_the_broken_ones() {
        let dir = temp("pack");
        let scripts = dir.join(SCENARIO_DIR);
        std::fs::write(scripts.join("b.toml"), ALL).unwrap();
        std::fs::write(scripts.join("a.toml"), ALL.replace("\"everything\"", "\"first\"")).unwrap();
        std::fs::write(scripts.join("c.toml"), ALL).unwrap();
        std::fs::write(scripts.join("d.json"), "{").unwrap();
        std::fs::write(scripts.join("notes.txt"), "not a script").unwrap();
        let (found, errors) = ScenarioFile::load_pack(&dir);
        let ids: Vec<&str> = found.iter().map(|f| f.manifest.id.as_str()).collect();
        assert_eq!(ids, ["first", "everything"]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].to_string().contains("is also the id of"));
        assert!(errors[1].to_string().contains("d.json"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(ScenarioFile::load_pack(&dir), Default::default());
    }
}
