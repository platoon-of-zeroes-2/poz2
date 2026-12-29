//! The community site's ladder in the game.
//!
//! `poz2-server` knows who has finished automatches on it. The site (`/api/ladder` and
//! `/api/ladder/player`) also knows what a player with a linked Steam account brought along
//! from Company of Heroes 2: their rank in each queue, and their latest matches there. The
//! leaderboard, the automatch panel and the player cards show both, so somebody who never
//! played an automatch here is not a stranger. The site is asked over HTTPS, so it also
//! answers where the server's own port is blocked.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use poz2_map::MapCatalogEntry;
use poz2_net::{LadderStanding, MatchRecord, TeamSize, normalize_faction};
use serde::{Deserialize, Deserializer};
use serde::de::DeserializeOwned;

use crate::bug_report::encode_uri_component;
use crate::lobby::LobbyState;
use crate::lobby::online::OnlineState;
use crate::lobby::profile_setup::community_origin;
use crate::postgame::clip_chars;

/// No answer is longer than this.
const ANSWER_LIMIT: u64 = 256 * 1024;
/// Matches asked for with a player's record.
pub(crate) const CAREER_MATCHES: u32 = 40;
/// Players the site is asked about at the same time.
const ASKS_AT_ONCE: usize = 4;
/// How long a question the site did not answer rests.
const ASK_AGAIN: Duration = Duration::from_secs(60);

/// A question on its way to the site, off the frame loop.
pub(crate) struct Ask<T>(Mutex<Receiver<Option<T>>>);

impl<T: DeserializeOwned + Send + 'static> Ask<T> {
    pub fn get(url: String) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let ask = move || {
            let text = crate::updater::fetch_text(&url, ANSWER_LIMIT);
            let _ = tx.send(text.ok().and_then(|t| serde_json::from_str(&t).ok()));
        };
        std::thread::Builder::new().name("poz2-site-ladder".into()).spawn(ask).ok()?;
        Some(Self(Mutex::new(rx)))
    }

    /// `None` while the site thinks; then its answer, `Some(None)` when it had none.
    pub fn poll(&mut self) -> Option<Option<T>> {
        let rx = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        match rx.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// A player's record with one army in one CoH2 queue.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Coh2Board {
    pub mode: String,
    pub army: String,
    pub rank: Option<u8>,
    pub best_rank: Option<u8>,
    pub leaderboard_rank: Option<u32>,
    pub wins: u32,
    pub losses: u32,
    pub drops: u32,
}

impl Coh2Board {
    /// `Rank 14, place 1203  |  40W 21L`.
    pub fn line(&self) -> String {
        let place = self.leaderboard_rank.map(|n| format!(", place {n}")).unwrap_or_default();
        let rank = match (self.rank, self.best_rank) {
            (Some(rank), _) => format!("Rank {rank}{place}"),
            (None, Some(best)) => format!("Best rank {best}"),
            (None, None) => "Unranked".into(),
        };
        format!("{rank}  |  {}W {}L", self.wins, self.losses)
    }
}

/// One finished CoH2 match, from the player's side.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Coh2Match {
    pub finished_epoch_secs: u64,
    pub map_name: String,
    pub mode: String,
    pub army: String,
    pub won: bool,
    pub duration_secs: u32,
}

/// What a player earned here with one army in one queue.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Rating {
    /// 1-based place among the players of that army and queue.
    pub position: u32,
    pub faction: String,
    pub mode: String,
    pub elo: f64,
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    pub streak: i32,
    pub global_elo: f64,
}

/// A finished automatch.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct SiteMatch {
    pub mode: String,
    pub map: String,
    pub duration_secs: u32,
    pub winning_team: u8,
    /// Seconds since 1970, UTC.
    #[serde(rename = "ended_at", deserialize_with = "epoch")]
    pub ended_unix: u64,
    pub players: Vec<SiteMatchPlayer>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct SiteMatchPlayer {
    pub name: String,
    pub faction: String,
    pub team: u8,
    pub elo: f64,
    pub elo_change: f64,
}

impl SiteMatch {
    pub fn player(&self, name: &str) -> Option<&SiteMatchPlayer> {
        self.players.iter().find(|p| p.name.trim().eq_ignore_ascii_case(name.trim()))
    }

    /// The same match as `poz2-server` tells of it.
    fn from_record(record: &MatchRecord, catalog: &[MapCatalogEntry]) -> Self {
        let player = |p: &poz2_net::MatchPlayer| SiteMatchPlayer {
            name: p.name.clone(),
            faction: p.faction.clone(),
            team: p.team,
            elo: p.new_elo,
            elo_change: p.new_elo - p.old_elo,
        };
        Self {
            mode: record.mode.label().into(),
            map: crate::lobby::online::map_title(catalog, &record.map),
            duration_secs: record.duration_secs,
            winning_team: record.winning_team,
            ended_unix: record.ended_unix,
            players: record.players.iter().map(player).collect(),
        }
    }
}

fn epoch<'de, D: Deserializer<'de>>(from: D) -> Result<u64, D::Error> {
    Ok(epoch_of(&String::deserialize(from)?).unwrap_or(0))
}

/// Seconds since 1970 of `2000-02-29T00:00:00Z`, the one form the site writes.
fn epoch_of(utc: &str) -> Option<u64> {
    let part = |at: std::ops::Range<usize>| utc.get(at)?.parse::<i64>().ok();
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let secs = part(11..13)? * 3_600 + part(14..16)? * 60 + part(17..19)?;
    // Counted from a March, so that a leap day is the last of its year.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    u64::try_from(days * 86_400 + secs).ok()
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct LinkedPlayer {
    verified: bool,
    country_code: Option<String>,
    coh2_imported_rank: Option<u8>,
    coh2_imported_elo: Option<f64>,
}

/// `/api/ladder/player`: what the site knows about one player.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct Career {
    pub name: Option<String>,
    player: Option<LinkedPlayer>,
    /// Best first.
    pub ratings: Vec<Rating>,
    /// Newest first.
    pub matches: Vec<SiteMatch>,
    pub coh2_boards: Vec<Coh2Board>,
    pub coh2_recent_matches: Vec<Coh2Match>,
}

impl Career {
    /// They linked a Steam account.
    pub fn verified(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.verified)
    }

    pub fn country_code(&self) -> Option<&str> {
        self.player.as_ref()?.country_code.as_deref()
    }

    /// Their rank on CoH2's ladder, 1 to 20.
    pub fn coh2_rank(&self) -> Option<u8> {
        self.player.as_ref()?.coh2_imported_rank
    }

    /// The Elo those standings start them at here.
    pub fn starting_elo(&self) -> Option<f64> {
        self.player.as_ref()?.coh2_imported_elo.filter(|elo| elo.is_finite() && *elo > 0.0)
    }

    /// Their CoH2 record in `mode` with the army of `faction`.
    pub fn board(&self, mode: TeamSize, faction: &str) -> Option<&Coh2Board> {
        let faction = normalize_faction(faction)?;
        self.coh2_boards.iter().find(|b| b.mode == mode.label() && normalize_faction(&b.army).as_ref() == Some(&faction))
    }

    /// Their standings, best first.
    pub fn best_boards(&self) -> Vec<&Coh2Board> {
        let mut boards: Vec<_> = self.coh2_boards.iter().collect();
        boards.sort_by_key(|b| std::cmp::Reverse((b.rank, b.best_rank, b.wins)));
        boards
    }
}

/// One line of the site's leaderboard.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct SiteRow {
    pub position: u32,
    pub name: String,
    pub faction: String,
    pub elo: f64,
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    pub streak: i32,
    /// No automatch in this queue here yet: Elo and rank come from CoH2.
    pub coh2_seed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub(crate) struct SiteBoard {
    pub rows: Vec<SiteRow>,
}

/// `server`'s rows, then the players only the site knows, `limit` in all. A server that has
/// rated nobody, or did not answer, leaves the whole board to the site.
pub(crate) fn merged(server: &[LadderStanding], site: &[SiteRow], mode: TeamSize, limit: usize) -> Vec<LadderStanding> {
    let known = |name: &str| server.iter().any(|row| row.name.eq_ignore_ascii_case(name));
    let site = site.iter().filter(|row| server.is_empty() || row.coh2_seed && !known(&row.name));
    let more = site.map(|row| LadderStanding {
        position: row.position,
        name: row.name.clone(),
        faction: row.faction.clone(),
        mode,
        elo: row.elo,
        rank: row.rank,
        wins: row.wins,
        losses: row.losses,
        streak: row.streak,
    });
    server.iter().cloned().chain(more).take(limit).collect()
}

/// Nobody is on a server's board without a finished automatch: such a row is a CoH2 rank.
pub(crate) fn from_coh2(row: &LadderStanding) -> bool {
    row.wins + row.losses == 0
}

/// What `row` says under "Record".
pub(crate) fn record_label(row: &LadderStanding) -> String {
    if from_coh2(row) { "from CoH2".into() } else { format!("{}W {}L", row.wins, row.losses) }
}

/// `1v1  |  Langreskaya  |  as USF`.
pub(crate) fn coh2_match_title(m: &Coh2Match) -> String {
    format!("{}  |  {}  |  as {}", m.mode, clip_chars(&m.map_name, 24), m.army)
}

/// The board last asked for. A later question replaces it.
#[derive(Default)]
pub(crate) struct BoardAsk {
    waiting: Option<Ask<SiteBoard>>,
    /// The answer to the newest question.
    pub rows: Vec<SiteRow>,
}

impl BoardAsk {
    pub fn ask(&mut self, origin: Option<&str>, mode: TeamSize, faction: Option<&str>, search: &str, limit: usize) {
        self.rows.clear();
        self.waiting = origin.and_then(|origin| {
            let mut url = format!("{origin}/api/ladder?mode={}&limit={limit}", mode.label());
            for (key, value) in [("faction", faction.unwrap_or_default()), ("search", search)] {
                if !value.is_empty() {
                    url.push_str(&format!("&{key}={}", encode_uri_component(value)));
                }
            }
            Ask::get(url)
        });
    }

    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// `true` when an answer came in.
    pub fn poll(&mut self) -> bool {
        let Some(answer) = self.waiting.as_mut().and_then(Ask::poll) else { return false };
        self.waiting = None;
        self.rows = answer.unwrap_or_default().rows;
        true
    }
}

/// What the site said, and is being asked. Part of [`OnlineState`].
#[derive(Default)]
pub(crate) struct SiteLadder {
    /// Ask this site instead of the one the build names.
    pub origin: Option<String>,
    /// The leaderboards panel's board: every army.
    pub board: BoardAsk,
    /// The automatch panel's board: one army.
    pub army_board: BoardAsk,
    own: Option<Ask<Career>>,
    /// The local player.
    pub career: Option<Career>,
    asking: Vec<(String, Ask<Career>)>,
    /// Others who were looked at, by lower-case name. `None`: the site did not say.
    others: BTreeMap<String, Option<Career>>,
    /// When the site last gave no answer about a player.
    failed: BTreeMap<String, Instant>,
    /// The matches `poz2-server` keeps of the player looked at last.
    server_matches: Option<(String, Vec<SiteMatch>)>,
    /// Counts the answers, so that who shows them can tell when there is news.
    pub news: u32,
}

impl SiteLadder {
    pub fn origin(&self) -> Option<String> {
        self.origin.clone().or_else(community_origin)
    }

    /// Ask for the local player's record, by the key of this installation.
    pub fn ask_own(&mut self, lobby: &LobbyState) {
        if self.own.is_none()
            && let Some((origin, key)) = self.origin().zip(lobby.pubkey_hex())
        {
            self.own = Ask::get(career_of_key(&origin, &key));
        }
    }

    /// What is known about the player called `name`.
    pub fn career_of(&self, name: &str, lobby: &LobbyState) -> Option<&Career> {
        if is_me(name, lobby) && self.career.is_some() {
            return self.career.as_ref();
        }
        self.others.get(&name.trim().to_lowercase())?.as_ref()
    }

    /// Ask about the player called `name`, unless the site has told, or failed to a moment ago.
    pub fn want(&mut self, name: &str, lobby: &LobbyState) {
        if is_me(name, lobby) && self.career.is_some() {
            return;
        }
        let key = name.trim().to_lowercase();
        let known = match self.others.get(&key) {
            Some(Some(_)) => true,
            Some(None) => self.failed.get(&key).is_none_or(|at| at.elapsed() < ASK_AGAIN),
            None => false,
        };
        // Whoever wants to know asks every frame; a full room takes its turn.
        if !known && self.asking.len() < ASKS_AT_ONCE {
            self.ask_about(name);
        }
    }

    fn ask_about(&mut self, name: &str) {
        let key = name.trim().to_lowercase();
        if key.is_empty() || self.is_asking(name) {
            return;
        }
        match self.origin().and_then(|origin| Ask::get(career_of_name(&origin, name))) {
            Some(ask) => self.asking.push((key, ask)),
            None => {
                self.failed.insert(key.clone(), Instant::now());
                self.others.entry(key).or_insert(None);
            }
        }
    }

    /// The answer about the player called `name` is on its way.
    pub fn is_asking(&self, name: &str) -> bool {
        let key = name.trim().to_lowercase();
        self.asking.iter().any(|(asked, _)| *asked == key)
    }

    /// `poz2-server` listed the matches of the player called `name`.
    pub fn server_listed(&mut self, name: &str, rows: &[MatchRecord], catalog: &[MapCatalogEntry]) {
        let rows = rows.iter().map(|record| SiteMatch::from_record(record, catalog)).collect();
        self.server_matches = Some((name.trim().to_lowercase(), rows));
        self.news += 1;
    }

    /// The finished automatches of the player called `name`, newest first: the site's list, or
    /// the server's where the site has none.
    pub fn matches_of(&self, name: &str, lobby: &LobbyState) -> &[SiteMatch] {
        let career = self.career_of(name, lobby).map(|c| c.matches.as_slice()).filter(|m| !m.is_empty());
        let key = name.trim().to_lowercase();
        let server = self.server_matches.as_ref().filter(|(of, _)| *of == key).map(|(_, rows)| rows.as_slice());
        career.or(server).unwrap_or_default()
    }

    /// Ask again about the player called `name`. What is known of them stays until the answer.
    pub fn refresh(&mut self, name: &str, lobby: &LobbyState) {
        if is_me(name, lobby) && self.career.is_some() {
            return self.ask_own(lobby);
        }
        self.ask_about(name);
    }

    /// The local player's record in `mode` with `faction`'s army, for a player without a rating here.
    pub fn own_board(&self, mode: TeamSize, faction: &str) -> Option<&Coh2Board> {
        self.career.as_ref()?.board(mode, faction)
    }
}

fn is_me(name: &str, lobby: &LobbyState) -> bool {
    name.trim().eq_ignore_ascii_case(lobby.player_name.trim())
}

pub(crate) fn career_of_key(origin: &str, pubkey_hex: &str) -> String {
    format!("{origin}/api/ladder/player?pubkey={pubkey_hex}&limit={CAREER_MATCHES}")
}

pub(crate) fn career_of_name(origin: &str, name: &str) -> String {
    format!("{origin}/api/ladder/player?name={}&limit={CAREER_MATCHES}", encode_uri_component(name.trim()))
}

/// Take in what the site answered.
pub(crate) fn poll_site(online: &mut OnlineState) {
    if online.site.board.poll() {
        crate::party_and_ladder::merge_board(online);
    }
    online.site.army_board.poll();
    if let Some(answer) = online.site.own.as_mut().and_then(Ask::poll) {
        online.site.own = None;
        // A site that does not answer now said nothing about what it said before.
        if answer.is_some() {
            online.site.career = answer;
            online.site.news += 1;
        }
    }
    let site = &mut online.site;
    let mut answers = Vec::new();
    site.asking.retain_mut(|(key, ask)| match ask.poll() {
        Some(answer) => {
            answers.push((std::mem::take(key), answer));
            false
        }
        None => true,
    });
    for (key, answer) in answers {
        if answer.is_some() {
            site.failed.remove(&key);
        } else {
            site.failed.insert(key.clone(), Instant::now());
        }
        // No answer now says nothing about an earlier one.
        if answer.is_some() || !site.others.contains_key(&key) {
            site.others.insert(key, answer);
        }
        site.news += 1;
    }
}

#[cfg(test)]
#[path = "site_ladder_tests.rs"]
pub(crate) mod tests;
