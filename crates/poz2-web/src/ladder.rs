//! The automatch leaderboards and match history, read only.
//!
//! `poz2-server` keeps both in its data folder (`ladder.json`, `match_history.json`) and
//! replaces them atomically after every match, so this side just reads them. What goes out is
//! put together field by field from [`Row`] and [`Match`]: player names as the players typed
//! them, armies, ratings and results, and from `identities.json` whether a name is verified,
//! its country, its CoH2 rank and its imported CoH2 record. Nothing else in the files can reach
//! the page. Of a player's key only the public player ID does, and the four digits made from it.
//!
//! **Whose rows.** Players may share a name, so a row belongs to a key (`pubkey_hex`). Rows without
//! one are from before v0.99 or of a player who proved none: they go by the name, and count for the
//! player who holds it, by the same rules by which `poz2-server` writes the keys in
//! (`poz2_net::LadderStore::settle`). A name comes out ready to show: as `Name#1234` where the
//! ladder has more than one player of that name, and that is also how to ask for one of them.
//!
//! A **position** is a place on a board, 1 for the highest Elo. A **rank** is a level from 1 to 20
//! that depends on the Elo alone. The pages call them `#1` and `Lv 15`.
//!
//! How many players wait in the automatch queues is not in these files: the game asks the
//! matchmaker itself (`queue_pulse` of its server info).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use poz2_version::{discriminator_from_player_id, player_id_from_pubkey, split_tag, tag_among, tag_is_of, tell_apart};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::identity::{Identities, Identity, IdentityStore, elo_of_rank, name_key};
use crate::steam::{Coh2Board, Coh2Match};

/// Most rows one request returns.
pub const MAX_ROWS: usize = 100;
/// Most matches one request returns.
pub const MAX_MATCHES: usize = 50;
/// Longest player name, in characters (as `poz2-server` cuts them).
pub const MAX_NAME: usize = 32;
/// Longest way to ask for a player: the name and a tag, with blanks around the `#`.
pub const MAX_QUESTION: usize = MAX_NAME + poz2_version::MAX_TAG_CHARS + 2;
/// Most players of one name an answer lists.
pub const MAX_CANDIDATES: usize = 20;

/// Where `poz2-server` starts a player it knows nothing about, and the bounds it keeps an
/// imported start within.
const START_ELO: f64 = 1000.0;
const SEED_ELO_MIN: f64 = 700.0;
const SEED_ELO_MAX: f64 = 1850.0;

/// An automatch queue. The files hold the variant's name, the site says `1v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Mode {
    #[serde(rename(serialize = "1v1"))]
    OneVOne,
    #[serde(rename(serialize = "2v2"))]
    TwoVTwo,
    #[serde(rename(serialize = "3v3"))]
    ThreeVThree,
    #[serde(rename(serialize = "4v4"))]
    FourVFour,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "1v1" => Some(Self::OneVOne),
            "2v2" => Some(Self::TwoVTwo),
            "3v3" => Some(Self::ThreeVThree),
            "4v4" => Some(Self::FourVFour),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OneVOne => "1v1",
            Self::TwoVTwo => "2v2",
            Self::ThreeVThree => "3v3",
            Self::FourVFour => "4v4",
        }
    }
}

/// The army of a [`Row::coh2_seed`] whose CoH2 record names none.
pub const ANY_ARMY: &str = "Any";

/// The armies' ladder codes and names.
const ARMIES: [(&str, &str); 5] = [
    ("soviet", "Soviet"),
    ("german", "Wehrmacht"),
    ("aef", "USF"),
    ("west_german", "OKW"),
    ("british", "British"),
];

/// The army's ladder code, if `text` is one.
pub fn army(text: &str) -> Option<&'static str> {
    ARMIES.iter().find(|(code, _)| *code == text).map(|(code, _)| *code)
}

fn army_name(code: &str) -> &'static str {
    ARMIES.iter().find(|(c, _)| *c == code).map_or("Unknown", |(_, name)| name)
}

/// Rank 1 to 20 as the game shows it (`poz2_net::rank_from_elo`).
fn rank_of(elo: f64) -> u8 {
    if !elo.is_finite() || elo <= 760.0 {
        return 1;
    }
    (1.0 + ((elo - 760.0) / 60.0).floor()).min(20.0) as u8
}

#[derive(Debug, Default, Deserialize)]
struct LadderFile {
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    name: String,
    faction: String,
    mode: Mode,
    elo: f64,
    wins: u32,
    losses: u32,
    #[serde(default)]
    streak: i32,
    /// Whose row it is; see the [module](self).
    #[serde(default)]
    pubkey_hex: Option<String>,
}

impl Entry {
    fn played(&self) -> bool {
        self.wins + self.losses > 0
    }
}

#[derive(Debug, Deserialize)]
struct HistoryFile {
    #[serde(default)]
    matches: Vec<Played>,
}

#[derive(Debug, Deserialize)]
struct Played {
    mode: Mode,
    map: String,
    duration_secs: u32,
    winning_team: u8,
    ended_unix: u64,
    players: Vec<PlayedBy>,
    /// The keys of the players, in their order. Missing in results from before v0.99.
    #[serde(default)]
    player_keys: Vec<Option<String>>,
}

#[derive(Debug, Deserialize)]
struct PlayedBy {
    name: String,
    faction: String,
    team: u8,
    old_elo: f64,
    new_elo: f64,
    #[serde(default)]
    party: bool,
}

/// How a player is called, in every list that has one.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Who {
    /// Ready to show and to ask with: `Name#1234` when the ladder has others of the name.
    pub name: String,
    /// The name alone.
    pub display_name: String,
    /// The public player ID; `null` for a player whose key is not known.
    pub player_id: Option<String>,
    /// The four digits of `Name#1234`, also when `name` does without.
    pub discriminator: Option<String>,
}

impl Who {
    /// `name` ready to show, of the player with this key.
    fn new(name: String, display_name: String, key: Option<&str>) -> Self {
        let player_id = key.and_then(player_id_from_pubkey);
        Self { name, display_name, discriminator: player_id.as_deref().and_then(discriminator_from_player_id), player_id }
    }

    /// Whether a search for `text` finds this player: part of the name, or of `Name#1234`.
    fn fits(&self, text: &str) -> bool {
        let needle = text.trim().to_lowercase();
        let tagged = || self.discriminator.as_ref().map(|tag| format!("{}#{tag}", self.display_name).to_lowercase());
        self.display_name.to_lowercase().contains(&needle)
            || needle.contains('#') && tagged().is_some_and(|tagged| tagged.contains(&needle))
    }

    /// Whether `text` is this player's name with their tag.
    fn is_tagged(&self, text: &str) -> bool {
        split_tag(text).is_some_and(|(name, tag)| {
            name_key(name) == name_key(&self.display_name)
                && [&self.player_id, &self.discriminator].into_iter().flatten().any(|own| *own == tag)
        })
    }
}

/// What a search for `text` finds: the one player a whole tag names, else every fit.
fn search<T>(all: Vec<T>, text: &str, who: impl Fn(&T) -> &Who) -> Vec<T> {
    let one = split_tag(text).is_some() && all.iter().any(|item| who(item).is_tagged(text));
    all.into_iter().filter(|item| if one { who(item).is_tagged(text) } else { who(item).fits(text) }).collect()
}

/// One line of a leaderboard.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    /// 1-based place on the board asked for: the whole queue's, or that of one army in it.
    pub position: usize,
    #[serde(flatten)]
    pub who: Who,
    pub faction: String,
    pub army: &'static str,
    pub mode: Mode,
    pub elo: i64,
    /// The level 1 to 20 for this Elo, not a place.
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    /// Wins in a row, or losses when negative.
    pub streak: i32,
    /// The name belongs to a player with a linked Steam account.
    pub verified: bool,
    /// Two letters, when the player's key is known with one.
    pub country_code: Option<String>,
    /// The player's Elo over every army and queue, each weighted by its games.
    pub global_elo: f64,
    /// Rank 1 to 20 on CoH2's own ladder, verified players only.
    pub coh2_imported_rank: Option<u8>,
    /// No automatch in this queue here yet: `elo` and `rank` are what the player's CoH2
    /// standings start them at, `army` the one they play best there ([`ANY_ARMY`] when CoH2
    /// knows none in this queue).
    pub coh2_seed: bool,
}

/// The highest place a player holds on the board of one queue and army.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BestPosition {
    pub position: usize,
    pub mode: Mode,
    pub faction: String,
    pub army: &'static str,
}

impl BestPosition {
    /// Of a player's [`Ladder::player`] rows. Of equal places, the one with the higher Elo.
    pub fn of(ratings: &[Row]) -> Option<Self> {
        let best = ratings.iter().min_by_key(|row| (row.position, std::cmp::Reverse(row.elo)))?;
        Some(Self { position: best.position, mode: best.mode, faction: best.faction.clone(), army: best.army })
    }
}

/// A player with a linked Steam account, whether or not they have a rating here.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkedPlayer {
    #[serde(flatten)]
    pub who: Who,
    /// Always true: the others have no Steam account.
    pub verified: bool,
    pub country_code: Option<String>,
    pub coh2_imported_rank: Option<u8>,
    /// The Elo those standings start the player at here.
    pub coh2_imported_elo: Option<f64>,
}

impl LinkedPlayer {
    fn new(who: Who, identity: &Identity) -> Self {
        Self {
            who,
            verified: identity.verified(),
            country_code: identity.country(),
            coh2_imported_rank: identity.coh2_imported_rank,
            coh2_imported_elo: identity.coh2_imported_elo,
        }
    }
}

/// Whether a linked player brought any CoH2 standings along.
fn has_standings(identity: &Identity) -> bool {
    identity.coh2_imported_rank.is_some() || identity.coh2_imported_elo.is_some() || !identity.coh2_boards.is_empty()
}

/// The Elo a player without a rating here starts with, as `poz2-server` works it out.
fn seed_elo(identity: &Identity) -> f64 {
    let elo = identity.coh2_imported_elo.or_else(|| identity.coh2_imported_rank.map(elo_of_rank));
    elo.filter(|elo| elo.is_finite()).unwrap_or(START_ELO).clamp(SEED_ELO_MIN, SEED_ELO_MAX)
}

/// The army a player did best with in CoH2's `mode` queue; only `army`, if given.
fn best_army(identity: &Identity, mode: Mode, army: Option<&str>) -> Option<(&'static str, &'static str)> {
    let boards = identity.coh2_boards.iter().filter(|b| b.mode == mode.label()).filter_map(|b| {
        let code = ARMIES.iter().find(|(_, name)| *name == b.army)?;
        army.is_none_or(|a| a == code.0).then_some((b, *code))
    });
    boards.max_by_key(|(b, _)| (b.rank, b.best_rank, b.wins)).map(|(_, code)| code)
}

/// One of several players a name can mean.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    #[serde(flatten)]
    pub who: Who,
    pub verified: bool,
    pub country_code: Option<String>,
    /// As in [`Row::global_elo`]; `null` before the first automatch here.
    pub global_elo: Option<f64>,
}

/// Whom to look up.
#[derive(Debug, Clone, Copy)]
pub enum Ask<'a> {
    /// A name, or `Name#1234`.
    Name(&'a str),
    /// A player key. Whoever has it asks about themself, so their own name comes without a tag.
    Key(&'a str),
}

/// What there is to know about one player.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Profile {
    /// As asked when nobody is known by it, `null` for a key nobody uses.
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub player_id: Option<String>,
    pub discriminator: Option<String>,
    /// `null` without a linked Steam account.
    pub player: Option<LinkedPlayer>,
    pub best_position: Option<BestPosition>,
    /// Best first, each with its place among the players of the same army and queue.
    pub ratings: Vec<Row>,
    /// Newest first.
    pub matches: Vec<Match>,
    pub coh2_boards: Vec<Coh2Board>,
    pub coh2_recent_matches: Vec<Coh2Match>,
    /// Several players have the name asked for: ask again for one of these. All of the above is
    /// empty then.
    pub candidates: Vec<Candidate>,
}

/// One finished match.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Match {
    pub mode: Mode,
    pub map: String,
    pub duration_secs: u32,
    pub winning_team: u8,
    /// RFC 3339, UTC.
    pub ended_at: String,
    pub players: Vec<MatchPlayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MatchPlayer {
    #[serde(flatten)]
    pub who: Who,
    pub faction: String,
    pub army: &'static str,
    pub team: u8,
    pub elo: i64,
    pub elo_change: i64,
    /// Queued in a party.
    pub party: bool,
}

/// A name fit to show: printable and not too long.
fn shown(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect()
}

fn whole(elo: f64) -> i64 {
    elo.round() as i64
}

/// A file read again only when it has changed.
pub(crate) struct Cached<T> {
    path: PathBuf,
    #[allow(clippy::type_complexity)]
    seen: Mutex<Option<((SystemTime, u64), Arc<T>)>>,
}

impl<T: DeserializeOwned> Cached<T> {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, seen: Mutex::new(None) }
    }

    /// `None` when there is no such file (nobody has played yet).
    pub(crate) fn read(&self) -> io::Result<Option<Arc<T>>> {
        let meta = match std::fs::metadata(&self.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let stamp = (meta.modified()?, meta.len());
        let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((was, value)) = &*seen
            && *was == stamp
        {
            return Ok(Some(value.clone()));
        }
        let value: T = serde_json::from_slice(&std::fs::read(&self.path)?).map_err(io::Error::other)?;
        let value = Arc::new(value);
        *seen = Some((stamp, value.clone()));
        Ok(Some(value))
    }
}

/// The ladder of the `poz2-server` whose data folder this is.
pub struct Ladder {
    dir: PathBuf,
    ratings: Cached<LadderFile>,
    history: Cached<HistoryFile>,
    identities: IdentityStore,
}

impl Ladder {
    pub fn new(server_data_dir: &Path) -> Self {
        Self {
            dir: server_data_dir.to_path_buf(),
            ratings: Cached::new(server_data_dir.join("ladder.json")),
            history: Cached::new(server_data_dir.join("match_history.json")),
            identities: IdentityStore::new(server_data_dir),
        }
    }

    /// The data folder of the `poz2-server`.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn identities(&self) -> &IdentityStore {
        &self.identities
    }

    /// Who is known. The boards do without when the file cannot be read.
    fn known(&self) -> Arc<Identities> {
        self.identities.read().unwrap_or_else(|e| {
            eprintln!("poz2-web: identities not shown: {e}");
            Arc::default()
        })
    }

    /// The board of `mode` (and one army), best first: whoever has played this queue here, then
    /// the linked players their CoH2 standings give a starting Elo ([`Row::coh2_seed`]). With
    /// `text`, only the players whose name contains it, or the one it names with a tag, each with
    /// their place on the whole board.
    pub fn board(&self, mode: Mode, army: Option<&str>, text: &str, limit: usize) -> io::Result<Vec<Row>> {
        let file = self.ratings.read()?.unwrap_or_default();
        let known = self.known();
        let people = People::new(&file, &known);
        let mut rows: Vec<Row> = places(&file, &people, mode, army, None).into_iter().map(|(_, row)| row).collect();
        rows.extend(seeds(&file, &people, mode, army, rows.len()));
        let mut rows = search(rows, text, |row| &row.who);
        rows.truncate(limit.min(MAX_ROWS));
        Ok(rows)
    }

    /// The linked players no board shows yet, because they have neither finished an automatch
    /// here nor any CoH2 standings, by name. With `text`, only those it finds.
    pub fn newcomers(&self, text: &str, limit: usize) -> io::Result<Vec<LinkedPlayer>> {
        let file = self.ratings.read()?.unwrap_or_default();
        let known = self.known();
        let people = People::new(&file, &known);
        let linked = known.players.iter().filter(|(key, p)| p.verified() && !has_standings(p) && !people.global.contains_key(*key));
        let new = linked.map(|(key, p)| LinkedPlayer::new(people.who(key, &p.display_name, None), p));
        let mut new = search(new.filter(|p| !p.who.name.is_empty()).collect(), text, |p| &p.who);
        new.sort_by_cached_key(|p| p.who.name.to_lowercase());
        new.truncate(limit.min(MAX_ROWS));
        Ok(new)
    }

    /// Everything about one player, with their last `limit` matches. A bare name that several
    /// players on the ladder have brings the list of them instead.
    pub fn profile(&self, ask: Ask, limit: usize) -> io::Result<Profile> {
        let file = self.ratings.read()?.unwrap_or_default();
        let known = self.known();
        let people = People::new(&file, &known);
        // Whichever of their computers somebody asks from.
        let ask = if let Ask::Key(key) = ask { Ask::Key(known.current_key(key)) } else { ask };
        let (id, viewer) = match ask {
            Ask::Key(key) if people.identity(key).is_none() => return Ok(Profile::default()),
            Ask::Key(key) => (key.to_string(), Some(key)),
            Ask::Name(name) => match &people.called(&file, name)[..] {
                [] => {
                    // A result may still have the name.
                    let matches = self.latest(&people, Some(&[name_key(name)].into()), None, None, limit)?;
                    return Ok(Profile { name: Some(shown_question(name)), matches, ..Profile::default() });
                }
                [one] => (one.clone(), None),
                several => {
                    return Ok(Profile {
                        name: Some(shown_question(name)),
                        candidates: people.candidates(&file, several),
                        ..Profile::default()
                    });
                }
            },
        };
        let entries = file.entries.values().filter(|e| people.id(&e.name, e.pubkey_hex.as_deref()) == id);
        let mut played: Vec<(Mode, &str, &str)> = entries.map(|e| (e.mode, e.faction.as_str(), e.name.as_str())).collect();
        played.sort_by_key(|(mode, faction, _)| (mode.label(), *faction));
        played.dedup_by_key(|(mode, faction, _)| (*mode, *faction));
        let mut ratings = Vec::new();
        for (mode, faction, _) in &played {
            let board = places(&file, &people, *mode, Some(faction), viewer);
            ratings.extend(board.into_iter().filter(|(whose, _)| *whose == id).map(|(_, row)| row));
        }
        ratings.sort_by_key(|row| std::cmp::Reverse(row.elo));
        let who = people.who(&id, played.first().map_or("", |(_, _, name)| name), viewer);
        let linked = people.identity(&id).filter(|p| p.verified());
        Ok(Profile {
            matches: self.latest(&people, Some(&[id].into()), viewer, None, limit)?,
            best_position: BestPosition::of(&ratings),
            ratings,
            name: Some(who.name.clone()),
            display_name: Some(who.display_name.clone()),
            player_id: who.player_id.clone(),
            discriminator: who.discriminator.clone(),
            player: linked.map(|p| LinkedPlayer::new(who, p)),
            coh2_boards: linked.map(|p| p.coh2_boards.clone()).unwrap_or_default(),
            coh2_recent_matches: linked.map(|p| p.coh2_recent_matches.clone()).unwrap_or_default(),
            candidates: Vec::new(),
        })
    }

    /// The latest matches, newest first: everyone's, or those of the players a name means.
    pub fn matches(&self, name: Option<&str>, mode: Option<Mode>, limit: usize) -> io::Result<Vec<Match>> {
        let file = self.ratings.read()?.unwrap_or_default();
        let known = self.known();
        let people = People::new(&file, &known);
        let ids = name.map(|name| {
            let ids: BTreeSet<String> = people.called(&file, name).into_iter().collect();
            if ids.is_empty() { [name_key(name)].into() } else { ids }
        });
        self.latest(&people, ids.as_ref(), None, mode, limit)
    }

    fn latest(
        &self,
        people: &People,
        ids: Option<&BTreeSet<String>>,
        viewer: Option<&str>,
        mode: Option<Mode>,
        limit: usize,
    ) -> io::Result<Vec<Match>> {
        let Some(file) = self.history.read()? else {
            return Ok(Vec::new());
        };
        let of = |m: &Played| -> Vec<String> {
            let keys = m.player_keys.iter().map(Option::as_deref).chain(std::iter::repeat(None));
            m.players.iter().zip(keys).map(|(p, key)| people.id(&p.name, key)).collect()
        };
        let played = file.matches.iter().rev().filter(|m| mode.is_none_or(|mode| m.mode == mode)).map(|m| (m, of(m)));
        let theirs = played.filter(|(_, players)| ids.is_none_or(|ids| players.iter().any(|id| ids.contains(id))));
        Ok(theirs
            .take(limit.min(MAX_MATCHES))
            .map(|(m, players)| Match {
                mode: m.mode,
                map: shown_map(&m.map),
                duration_secs: m.duration_secs,
                winning_team: m.winning_team,
                ended_at: crate::time::rfc3339(i64::try_from(m.ended_unix).unwrap_or(0)),
                players: m
                    .players
                    .iter()
                    .zip(players)
                    .map(|(p, id)| MatchPlayer {
                        who: people.who(&id, &p.name, viewer),
                        faction: p.faction.clone(),
                        army: army_name(&p.faction),
                        team: p.team,
                        elo: whole(p.new_elo),
                        elo_change: whole(p.new_elo - p.old_elo),
                        party: p.party,
                    })
                    .collect(),
            })
            .collect())
    }
}

/// A question about a player, fit to show: a name and maybe a tag.
fn shown_question(text: &str) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(MAX_QUESTION).collect()
}

/// `"4p_rails_and_metal"` as `"Rails And Metal"`.
pub(crate) fn shown_map(stem: &str) -> String {
    let bare = match stem.split_once('_') {
        Some((size, rest)) if size.ends_with('p') && size[..size.len() - 1].bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => stem,
    };
    let words = bare.split('_').filter(|w| !w.is_empty()).map(|word| {
        let mut chars = word.chars().filter(|c| !c.is_control());
        chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
    });
    words.collect::<Vec<_>>().join(" ").chars().take(64).collect()
}

/// Who is who on the ladder. A player goes by one text, their id here: the key in use, or without
/// one the [`name_key`]. A name is at most [`MAX_NAME`] characters long and a key has 64.
struct People<'a> {
    known: &'a Identities,
    /// Whose the rows without a key are, by [`name_key`]: the name's first holder, if no row has
    /// their key yet.
    heirs: HashMap<String, &'a str>,
    /// Everybody's Elo over all their games. Whoever has none is not in it.
    global: HashMap<String, f64>,
    /// Everybody on the ladder by [`name_key`]: with a finished automatch or a Steam account.
    /// Keys, and `None` for rows that are nobody's.
    namesakes: HashMap<String, BTreeSet<Option<String>>>,
}

impl<'a> People<'a> {
    fn new(file: &LadderFile, known: &'a Identities) -> Self {
        let owners = file.entries.values().filter_map(|e| e.pubkey_hex.as_deref());
        let owners: HashSet<&str> = owners.map(|key| known.current_key(key)).collect();
        let mut first: HashMap<String, (&'a str, &'a Identity)> = HashMap::new();
        for (key, p) in known.players.iter().filter(|(_, p)| !p.revoked) {
            let place = |p: &Identity| (!p.verified(), p.linked_at_epoch_secs);
            first
                .entry(name_key(p.claimed_name()))
                .and_modify(|held| {
                    if place(p) < place(held.1) {
                        *held = (key, p);
                    }
                })
                .or_insert((key, p));
        }
        let heirs = first.into_iter().filter(|(name, (key, _))| !name.is_empty() && !owners.contains(key));
        let heirs = heirs.map(|(name, (key, _))| (name, key)).collect();
        let mut people = Self { known, heirs, global: HashMap::new(), namesakes: HashMap::new() };

        let mut sums: HashMap<String, (f64, f64)> = HashMap::new();
        for e in file.entries.values().filter(|e| e.played()) {
            let id = people.id(&e.name, e.pubkey_hex.as_deref());
            let key = e.pubkey_hex.is_some() || people.identity(&id).is_some();
            let named = name_key(people.name(&id, &e.name));
            people.namesakes.entry(named).or_default().insert(key.then(|| id.clone()));
            let games = f64::from(e.wins) + f64::from(e.losses);
            let (elo, all) = sums.entry(id).or_default();
            *elo += e.elo * games;
            *all += games;
        }
        for (key, p) in known.players.iter().filter(|(_, p)| p.verified()) {
            people.namesakes.entry(name_key(people.name(key, &p.display_name))).or_default().insert(Some(key.clone()));
        }
        // Tenths are plenty.
        people.global = sums.into_iter().map(|(id, (elo, games))| (id, (elo / games * 10.0).round() / 10.0)).collect();
        people
    }

    /// Whose a row or a result under `name` is that has this key.
    fn id(&self, name: &str, key: Option<&str>) -> String {
        match key {
            Some(key) => self.known.current_key(key).to_string(),
            None => {
                let name = name_key(name);
                self.heirs.get(&name).map_or(name, |key| key.to_string())
            }
        }
    }

    fn identity(&self, id: &str) -> Option<&'a Identity> {
        self.known.players.get(id).filter(|p| !p.revoked)
    }

    /// The name a player goes by now; `else_name` is the one in the row.
    fn name<'n>(&self, id: &str, else_name: &'n str) -> &'n str
    where
        'a: 'n,
    {
        self.identity(id).map(Identity::claimed_name).filter(|name| !name.is_empty()).unwrap_or(else_name)
    }

    /// The player as a list shows them that `viewer` (a key) reads, or anybody.
    fn who(&self, id: &str, else_name: &str, viewer: Option<&str>) -> Who {
        let plain = shown(self.name(id, else_name));
        let key = (id.len() == 64 && player_id_from_pubkey(id).is_some()).then_some(id);
        if key.is_some() && key == viewer {
            return Who::new(plain.clone(), plain, key);
        }
        let mut others: BTreeSet<Option<&str>> =
            self.namesakes.get(&name_key(&plain)).into_iter().flatten().map(Option::as_deref).collect();
        others.extend(viewer.filter(|viewer| name_key(self.name(viewer, "")) == name_key(&plain)).map(Some));
        others.remove(&key);
        Who::new(tag_among(&plain, key, !others.is_empty(), others.into_iter().flatten()), plain, key)
    }

    /// Whom `text` can mean: with a tag the player it belongs to, else whoever on the ladder has the
    /// name, else everybody who has it.
    fn called(&self, file: &LadderFile, text: &str) -> Vec<String> {
        if let Some((name, tag)) = split_tag(text) {
            let mut tagged = self.namesakes_of(file, name);
            tagged.retain(|id| tag_is_of(&tag, id));
            if !tagged.is_empty() {
                return tagged;
            }
        }
        let mut found = self.namesakes_of(file, text);
        let on_ladder = |id: &String| self.global.contains_key(id) || self.identity(id).is_some_and(Identity::verified);
        if found.len() > 1 && found.iter().any(on_ladder) {
            found.retain(on_ladder);
        }
        found
    }

    fn namesakes_of(&self, file: &LadderFile, name: &str) -> Vec<String> {
        let wanted = name_key(name);
        if wanted.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<String> = self.known.holders_of(name).into_iter().map(str::to_string).collect();
        for e in file.entries.values() {
            let id = self.id(&e.name, e.pubkey_hex.as_deref());
            if name_key(self.name(&id, &e.name)) == wanted && !found.contains(&id) {
                found.push(id);
            }
        }
        found
    }

    /// The list to choose from, the best rated first.
    fn candidates(&self, file: &LadderFile, ids: &[String]) -> Vec<Candidate> {
        let row_name = |id: &str| file.entries.values().find(|e| self.id(&e.name, e.pubkey_hex.as_deref()) == id).map_or("", |e| &e.name);
        let who: Vec<Who> = ids.iter().map(|id| self.who(id, row_name(id), None)).collect();
        // None of them may be on the ladder, where a name goes without a tag.
        let keys = who.iter().zip(ids).map(|(who, id)| (who.display_name.as_str(), who.player_id.is_some().then_some(id.as_str())));
        let names = tell_apart(&keys.collect::<Vec<_>>());
        let mut all: Vec<Candidate> = who
            .into_iter()
            .zip(names)
            .zip(ids)
            .map(|((who, name), id)| Candidate {
                who: Who { name, ..who },
                verified: self.identity(id).is_some_and(Identity::verified),
                country_code: self.identity(id).and_then(Identity::country),
                global_elo: self.global.get(id).copied(),
            })
            .collect();
        all.sort_by(|a, b| b.global_elo.unwrap_or(0.0).total_cmp(&a.global_elo.unwrap_or(0.0)));
        all.truncate(MAX_CANDIDATES);
        all
    }
}

/// Who has played `mode` here, in the order of `poz2_net::LadderStore`: the higher Elo, then more
/// wins, then the name, then the army. Each row comes with its player's id in [`People`].
fn places(file: &LadderFile, people: &People, mode: Mode, army: Option<&str>, viewer: Option<&str>) -> Vec<(String, Row)> {
    let mut entries: Vec<&Entry> = file
        .entries
        .values()
        .filter(|e| e.mode == mode && e.played() && army.is_none_or(|a| e.faction == a))
        .collect();
    entries.sort_by(|a, b| {
        b.elo
            .total_cmp(&a.elo)
            .then(b.wins.cmp(&a.wins))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.faction.cmp(&b.faction))
            .then_with(|| a.pubkey_hex.cmp(&b.pubkey_hex))
    });
    let rows = entries.into_iter().enumerate().map(|(i, e)| {
        let id = people.id(&e.name, e.pubkey_hex.as_deref());
        let identity = people.identity(&id);
        let verified = identity.filter(|p| p.verified());
        let row = Row {
            position: i + 1,
            who: people.who(&id, &e.name, viewer),
            faction: e.faction.clone(),
            army: army_name(&e.faction),
            mode: e.mode,
            elo: whole(e.elo),
            rank: rank_of(e.elo),
            wins: e.wins,
            losses: e.losses,
            streak: e.streak,
            verified: verified.is_some(),
            country_code: identity.and_then(|p| p.country()),
            global_elo: people.global.get(&id).copied().unwrap_or(e.elo),
            coh2_imported_rank: verified.and_then(|p| p.coh2_imported_rank),
            coh2_seed: false,
        };
        (id, row)
    });
    rows.collect()
}

/// The linked players with CoH2 standings who have not played `mode` here, highest starting Elo
/// first, placed after the `rated` rows of the board. With `army`, those with a CoH2 record of
/// it in this queue.
fn seeds(file: &LadderFile, people: &People, mode: Mode, army: Option<&str>, rated: usize) -> Vec<Row> {
    let played = file.entries.values().filter(|e| e.mode == mode && e.played());
    let played: HashSet<String> = played.map(|e| people.id(&e.name, e.pubkey_hex.as_deref())).collect();
    let mut rows: Vec<Row> = people
        .known
        .players
        .iter()
        .filter(|(key, p)| p.verified() && has_standings(p) && !played.contains(*key))
        .filter_map(|(key, p)| {
            let best = best_army(p, mode, army);
            if army.is_some() && best.is_none() {
                return None;
            }
            let (faction, army) = best.unwrap_or(("", ANY_ARMY));
            // Whoever has played other queues here starts from that.
            let global = people.global.get(key).copied();
            let elo = global.map_or_else(|| seed_elo(p), |elo| elo.clamp(SEED_ELO_MIN, SEED_ELO_MAX));
            Some(Row {
                position: 0,
                who: people.who(key, &p.display_name, None),
                faction: faction.into(),
                army,
                mode,
                elo: whole(elo),
                rank: rank_of(elo),
                wins: 0,
                losses: 0,
                streak: 0,
                verified: true,
                country_code: p.country(),
                global_elo: global.unwrap_or(elo),
                coh2_imported_rank: p.coh2_imported_rank,
                coh2_seed: true,
            })
        })
        .filter(|row| !row.who.name.is_empty())
        .collect();
    rows.sort_by_cached_key(|row| (std::cmp::Reverse((row.elo, row.coh2_imported_rank)), row.who.name.to_lowercase()));
    for (i, row) in rows.iter_mut().enumerate() {
        row.position = rated + i + 1;
    }
    rows
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{HeaderMap, Request, StatusCode, header};
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;
    use crate::{AppConfig, Limits, Store, site};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_root() -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("poz2-web-ladder-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app(root: &Path, cfg: AppConfig) -> Router {
        site(Store::open(root.join("bugs")).unwrap(), cfg, None, Some(Ladder::new(root)))
    }

    async fn get(app: &Router, uri: &str) -> (StatusCode, HeaderMap, String) {
        let request = Request::get(uri).header("x-real-ip", "203.0.113.7").body(Body::empty()).unwrap();
        let res = app.clone().oneshot(request).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, String::from_utf8(body).unwrap())
    }

    async fn json(app: &Router, uri: &str) -> Value {
        let (status, headers, body) = get(app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(headers[header::CONTENT_TYPE], "application/json");
        serde_json::from_str(&body).unwrap()
    }

    /// Files as `poz2-server` writes them, with a few fields it does not write.
    fn write_files(root: &Path) {
        let entry = |name: &str, faction: &str, mode: &str, elo: f64, wins: u32| {
            serde_json::json!({
                "name": name, "faction": faction, "mode": mode, "elo": elo, "wins": wins, "losses": 1,
                "streak": 2, "peak_elo": elo, "email": "secret@example.invalid", "ip": "198.51.100.77",
            })
        };
        let ladder = serde_json::json!({ "schema": "poz2.ladder.v1", "entries": {
            "ann|soviet|1v1": entry("Ann", "soviet", "OneVOne", 1100.4, 5),
            "bo|german|1v1": entry("Bo", "german", "OneVOne", 1900.0, 9),
            "joanna|soviet|1v1": entry("Joanna", "soviet", "OneVOne", 1050.0, 2),
            "ann|aef|2v2": entry("Ann", "aef", "TwoVTwo", 990.0, 1),
            "x|soviet|1v1": entry("<img src=x>\u{7}", "soviet", "OneVOne", 700.0, 1),
        }});
        std::fs::write(root.join("ladder.json"), ladder.to_string()).unwrap();
        let player = |name: &str, faction: &str, team: u8, change: f64| {
            serde_json::json!({
                "name": name, "faction": faction, "team": team, "old_elo": 1000.0, "new_elo": 1000.0 + change,
                "party": false, "conn": 4711, "ip": "198.51.100.77",
            })
        };
        let game = |at: u64, mode: &str, players: Vec<Value>| {
            serde_json::json!({
                "id": "00ab", "mode": mode, "map": "4p_rails_and_metal", "duration_secs": 1500,
                "winning_team": 0, "ended_unix": at, "players": players, "token": "do-not-tell",
            })
        };
        let history = serde_json::json!({ "schema": "poz2.match_history.v1", "matches": [
            game(951_782_400, "OneVOne", vec![player("Ann", "soviet", 0, 12.0), player("Bo", "german", 1, -12.0)]),
            game(1_797_249_845, "TwoVTwo", vec![player("Bo", "german", 1, -11.6)]),
        ]});
        std::fs::write(root.join("match_history.json"), history.to_string()).unwrap();
    }

    #[tokio::test]
    async fn the_board_ranks_filters_and_searches() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        let names = |v: &Value| -> Vec<String> {
            v["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
        };
        let all = json(&app, "/api/ladder?mode=1v1").await;
        assert_eq!(names(&all), ["Bo", "Ann", "Joanna", "<img src=x>"]);
        let bo = &all["rows"][0];
        assert_eq!((bo["position"].as_u64(), bo["rank"].as_u64(), bo["elo"].as_i64()), (Some(1), Some(20), Some(1900)));
        assert_eq!((bo["army"].as_str(), bo["mode"].as_str()), (Some("Wehrmacht"), Some("1v1")));
        assert_eq!(names(&json(&app, "/api/ladder?mode=1v1&faction=soviet").await)[0], "Ann");
        assert_eq!(names(&json(&app, "/api/ladder?mode=1v1&limit=1").await), ["Bo"]);
        let found = json(&app, "/api/ladder?mode=1v1&search=ANN").await;
        assert_eq!(names(&found), ["Ann", "Joanna"]);
        assert_eq!(found["rows"][1]["position"], 3, "the place on the whole board");
        assert!(names(&json(&app, "/api/ladder?mode=4v4").await).is_empty());
        for bad in ["/api/ladder?mode=5v5", "/api/ladder?mode=1v1&faction=martian", "/api/matches?mode=x"] {
            assert_eq!(get(&app, bad).await.0, StatusCode::BAD_REQUEST, "{bad}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn linked_players_follow_the_rated_ones_by_their_coh2_standings() {
        let root = temp_root();
        write_files(&root);
        let board = |mode: &str, army: &str, rank: u8, wins: u32| {
            serde_json::json!({
                "mode": mode, "army": army, "rank": rank, "best_rank": rank, "leaderboard_rank": 5,
                "wins": wins, "losses": 1, "streak": 1, "drops": 0, "disputes": 0,
            })
        };
        let person = |n: u8, name: &str, rank: Option<u8>, boards: Vec<Value>, revoked: bool| {
            let key = format!("{n:02x}").repeat(32);
            let value = serde_json::json!({
                "pubkey_hex": key, "player_id": "x", "display_name": name, "steam_id": format!("{n}"),
                "coh2_imported_rank": rank, "coh2_imported_elo": rank.map(elo_of_rank), "coh2_boards": boards, "revoked": revoked,
            });
            (key, value)
        };
        let players: serde_json::Map<String, Value> = [
            person(1, "Cy", Some(12), vec![board("1v1", "Soviet", 12, 9), board("1v1", "OKW", 9, 90), board("2v2", "USF", 3, 1)], false),
            person(2, "Di", Some(19), vec![board("2v2", "British", 19, 40)], false),
            person(3, "Ann", Some(20), vec![board("1v1", "Soviet", 20, 40)], false),
            person(4, "Gone", Some(20), vec![board("1v1", "Soviet", 20, 40)], true),
            person(5, "Plain", None, vec![], false),
        ]
        .into_iter()
        .collect();
        let file = serde_json::json!({ "schema": "poz2.identities.v1", "players": players });
        std::fs::write(root.join("identities.json"), file.to_string()).unwrap();
        let app = app(&root, AppConfig::default());
        let rows = async |query: &str| -> Vec<(u64, String, String, bool)> {
            let board = json(&app, &format!("/api/ladder?{query}")).await;
            let row = |r: &Value| {
                let text = |k: &str| r[k].as_str().unwrap().to_string();
                (r["position"].as_u64().unwrap(), text("name"), text("army"), r["coh2_seed"].as_bool().unwrap())
            };
            board["rows"].as_array().unwrap().iter().map(row).collect()
        };
        let row = |at: u64, name: &str, army: &str, seed: bool| (at, name.to_string(), army.to_string(), seed);

        let all = rows("mode=1v1").await;
        assert_eq!(all.len(), 6, "{all:?}");
        assert_eq!(all[1], row(2, "Ann", "Soviet", false), "rated here: no second row");
        assert_eq!(all[4..], [row(5, "Di", ANY_ARMY, true), row(6, "Cy", "Soviet", true)], "highest starting Elo first");
        assert_eq!(rows("mode=1v1&search=cy").await, [row(6, "Cy", "Soviet", true)]);
        assert_eq!(rows("mode=1v1&faction=west_german").await, [row(1, "Cy", "OKW", true)], "only who has a CoH2 record of it");
        let new = json(&app, "/api/ladder?mode=1v1").await["newcomers"].clone();
        assert_eq!((new.as_array().unwrap().len(), &new[0]["name"]), (1, &Value::from("Plain")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_player_has_ratings_and_matches() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        let ann = json(&app, "/api/ladder/player?name=ann").await;
        let rows = ann["ratings"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0]["mode"].as_str(), rows[0]["position"].as_u64()), (Some("1v1"), Some(1)), "best Soviet");
        assert_eq!(
            ann["best_position"],
            serde_json::json!({ "position": 1, "mode": "1v1", "faction": "soviet", "army": "Soviet" }),
            "first on both boards: the one with more Elo"
        );
        let joanna = json(&app, "/api/ladder/player?name=Joanna").await;
        assert_eq!((&joanna["ratings"][0]["position"], &joanna["best_position"]["position"]), (&2.into(), &2.into()));
        let matches = ann["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["map"], "Rails And Metal");
        assert_eq!(matches[0]["ended_at"], "2000-02-29T00:00:00Z");
        assert_eq!(matches[0]["players"][0]["elo_change"], 12);
        assert_eq!(get(&app, "/api/ladder/player?name=").await.0, StatusCode::BAD_REQUEST);
        let nobody = json(&app, "/api/ladder/player?name=nobody").await;
        assert!(nobody["ratings"].as_array().unwrap().is_empty() && nobody["best_position"].is_null());

        let recent = json(&app, "/api/matches").await;
        let modes: Vec<&str> = recent["matches"].as_array().unwrap().iter().map(|m| m["mode"].as_str().unwrap()).collect();
        assert_eq!(modes, ["2v2", "1v1"], "newest first");
        assert_eq!(json(&app, "/api/matches?mode=1v1").await["matches"].as_array().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn equal_elo_is_placed_by_wins_then_name() {
        let root = temp_root();
        let entry = |name: &str, wins: u32| {
            serde_json::json!({ "name": name, "faction": "soviet", "mode": "OneVOne", "elo": 1200.0, "wins": wins, "losses": 0 })
        };
        let ladder = serde_json::json!({ "entries": { "1": entry("cid", 3), "2": entry("Bo", 3), "3": entry("Dee", 9) } });
        std::fs::write(root.join("ladder.json"), ladder.to_string()).unwrap();
        let app = app(&root, AppConfig::default());
        let board = json(&app, "/api/ladder?mode=1v1").await;
        for (i, name) in ["Dee", "Bo", "cid"].into_iter().enumerate() {
            let row = &board["rows"][i];
            assert_eq!((&row["name"], &row["position"]), (&name.into(), &(i + 1).into()));
            let alone = json(&app, &format!("/api/ladder/player?name={name}")).await;
            assert_eq!(alone["ratings"][0]["position"], i + 1, "{name}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn only_public_fields_leave_and_only_by_reading() {
        let root = temp_root();
        write_files(&root);
        let app = app(&root, AppConfig::default());
        for uri in ["/api/ladder?mode=1v1", "/api/ladder/player?name=Ann", "/api/matches"] {
            let (_, _, body) = get(&app, uri).await;
            for secret in ["secret@", "198.51.100", "do-not-tell", "4711", "ip", "\\u0007"] {
                assert!(!body.contains(secret), "{uri} has {secret}: {body}");
            }
            let post = Request::post(uri).body(Body::empty()).unwrap();
            assert_eq!(app.clone().oneshot(post).await.unwrap().status(), StatusCode::METHOD_NOT_ALLOWED);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn new_results_show_and_missing_or_broken_files_do_not_break_the_site() {
        let root = temp_root();
        let app = app(&root, AppConfig::default());
        assert!(json(&app, "/api/ladder?mode=1v1").await["rows"].as_array().unwrap().is_empty(), "nobody played yet");
        assert!(json(&app, "/api/matches").await["matches"].as_array().unwrap().is_empty());
        write_files(&root);
        assert_eq!(json(&app, "/api/ladder?mode=1v1").await["rows"].as_array().unwrap().len(), 4);
        std::fs::write(root.join("ladder.json"), "{ half a fi").unwrap();
        let (status, _, body) = get(&app, "/api/ladder?mode=1v1").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(!body.contains("line") && !body.contains("ladder.json"), "{body}");
        assert_eq!(get(&app, "/healthz").await.0, StatusCode::OK);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn reading_is_limited_per_address() {
        let root = temp_root();
        let limits = Limits { per_ip: 3, per_ip_window: Duration::from_secs(60), ..Limits::reading() };
        let app = app(&root, AppConfig { reading: limits, ..AppConfig::default() });
        for uri in ["/api/ladder?mode=1v1", "/api/matches", "/api/ladder/player?name=a"] {
            assert_eq!(get(&app, uri).await.0, StatusCode::OK);
        }
        let (status, headers, _) = get(&app, "/api/matches").await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(headers.contains_key(header::RETRY_AFTER));
        let other = Request::get("/api/matches").header("x-real-ip", "203.0.113.8").body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(other).await.unwrap().status(), StatusCode::OK);
        assert_eq!(get(&app, "/api/issues").await.0, StatusCode::OK, "the bug desk is not behind these limits");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn the_page_is_there_with_a_ladder_and_not_without() {
        let root = temp_root();
        let with = app(&root, AppConfig::default());
        let (status, headers, page) = get(&with, "/ladder").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(csp.contains("script-src 'self'") && !csp.contains("unsafe"));
        assert!(page.contains("/ladder.js") && page.contains("/app.css"));
        assert!(!page.contains("<script>") && !page.contains("style=") && !page.contains("onclick"), "the policy forbids it");
        let (_, _, script) = get(&with, "/ladder.js").await;
        assert!(!script.contains("innerHTML"));
        // The place comes first, and is not called a rank.
        assert!(page.contains(r#"<thead><tr><th scope="col" title="Place on this board, by Elo">Position</th>"#));
        assert!(script.contains("place(row.position)") && script.contains("data.best_position"));
        let without = crate::router(Store::open(root.join("bugs")).unwrap(), AppConfig::default());
        for uri in ["/ladder", "/api/ladder?mode=1v1", "/api/ladder/player?name=a", "/api/matches"] {
            assert_eq!(get(&without, uri).await.0, StatusCode::NOT_FOUND, "{uri}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn ranks_and_map_names_read_like_the_games() {
        for (elo, rank) in [(0.0, 1), (760.0, 1), (820.0, 2), (1000.0, 5), (1900.0, 20), (3000.0, 20), (f64::NAN, 1)] {
            assert_eq!(rank_of(elo), rank, "{elo}");
        }
        assert_eq!(shown_map("8p_la_gleize"), "La Gleize");
        assert_eq!(shown_map("semois"), "Semois");
        assert_eq!(shown_map(""), "");
    }
}
