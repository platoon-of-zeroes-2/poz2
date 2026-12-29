//! How often a squad says the same thing, from retail's own table (`data/game/speechtuning.lua`).
//!
//! Retail keeps one combat zone per fight: a hit inside it feeds the zone and says nothing, and
//! each line has a shortest time between two of its kind (#125). [`crate::voice_alerts`] uses both.

use poz2_vfs::Vfs;

/// The retail file, in the game's `Data.sga`.
const SPEECH_TUNING_PATH: &str = "data/game/speechtuning.lua";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpeechTuning {
    /// Seconds between two "we're under fire" lines (`ufw`, `min_freq`).
    pub under_fire_secs: f32,
    /// Seconds a fight outlives its last hit (`speech_combatzone_lifetime_secs`).
    pub fight_secs: f32,
    /// Metres each hit adds to the reach of a fight (`speech_combatzone_inc_per_attack`).
    pub fight_grows_m: f32,
    /// The farthest a fight reaches (`speech_combatzone_max_radius`).
    pub fight_max_m: f32,
}

impl Default for SpeechTuning {
    /// Without the game's file: only the warning tone rings then, at a pace of POZ2's own.
    fn default() -> Self {
        Self {
            under_fire_secs: 25.0, // data-driven-ok: POZ2's own pace without the game's file
            fight_secs: 10.0,      // data-driven-ok: as above
            fight_grows_m: 0.1,    // data-driven-ok: as above
            fight_max_m: 50.0,     // data-driven-ok: as above
        }
    }
}

impl SpeechTuning {
    pub(crate) fn load(vfs: &Vfs) -> Self {
        vfs.read(SPEECH_TUNING_PATH).ok().map_or_else(Self::default, |raw| Self::parse(&String::from_utf8_lossy(&raw)))
    }

    /// Read the four numbers out of the Lua text. One that is missing keeps its default.
    pub(crate) fn parse(text: &str) -> Self {
        let lines = || text.lines().map(|l| l.split("--").next().unwrap_or("").trim());
        let global = |name: &str| {
            lines().find_map(|l| l.strip_prefix(name)?.trim_start().strip_prefix('=')?.trim().trim_end_matches(';').parse().ok())
        };
        // The first row of an event is the default one; those of single characters come later.
        let min_freq = |event: &str| -> Option<f32> {
            let row = lines().find(|l| l.starts_with('{') && l.contains(&format!("\"{event}\"")))?;
            let value = row.split_once("min_freq")?.1.trim_start().strip_prefix('=')?;
            value.split([',', '}']).next()?.trim().parse().ok()
        };
        let own = Self::default();
        let positive = |v: Option<f32>, or: f32| v.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(or);
        Self {
            under_fire_secs: positive(min_freq("ufw"), own.under_fire_secs),
            fight_secs: positive(global("speech_combatzone_lifetime_secs"), own.fight_secs),
            fight_grows_m: positive(global("speech_combatzone_inc_per_attack"), own.fight_grows_m),
            fight_max_m: positive(global("speech_combatzone_max_radius"), own.fight_max_m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_read_past_its_comments_and_a_missing_number_keeps_its_default() {
        let text = "-- speech_combatzone_lifetime_secs = 1.0\nspeech_combatzone_lifetime_secs = 6.5 -- seconds\r\n\
                    event_tuning_default =\n{\n\t{ evt = \"buf\", min_freq = 2.0 },\n\
                    \t{ evt = \"ufw\", specific = true, min_freq = 21.0, low_verb = 1 }, -- under fire\n\
                    \t{ evt = \"ufw\", min_freq = 1.0 },\n}\n";
        let read = SpeechTuning::parse(text);
        let own = SpeechTuning::default();
        assert_eq!(read, SpeechTuning { under_fire_secs: 21.0, fight_secs: 6.5, ..own });
        assert_eq!(SpeechTuning::parse(""), own);
    }

    #[test]
    fn live_the_games_own_table_is_found_and_slower_than_a_shouting_match() {
        let Some(vfs) = crate::garrison_render_tests::live_vfs() else {
            eprintln!("skipped: the game is not installed");
            return;
        };
        let (live, own) = (SpeechTuning::load(&vfs), SpeechTuning::default());
        assert!(live.under_fire_secs != own.under_fire_secs && live.fight_secs != own.fight_secs, "read: {live:?}");
        assert!(live.fight_grows_m != own.fight_grows_m && live.fight_max_m != own.fight_max_m, "read: {live:?}");
        assert!(live.under_fire_secs > crate::voice_alerts::HARD_HIT_SQUAD_SECS, "{live:?}");
    }
}
