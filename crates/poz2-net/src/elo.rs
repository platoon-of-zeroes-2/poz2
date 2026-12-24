//! Private per-server Elo ratings (`elo.json` in the server's data directory).
//!
//! Team Elo with K = 24: each side's expected score comes from the mean rating of its players,
//! and every player on a side moves by the same `K * (score - expected)`. Ratings are private:
//! each player is only told their own, and [`PrivateEloStore::public_board`] lists only players
//! who opted in.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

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
        self.players.entry(name.to_string()).or_default().rating = rating;
        self.save()
    }

    pub fn set_public(&mut self, name: &str, public: bool) -> anyhow::Result<()> {
        self.players.entry(name.to_string()).or_default().public = public;
        self.save()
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
        self.save()?;
        Ok(changes)
    }

    /// Write the table (atomically through a temp file) when the store has a path.
    pub fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let body = serde_json::to_vec_pretty(&EloFile {
            players: self.players.clone(),
        })?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body).with_context(|| format!("write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
        Ok(())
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
