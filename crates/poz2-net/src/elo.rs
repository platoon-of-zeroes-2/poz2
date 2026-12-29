//! Private per-server Elo ratings (`elo.json` in the server's data directory).
//!
//! Team Elo with K = 24: each side's expected score comes from the mean rating of its players,
//! and every player on a side moves by the same `K * (score - expected)`. Ratings are private:
//! each player is only told their own, and [`PrivateEloStore::public_board`] lists only players
//! who opted in.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub const ELO_K: f64 = 24.0;
pub const ELO_START: f64 = 1000.0;

/// BUG-016: where a client-hosted session keeps its private ratings between game nights:
/// the shared POZ2 data folder ([`poz2_vfs::poz2_data_dir`]: `$POZ2_DATA_DIR`,
/// else `%APPDATA%\poz2` on Windows, `$XDG_DATA_HOME/poz2` or
/// `~/.local/share/poz2` on Linux; its `elo.json`). `None` when no home is known.
pub fn default_data_dir() -> Option<PathBuf> {
    poz2_vfs::poz2_data_dir()
}

/// One player's record, keyed by player name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EloEntry {
    pub rating: f64,
    pub games: u32,
    pub wins: u32,
    /// Shown on the public board only when true.
    #[serde(default)]
    pub public: bool,
}

impl Default for EloEntry {
    fn default() -> Self {
        Self {
            rating: ELO_START,
            games: 0,
            wins: 0,
            public: false,
        }
    }
}

/// One rating change from [`PrivateEloStore::apply_match`].
#[derive(Debug, Clone, PartialEq)]
pub struct EloChange {
    pub name: String,
    pub old: f64,
    pub new: f64,
    pub games: u32,
}

impl EloChange {
    pub fn delta(&self) -> f64 {
        self.new - self.old
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct EloFile {
    players: BTreeMap<String, EloEntry>,
}

/// Rating table, optionally backed by a JSON file that is rewritten after every change.
#[derive(Debug, Default, Clone)]
pub struct PrivateEloStore {
    path: Option<PathBuf>,
    players: BTreeMap<String, EloEntry>,
}

impl PrivateEloStore {
    /// The `elo.json` of data directory `dir` (empty when it does not exist yet).
    pub fn load_in(dir: &Path) -> anyhow::Result<Self> {
        Self::load(dir.join("elo.json"))
    }

    /// A store that lives only in memory.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Load `path`, or start empty when it does not exist yet.
    pub fn load(path: impl Into<PathBuf>) -> anyhow::Result<Self> {
        let path = path.into();
        let players = match fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice::<EloFile>(&bytes)
                    .with_context(|| format!("parse {}", path.display()))?
                    .players
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        Ok(Self {
            path: Some(path),
            players,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn rating(&self, name: &str) -> Option<f64> {
        self.players.get(name).map(|entry| entry.rating)
    }

    pub fn entry(&self, name: &str) -> Option<&EloEntry> {
        self.players.get(name)
    }

    /// Set a rating by hand (seeding a ladder or an admin fix) and persist it.
    pub fn set_rating(&mut self, name: &str, rating: f64) -> anyhow::Result<()> {
        self.change(|store| store.players.entry(name.to_string()).or_default().rating = rating)
    }

    pub fn set_public(&mut self, name: &str, public: bool) -> anyhow::Result<()> {
        self.change(|store| match store.players.get_mut(name) {
            Some(entry) => entry.public = public,
            // Nobody is on the board who did not ask for it.
            None if !public => {}
            None => store.players.entry(name.to_string()).or_default().public = true,
        })
    }

    /// Make one change to the table and persist it. Every room of a server has a store of its
    /// own on the same file, so the change starts from what the others wrote meanwhile, and only
    /// one store of this process does this at a time.
    fn change<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> anyhow::Result<T> {
        static WRITING: Mutex<()> = Mutex::new(());
        let _turn = WRITING.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(path) = &self.path {
            self.players = Self::load(path)?.players;
        }
        let before = self.players.clone();
        let made = edit(self);
        if self.players != before {
            self.save()?;
        }
        Ok(made)
    }

    /// Opted-in players, best first.
    pub fn public_board(&self) -> Vec<(String, f64)> {
        let mut board: Vec<(String, f64)> = self
            .players
            .iter()
            .filter(|(_, entry)| entry.public)
            .map(|(name, entry)| (name.clone(), entry.rating))
            .collect();
        board.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        board
    }

    /// Rate one finished match and persist the table.
    pub fn apply_match(
        &mut self,
        teams: [&[String]; 2],
        winning_team: u8,
    ) -> anyhow::Result<Vec<EloChange>> {
        self.change(|store| store.rate(teams, winning_team))
    }

    fn rate(&mut self, teams: [&[String]; 2], winning_team: u8) -> Vec<EloChange> {
        let mean = |team: &[String]| -> f64 {
            if team.is_empty() {
                return ELO_START;
            }
            team.iter()
                .map(|name| self.rating(name).unwrap_or(ELO_START))
                .sum::<f64>()
                / team.len() as f64
        };
        let means = [mean(teams[0]), mean(teams[1])];
        let mut changes = Vec::new();
        for (side, team) in teams.iter().enumerate() {
            let other = means[1 - side];
            let expected = 1.0 / (1.0 + 10f64.powf((other - means[side]) / 400.0));
            let won = usize::from(winning_team) == side;
            let score = if won { 1.0 } else { 0.0 };
            let delta = ELO_K * (score - expected);
            for name in team.iter() {
                let entry = self.players.entry(name.clone()).or_default();
                let old = entry.rating;
                entry.rating += delta;
                entry.games += 1;
                if won {
                    entry.wins += 1;
                }
                changes.push(EloChange {
                    name: name.clone(),
                    old,
                    new: entry.rating,
                    games: entry.games,
                });
            }
        }
        changes
    }

    /// Write the table (atomically through a temp file) when the store has a path.
    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let body = serde_json::to_vec_pretty(&EloFile {
            players: self.players.clone(),
        })?;
        crate::ladder::write_atomic(path, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k24_team_update_is_zero_sum_and_persists() {
        let dir = std::env::temp_dir().join(format!("poz2-net-elo-{}", std::process::id()));
        let path = dir.join("elo.json");
        let _ = fs::remove_file(&path);
        let mut store = PrivateEloStore::load(&path).unwrap();
        let a = ["ann".to_string(), "bo".to_string()];
        let b = ["cy".to_string(), "di".to_string()];
        let changes = store.apply_match([&a, &b], 0).unwrap();
        assert_eq!(changes.len(), 4);
        // Equal teams: expected 0.5, so winners +12 and losers -12.
        assert!((store.rating("ann").unwrap() - 1012.0).abs() < 1e-9);
        assert!((store.rating("di").unwrap() - 988.0).abs() < 1e-9);
        let sum: f64 = changes.iter().map(EloChange::delta).sum();
        assert!(sum.abs() < 1e-9);
        assert!(store.public_board().is_empty(), "private by default");
        store.set_public("ann", true).unwrap();

        let again = PrivateEloStore::load(&path).unwrap();
        assert_eq!(again.entry("ann").unwrap().wins, 1);
        assert_eq!(again.public_board(), vec![("ann".to_string(), 1012.0)]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The rooms of one server rate into the same file, each through a store loaded when the
    /// room opened.
    #[test]
    fn two_stores_on_one_file_keep_both_results() {
        let dir = std::env::temp_dir().join(format!("poz2-net-elo-two-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut rooms = [PrivateEloStore::load_in(&dir).unwrap(), PrivateEloStore::load_in(&dir).unwrap()];
        let side = |name: &str| [name.to_string()];
        rooms[0].apply_match([&side("ann"), &side("bo")], 0).unwrap();
        rooms[1].apply_match([&side("cy"), &side("di")], 0).unwrap();
        // Ann goes on from what she won in the other room.
        let changes = rooms[1].apply_match([&side("ann"), &side("cy")], 1).unwrap();
        assert_eq!((changes[0].old, changes[1].old), (1012.0, 1012.0));
        rooms[0].set_public("cy", true).unwrap();
        let file = PrivateEloStore::load_in(&dir).unwrap();
        assert_eq!(["ann", "bo", "cy", "di"].map(|name| file.entry(name).unwrap().games), [2, 1, 2, 1]);
        assert_eq!(file.public_board(), vec![("cy".to_string(), 1024.0)]);

        let threads: Vec<_> = (0..4)
            .map(|room: u8| {
                let mut store = PrivateEloStore::load_in(&dir).unwrap();
                std::thread::spawn(move || {
                    for game in 0..10 {
                        store.apply_match([&[format!("a{room}")], &[format!("b{room}")]], game % 2).unwrap();
                    }
                })
            })
            .collect();
        threads.into_iter().for_each(|thread| thread.join().unwrap());
        let file = PrivateEloStore::load_in(&dir).unwrap();
        assert!((0..4).all(|room| file.entry(&format!("a{room}")).unwrap().games == 10));
        let _ = fs::remove_dir_all(&dir);
    }

    /// A player may ask for it any number of times, and every write is the whole file.
    #[test]
    fn a_wish_that_changes_nothing_is_not_written_down() {
        let dir = std::env::temp_dir().join(format!("poz2-net-elo-same-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = PrivateEloStore::load_in(&dir).unwrap();
        store.set_public("ann", false).unwrap();
        assert!(store.entry("ann").is_none() && !dir.join("elo.json").exists(), "nobody new to remember");
        store.set_public("ann", true).unwrap();
        assert_eq!(PrivateEloStore::load_in(&dir).unwrap().public_board().len(), 1);
        fs::write(dir.join("elo.json"), br#"{"players":{"ann":{"rating":1000.0,"games":0,"wins":0,"public":true}}}"#).unwrap();
        let by_hand = fs::read(dir.join("elo.json")).unwrap();
        store.set_public("ann", true).unwrap();
        assert_eq!(fs::read(dir.join("elo.json")).unwrap(), by_hand);
        store.set_public("ann", false).unwrap();
        assert!(PrivateEloStore::load_in(&dir).unwrap().public_board().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn self_host_ratings_live_in_the_user_data_dir() {
        // The same folder as every other POZ2 file (resolver rules are tested in
        // poz2-vfs `paths`).
        assert_eq!(default_data_dir(), poz2_vfs::poz2_data_dir());
        let dir = std::env::temp_dir().join(format!("poz2-net-elo-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = PrivateEloStore::load_in(&dir).unwrap();
        assert_eq!(store.path(), Some(dir.join("elo.json").as_path()));
        store.set_rating("jd", 1234.0).unwrap();
        assert_eq!(PrivateEloStore::load_in(&dir).unwrap().rating("jd"), Some(1234.0));
        let _ = fs::remove_dir_all(&dir);
    }
}
