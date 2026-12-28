//! Which battle tickers the viewer reads.

use crate::{FogPov, pov_team};
use poz2_sim::{BattleTicker, PlayerId, SimWorld, TeamId};

/// "TO THE BREN RACK" and its like: the squad walking off says as much, and the words hung over
/// it for nothing.
fn walks_to_a_rack(t: &BattleTicker) -> bool {
    t.text.starts_with("TO THE ") && t.text.ends_with(" RACK")
}

/// Words that shout what the picture already shows: a shell glancing off, a hedge going over, a
/// house on fire. They made the battlefield read like a comic, so none of them is drawn. What
/// stays is what cannot be seen: a broken engine, a weapon left behind, experience, a refusal.
const NARRATION: &[&str] = &[
    "SCRAPE", "DEFLECTED", "REAR PEN", "SIDE PEN", "CRITICAL HIT", "CRUSHED", "RAMMED", "DIRECT HIT",
    "HEDGEROW CRUSHED", "HEDGEROW BREACHED", "S-MINE", "TELLER MINE", "DEMOLITION", "SQUAD WIPED",
    "DESTROYED", "WEAPON DESTROYED", "DEFENSE DESTROYED", "BRIDGE DESTROYED", "ICE SHATTERED", "ICE GAVE WAY",
    "SUNK", "SMOKING", "BUILDING ON FIRE", "FIRE BURNT OUT", "PASSENGERS EJECTED", "SMOKE DISCHARGERS",
    "STUNNED", "EMBARKED", "PIERCING SHOT",
];

fn narrates(text: &str) -> bool {
    let words = text.trim_end_matches('!');
    NARRATION.contains(&words) || words.ends_with(" DETONATED") || words.ends_with(" SHOT DOWN")
}

/// The words as drawn: no exclamation marks.
pub(crate) fn plain_words(text: &str) -> &str {
    text.trim_end_matches('!')
}

/// Words over a mine or a trap being laid. Only the side that lays it may read them, however
/// well the other side sees the ground: they would mark the spot for it.
fn lays_a_trap(t: &BattleTicker) -> bool {
    let words = plain_words(&t.text);
    let mine = words.strip_suffix(" COMPLETE").is_some_and(|what| {
        let what = what.to_ascii_uppercase();
        what.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| matches!(w, "MINE" | "MINES" | "MINEFIELD" | "TRAP"))
            && !what.contains("TANK TRAP")
    });
    mine || matches!(words, "TRAP SET" | "BOOBY TRAP" | "FLARE TRAP" | "TRIPWIRE FLARE SET")
}

/// The side whose trap ticker `t` stands over: who ordered it, else who owns the mine there,
/// else the nearest squad's.
fn trap_side(world: &SimWorld, t: &BattleTicker) -> Option<TeamId> {
    let d2 = |x: f32, z: f32| (x - t.x).powi(2) + (z - t.z).powi(2);
    t.issued_by
        .and_then(|p| world.players.get(usize::from(p)))
        .map(|p| p.team)
        .or_else(|| {
            let mine = world.field_defenses.iter().find(|d| d.kind.is_mine() && d2(d.x, d.z) < 1.0);
            mine.map(|d| d.team)
        })
        .or_else(|| {
            let near = world.squads.values().filter(|s| s.models > 0);
            near.min_by(|a, b| d2(a.x, a.z).total_cmp(&d2(b.x, b.z))).map(|s| s.team)
        })
}

/// Whether the viewer reads ticker `t` (BUG-293): what the viewed team sees, the
/// construction experience of any base building, and the answer to the local player's own
/// order wherever it was aimed.
pub(crate) fn ticker_readable(world: &SimWorld, t: &BattleTicker, pov: FogPov, pid: PlayerId) -> bool {
    if walks_to_a_rack(t) || narrates(&t.text) {
        return false;
    }
    let Some(team) = pov_team(pov) else { return true };
    if lays_a_trap(t) && trap_side(world, t) != Some(team) {
        return false;
    }
    if world.players.get(pid as usize).is_some_and(|p| p.team == team) {
        world.ticker_visible_to_player(t, pid)
    } else {
        world.ticker_visible_to_team(t, team)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::{Faction, FieldDefenseKind, SquadRole, TickerKind};

    fn said(world: &mut SimWorld, text: &str, x: f32, z: f32) -> BattleTicker {
        let t = BattleTicker {
            id: 7,
            x,
            z,
            text: text.into(),
            kind: TickerKind::Bounce,
            remaining_secs: 1.0,
            always_visible_through_fow: false,
            issued_by: None,
        };
        world.tickers.push(t.clone());
        t
    }

    #[test]
    fn the_battlefield_does_not_shout_what_the_eye_sees() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        for text in ["SCRAPE!", "DEFLECTED!", "DEFLECTED", "REAR PEN!", "RAMMED!", "M20 MINE DETONATED!", "JU 87 SHOT DOWN!"] {
            let t = said(&mut w, text, 0.0, 0.0);
            assert!(!ticker_readable(&w, &t, FogPov::ObserverAll, 0), "{text}");
        }
        for text in ["ENGINE DAMAGED!", "+40 XP", "WEAPON ABANDONED!", "TARGET OUT OF RANGE"] {
            let t = said(&mut w, text, 0.0, 0.0);
            assert!(ticker_readable(&w, &t, FogPov::ObserverAll, 0), "{text}");
        }
        assert_eq!(plain_words("ENGINE DAMAGED!"), "ENGINE DAMAGED");
    }

    #[test]
    fn an_enemy_reads_nothing_over_a_mine_being_laid() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        // Both sides stand by the spot, so both see the ground.
        for (pid, x) in [(0, 2.0), (1, 9.0)] {
            let id = w.spawn_squad(pid, SquadRole::Pioneer).unwrap();
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (x, 0.0);
        }
        w.step();
        for kind in [FieldDefenseKind::LandMine, FieldDefenseKind::TellerMine, FieldDefenseKind::SMineField] {
            for faction in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
                let words = format!("{} COMPLETE!", kind.display_name(faction));
                let t = said(&mut w, &words, 0.0, 0.0);
                assert!(ticker_readable(&w, &t, FogPov::Team0Blue, 0), "{words}: his own");
                assert!(!ticker_readable(&w, &t, FogPov::Team1Red, 1), "{words}: the enemy's");
            }
        }
        let wall = said(&mut w, "SANDBAGS COMPLETE!", 0.0, 0.0);
        assert!(ticker_readable(&w, &wall, FogPov::Team1Red, 1), "a wall is no secret");
    }
}
