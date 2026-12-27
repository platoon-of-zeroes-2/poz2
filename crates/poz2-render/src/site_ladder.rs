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

use poz2_net::{LadderStanding, TeamSize, normalize_faction};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::bug_report::encode_uri_component;
use crate::lobby::LobbyState;
use crate::lobby::online::OnlineState;
use crate::lobby::profile_setup::community_origin;
use crate::postgame::clip_chars;

/// No answer is longer than this.
const ANSWER_LIMIT: u64 = 256 * 1024;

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
    asking: Option<(String, Ask<Career>)>,
    /// Others who were looked at, by lower-case name. `None`: the site did not say.
    others: BTreeMap<String, Option<Career>>,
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

    /// Ask about the player called `name`, unless the site was asked before.
    pub fn want(&mut self, name: &str, lobby: &LobbyState) {
        if is_me(name, lobby) && self.career.is_some() {
            return;
        }
        let key = name.trim().to_lowercase();
        if key.is_empty() || self.others.contains_key(&key) || self.asking.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        match self.origin().and_then(|origin| Ask::get(career_of_name(&origin, name))) {
            Some(ask) => self.asking = Some((key, ask)),
            None => {
                self.others.insert(key, None);
            }
        }
    }

    /// Ask again about the player called `name`.
    pub fn refresh(&mut self, name: &str, lobby: &LobbyState) {
        self.others.remove(&name.trim().to_lowercase());
        self.want(name, lobby);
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
    format!("{origin}/api/ladder/player?pubkey={pubkey_hex}&limit=5")
}

pub(crate) fn career_of_name(origin: &str, name: &str) -> String {
    format!("{origin}/api/ladder/player?name={}&limit=5", encode_uri_component(name.trim()))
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
        }
    }
    if let Some(answer) = online.site.asking.as_mut().and_then(|(_, ask)| ask.poll())
        && let Some((key, _)) = online.site.asking.take()
    {
        online.site.others.insert(key, answer);
    }
}

#[cfg(test)]
#[path = "site_ladder_tests.rs"]
pub(crate) mod tests;
