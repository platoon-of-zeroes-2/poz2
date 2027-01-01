//! What the player searches Automatch with, kept from one start of the game to the next: the
//! armies ticked for each side (issue #113), the sides, the army looked at, and the ranks of the
//! AI (issue #116), in `automatch_search.json`.
//!
//! Before v0.99.2 the War Room kept none of this. The first time, a player finds the army of their
//! last skirmish ticked and the bracket their computers' level is in. A file that names one army
//! for a side, or one level for the AI, reads like a list with that one in it.
//!
//! v0.99.2 knew brackets of ranks only and wrote the lowest rank of each (`ai_levels`). Such a file
//! still reads as those brackets. The ranks one by one stand beside them (`ai_ranks`), where that
//! version leaves them alone.
//!
//! In a party the server has the last word about the armies, so nothing is kept until it is over.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use poz2_net::{AI_BRACKETS, AiLevels, LADDER_FACTIONS, ai_bracket, normalize_faction};
use serde::{Deserialize, Serialize};

use crate::lobby::LobbyState;
use crate::lobby::online::{OnlineState, handle_online_buttons, other_side, sync_online_ui};
use crate::ui_chrome::Side;

/// Next to `last_lobby.json` in the config folder.
const SAVE_FILE: &str = "automatch_search.json";

/// One value, or a list of them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn list(self) -> Vec<T> {
        match self {
            Self::One(one) => vec![one],
            Self::Many(many) => many,
        }
    }
}

/// `automatch_search.json` as it is written.
#[derive(Debug, Serialize)]
struct Written {
    version: u32,
    /// Ladder codes.
    allies: Vec<String>,
    axis: Vec<String>,
    /// The army whose loadout is shown.
    looked_at: String,
    both_sides: bool,
    /// The ranks of the AI, one by one.
    ai_ranks: Vec<u8>,
    /// For v0.99.2, the lowest level of each bracket with any of them in it.
    ai_levels: Vec<u8>,
}

/// What the War Room takes from the file, each part by itself: one that is missing or makes no
/// sense leaves the others alone.
#[derive(Debug, Clone, Default, PartialEq)]
struct Kept {
    armies: BTreeSet<usize>,
    looked_at: Option<usize>,
    both_sides: Option<bool>,
    ai: AiLevels,
}

fn army_index(text: &str) -> Option<usize> {
    let code = normalize_faction(text)?;
    LADDER_FACTIONS.iter().position(|army| *army == code)
}

impl Kept {
    fn of(online: &OnlineState) -> Self {
        let sides = [Side::Allies, Side::Axis];
        Self {
            armies: sides.into_iter().flat_map(|side| online.pool_of(side)).collect(),
            looked_at: Some(online.am_faction),
            both_sides: Some(online.am_both_sides),
            ai: online.am_ai_levels,
        }
    }

    fn read(text: &[u8]) -> Option<Self> {
        let file: serde_json::Value = serde_json::from_slice(text).ok()?;
        fn list<T: serde::de::DeserializeOwned>(file: &serde_json::Value, key: &str) -> Vec<T> {
            let value = file.get(key).cloned();
            value.and_then(|v| serde_json::from_value::<OneOrMany<T>>(v).ok()).map_or_else(Vec::new, OneOrMany::list)
        }
        let armies: Vec<String> = ["allies", "axis"].into_iter().flat_map(|key| list(&file, key)).collect();
        let ranks: AiLevels = list::<u8>(&file, "ai_ranks").into_iter().collect();
        let brackets = list::<u8>(&file, "ai_levels").into_iter().map(AiLevels::bracket_of);
        Some(Self {
            armies: armies.iter().filter_map(|army| army_index(army)).collect(),
            looked_at: file.get("looked_at").and_then(|army| army_index(army.as_str()?)),
            both_sides: file.get("both_sides").and_then(serde_json::Value::as_bool),
            ai: if ranks.is_empty() { brackets.fold(AiLevels::NONE, AiLevels::with) } else { ranks },
        })
    }

    /// What there is to go by before the first search: the army of the last skirmish, and the
    /// level its computers play at.
    fn from_skirmish(lobby: &LobbyState) -> Self {
        let army = lobby.local_army_code().and_then(army_index);
        Self {
            armies: army.into_iter().collect(),
            looked_at: army,
            both_sides: None,
            ai: AiLevels::bracket_of(lobby.profiles.cpu_ai_level),
        }
    }

    fn apply(&self, online: &mut OnlineState) {
        if let Some(army) = self.looked_at.or_else(|| self.armies.first().copied()) {
            online.look_at_side(Side::of(LADDER_FACTIONS[army]));
        }
        for side in [online.am_side(), other_side(online.am_side())] {
            let pool: Vec<usize> = self.armies.iter().copied().filter(|i| Side::of(LADDER_FACTIONS[*i]) == side).collect();
            let first = self.looked_at.filter(|army| pool.contains(army)).or(pool.first().copied());
            if let Some(first) = first {
                online.set_pool(side, &pool, first);
            }
        }
        online.am_both_sides = self.both_sides.unwrap_or(online.am_both_sides);
        if !self.ai.is_empty() {
            online.am_ai_levels = self.ai;
        }
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let of = |side: Side| {
            let codes = self.armies.iter().map(|i| LADDER_FACTIONS[*i]);
            codes.filter(|code| Side::of(code) == side).map(str::to_string).collect()
        };
        let file = Written {
            version: 1,
            allies: of(Side::Allies),
            axis: of(Side::Axis),
            looked_at: self.looked_at.map(|i| LADDER_FACTIONS[i].to_string()).unwrap_or_default(),
            both_sides: self.both_sides.unwrap_or_default(),
            ai_ranks: self.ai.levels(),
            ai_levels: (0..AI_BRACKETS)
                .filter(|at| !self.ai.common(AiLevels::bracket(*at)).is_empty())
                .map(|at| *ai_bracket(at).start())
                .collect(),
        };
        // Renamed into place, so a crash mid-write leaves the old choice.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&file)?)?;
        std::fs::rename(&tmp, path)
    }
}

#[derive(Resource, Debug, Default)]
struct AutomatchPrefs {
    /// `None` keeps nothing (tests, captures).
    path: Option<PathBuf>,
    /// What the file says, once the War Room has been filled from it.
    kept: Option<Kept>,
}

/// Fill the War Room once, and keep what the player ticks there.
fn keep_search(mut prefs: ResMut<AutomatchPrefs>, mut online: ResMut<OnlineState>, lobby: Res<LobbyState>) {
    let Some(path) = prefs.path.clone() else { return };
    if prefs.kept.is_none() {
        let saved = std::fs::read(&path).ok().and_then(|text| Kept::read(&text));
        saved.unwrap_or_else(|| Kept::from_skirmish(&lobby)).apply(&mut online);
        prefs.kept = Some(Kept::of(&online));
        return;
    }
    if online.social.party.is_some() {
        return;
    }
    let now = Kept::of(&online);
    if prefs.kept.as_ref() != Some(&now) {
        if let Err(e) = now.write(&path) {
            eprintln!("Warning: the Automatch choices were not saved: {e}");
        }
        prefs.kept = Some(now);
    }
}

pub(crate) struct AutomatchPrefsPlugin {
    /// Read and write the player's file. Off in capture and bench runs.
    pub live: bool,
}

impl Plugin for AutomatchPrefsPlugin {
    fn build(&self, app: &mut App) {
        let path = crate::lobby::default_last_lobby_path().map(|p| p.with_file_name(SAVE_FILE));
        app.insert_resource(AutomatchPrefs { path: path.filter(|_| self.live), kept: None })
            .add_systems(Update, keep_search.after(handle_online_buttons).before(sync_online_ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!("poz2-automatch-prefs-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join("config").join(SAVE_FILE)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The game as it starts with this file, its skirmish seat in the army `own`.
    fn start(file: &Path, own: &str, level: u8) -> App {
        let mut app = App::new();
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.profiles.cpu_ai_level = level;
        crate::lobby::session_room::field_army(&mut lobby, own);
        app.insert_resource(lobby)
            .init_resource::<OnlineState>()
            .insert_resource(AutomatchPrefs { path: Some(file.to_path_buf()), kept: None })
            .add_systems(Update, keep_search);
        app.update();
        app
    }

    fn searched(app: &App) -> (Vec<&'static str>, &'static str, String) {
        let online = app.world().resource::<OnlineState>();
        let armies = online.ticked_armies().into_iter().map(|i| LADDER_FACTIONS[i]).collect();
        (armies, online.faction(), online.am_ai_levels.label())
    }

    #[test]
    fn issue113_the_ticked_armies_outlive_the_program() {
        let dir = Folder::new("kept");
        let mut app = start(&dir.file(), "soviet", 10);
        {
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            online.am_both_sides = true;
            online.set_pool(Side::Allies, &[0, 2, 4], 4);
            online.set_pool(Side::Axis, &[1, 3], 3);
            online.am_ai_levels = AiLevels::span(11, 20);
        }
        app.update();
        let app = start(&dir.file(), "german", 1);
        let (armies, looked_at, ranks) = searched(&app);
        assert_eq!(armies, ["soviet", "aef", "british", "german", "west_german"]);
        assert_eq!((looked_at, ranks.as_str()), ("british", "Ranks 11\u{2013}20"));
    }

    /// Nobody's first start with this version writes a file or loses a choice made elsewhere.
    #[test]
    fn issue113_the_first_start_goes_by_the_last_skirmish() {
        let dir = Folder::new("first");
        for (own, level, ranks) in [("west_german", 17, "Ranks 16\u{2013}20"), ("aef", 10, "Ranks 6\u{2013}10"), ("soviet", 2, "Ranks 1\u{2013}5")] {
            let mut app = start(&dir.file(), own, level);
            assert_eq!(searched(&app), (vec![own], own, ranks.to_string()));
            app.update();
            assert!(!dir.file().exists(), "nothing was chosen");
        }
    }

    #[test]
    fn issue113_one_army_and_one_level_read_like_lists() {
        let dir = Folder::new("old");
        std::fs::create_dir_all(dir.file().parent().unwrap()).unwrap();
        let read = |text: &str| {
            std::fs::write(dir.file(), text).unwrap();
            searched(&start(&dir.file(), "soviet", 10))
        };
        let six_to_ten = "Ranks 6\u{2013}10".to_string();
        let old = r#"{"allies":"USF","axis":"OKW","looked_at":"OKW","ai_levels":14}"#;
        assert_eq!(read(old), (vec!["west_german"], "west_german", "Ranks 11\u{2013}15".into()));
        // Damaged in places: what can be read counts.
        let odd = r#"{"allies":["british","martians","okw"],"axis":7,"ai_levels":"many","both_sides":true}"#;
        assert_eq!(read(odd), (vec!["west_german", "british"], "west_german", six_to_ten.clone()));
        assert_eq!(read("{}"), (vec!["soviet"], "soviet", six_to_ten.clone()));
        assert_eq!(read("{ not json"), (vec!["soviet"], "soviet", six_to_ten));
    }

    #[test]
    fn issue116_the_ranks_outlive_the_program_one_by_one() {
        let dir = Folder::new("ranks");
        for (levels, label, for_0992) in [
            (AiLevels::only(20), "Rank 20", vec![16]),
            (AiLevels::span(18, 20), "Ranks 18\u{2013}20", vec![16]),
            (AiLevels::bracket(0).with(AiLevels::only(20)), "Ranks 1\u{2013}5, 20", vec![1, 16]),
            (AiLevels::span(6, 15), "Ranks 6\u{2013}15", vec![6, 11]),
        ] {
            let mut app = start(&dir.file(), "soviet", 10);
            app.world_mut().resource_mut::<OnlineState>().am_ai_levels = levels;
            app.update();
            assert_eq!(searched(&start(&dir.file(), "soviet", 1)).2, label);
            let file: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
            assert_eq!(file["ai_levels"], serde_json::json!(for_0992), "{label}");
        }
    }

    #[test]
    fn issue116_a_file_of_v0992_keeps_its_brackets() {
        let dir = Folder::new("brackets");
        std::fs::create_dir_all(dir.file().parent().unwrap()).unwrap();
        for (ranks, label) in [
            (r#""ai_levels":[16]"#, "Ranks 16\u{2013}20"),
            (r#""ai_levels":[1,11,16]"#, "Ranks 1\u{2013}5, 11\u{2013}20"),
            (r#""ai_levels":[16],"ai_ranks":[20]"#, "Rank 20"),
            (r#""ai_levels":[16],"ai_ranks":20"#, "Rank 20"),
            (r#""ai_levels":[16],"ai_ranks":[0,77]"#, "Ranks 16\u{2013}20"),
            (r#""ai_levels":[16],"ai_ranks":"all""#, "Ranks 16\u{2013}20"),
        ] {
            let text = format!(r#"{{"version":1,"allies":["soviet"],"axis":[],"looked_at":"soviet","both_sides":false,{ranks}}}"#);
            std::fs::write(dir.file(), &text).unwrap();
            let mut app = start(&dir.file(), "aef", 10);
            assert_eq!(searched(&app), (vec!["soviet"], "soviet", label.to_string()), "{ranks}");
            app.update();
            assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), text, "nothing was chosen");
        }
    }

    #[test]
    fn a_partys_armies_are_not_kept() {
        let dir = Folder::new("party");
        let mut app = start(&dir.file(), "soviet", 10);
        let mut online = app.world_mut().resource_mut::<OnlineState>();
        crate::lobby::friends_ui::tests::stage_party(&mut online, 2);
        app.update();
        assert!(!dir.file().exists());
    }
}
