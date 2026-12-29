//! Which battle tickers the viewer reads.

use crate::{FogPov, pov_team};
use poz2_sim::abilities::radio_beacons::BEACON_LIMIT_MESSAGE;
use poz2_sim::construction::retail_constructions::MINE_TREADS_DESTROYED_TICKER;
use poz2_sim::construction::resource_caches::CacheSiteBlock;
use poz2_sim::{BattleTicker, DoctrineTargetBlock, PlayerId, SimWorld, TerritoryBlock, TickerKind, VehicleCritical};

/// #92: what a ticker is for. The simulation's [`TickerKind`] is only its colour, so this is
/// the one place that reads the words. Four classes are drawn over the battlefield; whatever is
/// not known here is chatter ("LMG 42 EQUIPPED", "CAMOUFLAGE ON"), which the picture, the card
/// or the event feed already tells, and is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TickerClass {
    /// A broken engine, gun or crew: nothing on the hull shows it.
    VehicleCritical,
    /// "+40 XP".
    Experience,
    /// Why the player's order was not carried out.
    Refusal,
    /// What a wreck paid out.
    Salvage,
    Chatter,
}

const VEHICLE_CRITICALS: [VehicleCritical; 6] = [
    VehicleCritical::EngineDamaged,
    VehicleCritical::EngineDestroyed,
    VehicleCritical::MainGunDestroyed,
    VehicleCritical::OpticsDamaged,
    VehicleCritical::CrewShocked,
    VehicleCritical::Abandoned,
];

/// A mine's lighter engine critical, worded in place by the simulation.
const ENGINE_DEBUFFED: &str = "ENGINE DEBUFFED";
const SALVAGED: &str = "SALVAGED ";

/// Refusals the simulation words in place; the rest come from its own block enums.
const REFUSALS: [&str; 22] = [
    "TARGET OUT OF RANGE",
    "TOO CLOSE: MINIMUM RANGE",
    "CANNOT BUILD HERE",
    "CANNOT ATTACK GROUND",
    "MUST BE IN SUPPLIED TERRITORY",
    "VEHICLE MUST BE STOPPED",
    "REQUIRES COMMANDER UPGRADE",
    "ONLY ONE SUPER-HEAVY TANK",
    "ALL THREE HEADQUARTERS NEEDED",
    "RECHARGING",
    "POPULATION CAP REACHED",
    "NOT ENOUGH MANPOWER",
    "FIGHTING POSITION FULL",
    "DOORS WIRED SHUT",
    "NOBODY IS RETREATING",
    "NO SPOTTER IN RANGE",
    "NO ENEMY ARTILLERY",
    "NO ENEMY VEHICLE",
    "NO DAMAGE TO REPAIR",
    "sWS TRUCK STILL AT WORK",
    "CAN'T REACH THE RACK",
    BEACON_LIMIT_MESSAGE,
];

fn is_vehicle_critical(words: &str) -> bool {
    VEHICLE_CRITICALS.iter().any(|c| plain_words(c.ticker_text()) == words)
        || words == plain_words(MINE_TREADS_DESTROYED_TICKER)
        || words == ENGINE_DEBUFFED
}

fn is_refusal(words: &str) -> bool {
    use {CacheSiteBlock as C, DoctrineTargetBlock as D, TerritoryBlock as T};
    let is = |text: &str| plain_words(text) == words;
    // "NEEDS A TANK", "NEEDS INFANTRY WITH A FREE WEAPON SLOT".
    words.starts_with("NEEDS ")
        || REFUSALS.contains(&words)
        || [D::FogOfWar, D::BaseSector].iter().any(|b| is(b.ticker_text()))
        || [C::NoPoint, C::VictoryPoint, C::ResourcePoint, C::NotOwned, C::NotSupplied, C::Occupied]
            .iter()
            .any(|b| is(b.ticker_text()))
        || [T::NotInBase, T::NotFriendly, T::InsideBase, T::OnIce].iter().any(|b| is(b.text()))
}

fn is_experience(words: &str) -> bool {
    words.strip_prefix('+').and_then(|w| w.strip_suffix(" XP")).is_some_and(|n| n.parse::<u32>().is_ok())
}

pub(crate) fn classify(t: &BattleTicker) -> TickerClass {
    let words = plain_words(&t.text);
    match t.kind {
        TickerKind::Critical if is_vehicle_critical(words) => TickerClass::VehicleCritical,
        TickerKind::Xp if is_experience(words) => TickerClass::Experience,
        TickerKind::Xp if words.starts_with(SALVAGED) => TickerClass::Salvage,
        _ if is_refusal(words) => TickerClass::Refusal,
        _ => TickerClass::Chatter,
    }
}

/// The words without their exclamation marks.
fn plain_words(text: &str) -> &str {
    text.trim_end_matches('!')
}

/// The words as drawn: no exclamation marks, and a salvaged wreck as what it paid ("+20 FUEL").
pub(crate) fn drawn_words(t: &BattleTicker) -> String {
    let words = plain_words(&t.text);
    let paid = words.strip_prefix(SALVAGED).map(|sums| {
        let sums = sums.split('+').map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("0 "));
        sums.map(|s| format!("+{s}")).collect::<Vec<_>>().join(" ")
    });
    paid.filter(|p| !p.is_empty()).unwrap_or_else(|| words.to_string())
}

/// Whether the viewer reads ticker `t` (BUG-293): what the viewed team sees, the
/// construction experience of any base building, and the answer to the local player's own
/// order wherever it was aimed.
pub(crate) fn ticker_readable(world: &SimWorld, t: &BattleTicker, pov: FogPov, pid: PlayerId) -> bool {
    if classify(t) == TickerClass::Chatter {
        return false;
    }
    let Some(team) = pov_team(pov) else { return true };
    if world.players.get(pid as usize).is_some_and(|p| p.team == team) {
        world.ticker_visible_to_player(t, pid)
    } else {
        world.ticker_visible_to_team(t, team)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str, kind: TickerKind) -> BattleTicker {
        BattleTicker {
            id: 7,
            x: 0.0,
            z: 0.0,
            text: text.into(),
            kind,
            remaining_secs: 1.0,
            always_visible_through_fow: false,
            issued_by: None,
        }
    }

    /// #92: criticals, experience, refusals and salvage are drawn; the rest is not.
    #[test]
    fn only_criticals_experience_refusals_and_salvage_are_drawn() {
        use {TickerClass as C, TickerKind as K};
        let w = crate::m20_replay_tests::flat_world(5);
        let class = |text: &str, kind| {
            let t = said(text, kind);
            let class = classify(&t);
            assert_eq!(ticker_readable(&w, &t, FogPov::ObserverAll, 0), class != C::Chatter, "{text}");
            class
        };
        for c in VEHICLE_CRITICALS {
            assert_eq!(class(c.ticker_text(), K::Critical), C::VehicleCritical, "{c:?}");
        }
        assert_eq!(class(MINE_TREADS_DESTROYED_TICKER, K::Critical), C::VehicleCritical);
        assert_eq!(class("+40 XP", K::Xp), C::Experience);
        assert_eq!(class("SALVAGED +20 FUEL +5 MUN", K::Xp), C::Salvage);
        for text in REFUSALS.into_iter().chain(["NEEDS A TANK", "TARGET MUST BE VISIBLE!", "POINT MUST BE YOURS!"]) {
            assert_eq!(class(text, K::Bounce), C::Refusal, "{text}");
        }
        for (text, kind) in [
            ("LMG 42 EQUIPPED", K::Xp),
            ("VETERANCY 2!", K::Xp),
            ("Model 24 Stielhandgranate", K::Bounce),
            ("CAMOUFLAGE ON", K::Bounce),
            ("CANCELLED +50 MP", K::Bounce),
            ("ABANDONED", K::Bounce),
            ("TO THE BREN RACK", K::Bounce),
            ("KAMPFGRUPPE HQ COMPLETE!", K::Critical),
            // An enemy who reads this over a spot of ground knows where the mine lies.
            ("Tellermine COMPLETE!", K::Bounce),
            ("TRAP SET", K::Bounce),
            ("SCRAPE!", K::Bounce),
            ("REAR PEN!", K::Penetration),
            ("RAMMED!", K::Critical),
            ("JU 87 SHOT DOWN!", K::Critical),
        ] {
            assert_eq!(class(text, kind), C::Chatter, "{text}");
        }
    }

    #[test]
    fn the_words_are_drawn_plain() {
        let drawn = |text: &str| drawn_words(&said(text, TickerKind::Xp));
        assert_eq!(drawn("ENGINE DAMAGED!"), "ENGINE DAMAGED");
        assert_eq!(drawn("SALVAGED +20 FUEL +0 MUN"), "+20 FUEL");
        assert_eq!(drawn("SALVAGED +20 FUEL +5 MUN"), "+20 FUEL +5 MUN");
    }

    /// A refusal the simulation words anew would silently stop being drawn: every text of the
    /// list must still be one of its strings.
    #[test]
    fn every_refusal_is_still_worded_so_by_the_simulation() {
        fn read(dir: &std::path::Path, out: &mut String) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    read(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push_str(&std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut source = String::new();
        read(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../poz2-sim/src"), &mut source);
        for text in REFUSALS.into_iter().chain([ENGINE_DEBUFFED, SALVAGED]) {
            assert!(source.contains(&format!("\"{text}")), "{text}");
        }
    }
}
