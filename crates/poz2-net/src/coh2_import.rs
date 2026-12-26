//! Reading a player's CoH2 standings from Relic's public `GetPersonalStat` answer.
//!
//! Whoever links a Steam account starts here with a rating that reflects their play there.
//! This module only reads the JSON; it fetches nothing.

use anyhow::Context;
use serde::Deserialize;

/// Where a player stands in CoH2, over the automatch boards against people.
#[derive(Debug, Clone, PartialEq)]
pub struct Coh2Standings {
    /// The Steam name Relic has on file.
    pub alias: String,
    pub steam_id: Option<String>,
    /// Highest rank level on any board, `1..=20`. `None` before the placement games.
    pub best_rank: Option<u8>,
    /// Best place on any board (1 is the top).
    pub best_position: Option<u32>,
    pub wins: u32,
    pub losses: u32,
    /// `wins / games`, `0.0` without games.
    pub winrate: f64,
    /// The longest running streak of any board: positive for wins, negative for losses.
    pub streak: i32,
    /// What [`rank_to_seed_elo`] makes of [`Self::best_rank`].
    pub seed_elo: Option<f64>,
}

/// The rating a CoH2 rank level starts with here, matching [`crate::rank_from_elo`] and
/// `poz2-web`: rank 1 is 760, rank 5 is 1000, rank 14 is 1540, rank 20 is 1900.
pub fn rank_to_seed_elo(level: u8) -> f64 {
    760.0 + 60.0 * f64::from(level.clamp(1, 20) - 1)
}

/// Relic's boards for automatch against people: 1v1 to 4v4 per army, the arranged teams, and
/// the British ones, which came later. The rest are custom games and games against the AI.
fn counts(leaderboard_id: i64) -> bool {
    matches!(leaderboard_id, 4..=25 | 51..=54)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    result: Option<Status>,
    #[serde(default)]
    stat_groups: Vec<StatGroup>,
    #[serde(default)]
    leaderboard_stats: Vec<BoardStat>,
}

#[derive(Deserialize)]
struct Status {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct StatGroup {
    #[serde(default)]
    members: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    #[serde(default)]
    alias: String,
    /// `/steam/<id>`.
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct BoardStat {
    leaderboard_id: i64,
    /// `-1` while unranked, like [`Self::ranklevel`].
    #[serde(default)]
    rank: i64,
    #[serde(default)]
    ranklevel: i64,
    #[serde(default)]
    wins: i64,
    #[serde(default)]
    losses: i64,
    #[serde(default)]
    streak: i64,
}

/// Read a `GetPersonalStat` answer about one player.
pub fn parse_relic_personal_stat(json: &str) -> anyhow::Result<Coh2Standings> {
    let answer: Answer = serde_json::from_str(json).context("this is not a GetPersonalStat answer")?;
    if let Some(status) = answer.result.filter(|status| status.code != 0) {
        anyhow::bail!("Relic refused the request: {} ({})", status.message, status.code);
    }
    // The player alone is one of the groups; the others are the teams they played in.
    let member = answer
        .stat_groups
        .iter()
        .filter(|group| !group.members.is_empty())
        .min_by_key(|group| group.members.len())
        .filter(|group| group.members.len() == 1)
        .map(|group| &group.members[0])
        .context("the answer names no player")?;
    let boards = || answer.leaderboard_stats.iter().filter(|stat| counts(stat.leaderboard_id));
    let total = |of: fn(&BoardStat) -> i64| -> u32 {
        let sum = boards().map(|stat| of(stat).max(0)).fold(0i64, i64::saturating_add);
        u32::try_from(sum).unwrap_or(u32::MAX)
    };
    let (wins, losses) = (total(|stat| stat.wins), total(|stat| stat.losses));
    let games = f64::from(wins) + f64::from(losses);
    let best_rank = boards().map(|stat| stat.ranklevel).filter(|level| *level > 0).max().map(|level| level.min(20) as u8);
    let streak = boards().map(|stat| stat.streak).max_by_key(|streak| streak.unsigned_abs()).unwrap_or(0);
    Ok(Coh2Standings {
        alias: member.alias.trim().to_string(),
        steam_id: member.name.strip_prefix("/steam/").map(str::to_string),
        best_rank,
        best_position: boards().filter_map(|stat| u32::try_from(stat.rank).ok()).filter(|rank| *rank > 0).min(),
        wins,
        losses,
        winrate: if games > 0.0 { f64::from(wins) / games } else { 0.0 },
        streak: streak.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        seed_elo: best_rank.map(rank_to_seed_elo),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of a real answer, about nobody: an arranged team, a ranked board, a board in
    /// placement, a British one, and an AI board that must not count.
    const VETERAN: &str = r#"{
        "result": {"code": 0, "message": "SUCCESS"},
        "statGroups": [
            {"id": 11, "name": "", "type": 2, "members": [
                {"profile_id": 1, "name": "/steam/00000000000000001", "alias": "Test Veteran", "personal_statgroup_id": 10, "xp": 9, "level": 300, "leaderboardregion_id": 0, "country": "xx"},
                {"profile_id": 2, "name": "/steam/00000000000000002", "alias": "Test Friend", "personal_statgroup_id": 12, "xp": 9, "level": 300, "leaderboardregion_id": 0, "country": "xx"}
            ]},
            {"id": 10, "name": "", "type": 1, "members": [
                {"profile_id": 1, "name": "/steam/00000000000000001", "alias": "Test Veteran", "personal_statgroup_id": 10, "xp": 9, "level": 300, "leaderboardregion_id": 0, "country": "xx"}
            ]}
        ],
        "leaderboardStats": [
            {"statGroup_id": 10, "leaderboard_id": 4, "wins": 60, "losses": 40, "streak": 3, "disputes": 0, "drops": 1, "rank": 812, "rankTotal": 4000, "regionRank": -1, "ranklevel": 13, "lastMatchDate": 1700000000},
            {"statGroup_id": 10, "leaderboard_id": 5, "wins": 4, "losses": 2, "streak": -2, "disputes": 0, "drops": 0, "rank": -1, "rankTotal": -1, "regionRank": -1, "ranklevel": -1, "lastMatchDate": 1700000000},
            {"statGroup_id": 10, "leaderboard_id": 52, "wins": 16, "losses": 8, "streak": -5, "disputes": 0, "drops": 0, "rank": 95, "rankTotal": 3000, "regionRank": -1, "ranklevel": 15, "lastMatchDate": 1700000000},
            {"statGroup_id": 10, "leaderboard_id": 30, "wins": 900, "losses": 0, "streak": 900, "disputes": 0, "drops": 0, "rank": 1, "rankTotal": 9000, "regionRank": -1, "ranklevel": 20, "lastMatchDate": 1700000000}
        ]
    }"#;

    #[test]
    fn a_veteran_brings_their_best_rank_and_record() {
        let stats = parse_relic_personal_stat(VETERAN).unwrap();
        assert_eq!(stats.alias, "Test Veteran");
        assert_eq!(stats.steam_id.as_deref(), Some("00000000000000001"));
        assert_eq!((stats.best_rank, stats.best_position), (Some(15), Some(95)));
        assert_eq!((stats.wins, stats.losses), (80, 50));
        assert!((stats.winrate - 80.0 / 130.0).abs() < 1e-9);
        assert_eq!(stats.streak, -5);
        assert_eq!(stats.seed_elo, Some(1600.0));
    }

    #[test]
    fn a_player_without_ranked_games_brings_no_rating() {
        let json = r#"{"result":{"code":0,"message":"SUCCESS"},
            "statGroups":[{"id":1,"type":1,"members":[{"alias":"Fresh","name":"/steam/00000000000000003"}]}],
            "leaderboardStats":[]}"#;
        let stats = parse_relic_personal_stat(json).unwrap();
        assert_eq!((stats.best_rank, stats.seed_elo, stats.winrate), (None, None, 0.0));
        let placing = json.replace(
            "\"leaderboardStats\":[]",
            r#""leaderboardStats":[{"leaderboard_id":8,"wins":3,"losses":1,"streak":1,"rank":-1,"ranklevel":-1}]"#,
        );
        let stats = parse_relic_personal_stat(&placing).unwrap();
        assert_eq!((stats.best_rank, stats.best_position, stats.wins, stats.streak), (None, None, 3, 1));
    }

    #[test]
    fn refusals_and_nonsense_are_errors() {
        let refused = r#"{"result":{"code":5,"message":"UNREGISTERED_PROFILE_NAME"}}"#;
        assert!(parse_relic_personal_stat(refused).unwrap_err().to_string().contains("UNREGISTERED_PROFILE_NAME"));
        for bad in ["", "[]", "<html>", r#"{"result":{"code":0,"message":"SUCCESS"}}"#] {
            assert!(parse_relic_personal_stat(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn seed_ratings_rise_with_rank_and_match_ladder_levels() {
        assert_eq!(rank_to_seed_elo(5), crate::ELO_START);
        for level in 1..=20u8 {
            assert!(rank_to_seed_elo(level) >= rank_to_seed_elo(level.saturating_sub(1)));
            assert_eq!(crate::rank_from_elo(rank_to_seed_elo(level)), level);
        }
        assert_eq!((rank_to_seed_elo(0), rank_to_seed_elo(14), rank_to_seed_elo(200)), (760.0, 1540.0, 1900.0));
    }
}
