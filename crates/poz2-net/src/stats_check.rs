//! Who may play together by the stats their games loaded
//! ([`ArmyStatsDb::content_hash`](poz2_sim::ArmyStatsDb::content_hash)).
//!
//! Lockstep needs equal stats everywhere, so a LAN lobby and a custom session turn a player
//! with other stats than their host's away at the door, not at the first desync. A ranked
//! server asks for the unmodified retail stats ([`OFFICIAL_VANILLA_STATS_HASH`]).
//!
//! An empty hash means "not known": a game from before v0.92, or one with no CoH2 install.
//! Lobbies let it in as before; a server that asks for certain stats does not.
//!
//! A hash is what the other program says about itself. This keeps broken installs, other
//! patches and edited files out. It does not stop somebody who changes the program.

use poz2_sim::stats_hash::{OFFICIAL_VANILLA_STATS_HASH, is_official, short_hash};

/// What a ranked server tells a player whose stats are not the ones it asks for.
pub const RANKED_STATS_REFUSAL: &str =
    "Ranked Automatch requires unmodified retail CoH2 stats (verify your CoH2 install or disable local edits).";

/// A hash as another machine sent it: lower case, printable and no longer than a real one.
pub(crate) fn clean_hash(text: &str) -> String {
    text.trim().chars().filter(char::is_ascii_graphic).take(64).collect::<String>().to_ascii_lowercase()
}

/// Whether two games may share a match: the same stats, or one of them unknown.
pub fn stats_agree(a: &str, b: &str) -> bool {
    a.is_empty() || b.is_empty() || a.eq_ignore_ascii_case(b)
}

/// `1a2b3c4d`, and whether that is the retail game.
fn name_stats(hash: &str) -> String {
    let short = short_hash(hash);
    if is_official(hash) { format!("{short} (unmodified retail)") } else { format!("{short} (not the retail ones)") }
}

/// Why a player whose stats hash to `yours` may not join a host whose stats hash to `host`,
/// or `None`.
pub fn stats_conflict(host: &str, yours: &str) -> Option<String> {
    if stats_agree(host, yours) {
        return None;
    }
    let fix = match (is_official(host), is_official(yours)) {
        (true, _) => "Verify your game files in Steam and turn your local stat edits off, then join again.",
        (_, true) => "The host has to verify the game files in Steam or turn local stat edits off.",
        _ => "Both of you: verify the game files in Steam and use the same local stat edits, or none.",
    };
    Some(format!(
        "stats mismatch: the host's unit stats are {}, yours are {}. A corrupted AttribArchive.sga, a different \
         CoH2 patch or local stat edits that are not the same on both sides cause this. {fix}",
        name_stats(host),
        name_stats(yours)
    ))
}

/// Why a server that asks for the stats `expected` turns `hash` away, or `None`. Without
/// `expected` it takes everybody.
pub fn ranked_stats_refusal(expected: Option<&str>, hash: &str) -> Option<String> {
    let expected = expected?;
    (!hash.eq_ignore_ascii_case(expected)).then(|| RANKED_STATS_REFUSAL.to_string())
}

/// Whether a lobby with these mods and stats needs the "Non-standard stats" warning: no mod
/// explains why they are not the retail ones.
pub fn stats_are_non_standard(mods: &crate::ModSet, stats_hash: &str) -> bool {
    mods.is_vanilla() && !stats_hash.is_empty() && !stats_hash.eq_ignore_ascii_case(OFFICIAL_VANILLA_STATS_HASH)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITED: &str = "deadbeef00000000000000000000000000000000000000000000000000000000";
    const OTHER: &str = "cafe000100000000000000000000000000000000000000000000000000000000";

    #[test]
    fn only_two_known_and_different_hashes_conflict() {
        assert_eq!(stats_conflict(EDITED, EDITED), None);
        assert_eq!(stats_conflict(EDITED, &EDITED.to_uppercase()), None);
        assert_eq!(stats_conflict("", EDITED), None);
        assert_eq!(stats_conflict(EDITED, ""), None);
        assert!(stats_conflict(EDITED, OTHER).is_some());
    }

    #[test]
    fn the_message_shows_both_hashes_and_says_who_has_to_act() {
        let mine = stats_conflict(OFFICIAL_VANILLA_STATS_HASH, EDITED).unwrap();
        assert!(mine.contains(&format!("{} (unmodified retail)", &OFFICIAL_VANILLA_STATS_HASH[..8])), "{mine}");
        assert!(mine.contains("yours are deadbeef (not the retail ones)"), "{mine}");
        for cause in ["AttribArchive.sga", "CoH2 patch", "local stat edits", "Verify your game files"] {
            assert!(mine.contains(cause), "{mine}");
        }
        assert!(stats_conflict(EDITED, OFFICIAL_VANILLA_STATS_HASH).unwrap().contains("The host has to verify"));
        assert!(stats_conflict(EDITED, OTHER).unwrap().contains("Both of you"));
    }

    #[test]
    fn a_ranked_server_takes_only_the_stats_it_asks_for() {
        assert_eq!(ranked_stats_refusal(None, EDITED), None);
        assert_eq!(ranked_stats_refusal(None, ""), None);
        let official = Some(OFFICIAL_VANILLA_STATS_HASH);
        assert_eq!(ranked_stats_refusal(official, OFFICIAL_VANILLA_STATS_HASH), None);
        for bad in [EDITED, "", "c9a646cd"] {
            assert_eq!(ranked_stats_refusal(official, bad).as_deref(), Some(RANKED_STATS_REFUSAL));
        }
    }

    #[test]
    fn mods_explain_other_stats() {
        let vanilla = crate::ModSet::default();
        assert!(stats_are_non_standard(&vanilla, EDITED));
        assert!(!stats_are_non_standard(&vanilla, OFFICIAL_VANILLA_STATS_HASH));
        assert!(!stats_are_non_standard(&vanilla, ""));
        let modded = crate::ModSet { active_mods: vec!["big-guns@1.0.0".into()], mod_set_hash: "ab".into() };
        assert!(!stats_are_non_standard(&modded, EDITED));
    }

    #[test]
    fn hashes_from_another_machine_are_cut_to_plain_text() {
        assert_eq!(clean_hash(&format!(" {}\n", EDITED.to_uppercase())), EDITED);
        assert_eq!(clean_hash(&"x\u{202e}\u{7}".repeat(500)), "x".repeat(64));
        assert_eq!(clean_hash(" \n"), "");
    }
}
