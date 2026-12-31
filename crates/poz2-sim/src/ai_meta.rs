//! Milestone 86: what an army brings to which game, and how it opens there.
//!
//! The tables are the distilled order of two sources, best first:
//!
//! * aggregates over several hundred retail replays (which commanders win and are picked how
//!   often in 2v2, 3v3 and 4v4; there were too few 1v1 games in them to say anything), and
//! * what this AI plays well: `poz2 ai-rubric --choices commanders:usf` and
//!   `--choices strategies:usf` try every one of them against the usual enemies.
//!
//! They hold nothing but catalog numbers of commanders, build orders and weights.

use super::ai_ladder::{RosterSeat, SEC, dice, strategies_for};
use crate::ai::ai_elite::Strategy;
use crate::{Faction, PlayerId, PlayerObservation, SquadRole, TeamId};

/// How big the game is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Size {
    Duel,
    Twos,
    Threes,
    Fours,
}

impl Size {
    /// By the players of the bigger side.
    pub(crate) fn of(roster: &[RosterSeat]) -> Self {
        let on = |t: TeamId| roster.iter().filter(|r| r.team == t).count();
        match roster.iter().map(|r| on(r.team)).max().unwrap_or(1) {
            0 | 1 => Self::Duel,
            2 => Self::Twos,
            3 => Self::Threes,
            _ => Self::Fours,
        }
    }
}

/// The commanders of an army: by game size, the best first, and the ones a beginner likes.
struct Bag {
    duel: &'static [u32],
    twos: &'static [u32],
    threes: &'static [u32],
    fours: &'static [u32],
    poor: &'static [u32],
}

fn bag(army: Faction) -> Bag {
    match army {
        Faction::Soviet => Bag {
            duel: &[6120, 5924, 5580, 5923, 7246],
            twos: &[5924, 6120, 5923, 7546, 7246],
            threes: &[5925, 5924, 5923, 7246, 5579],
            fours: &[5924, 6120, 5923, 5578, 5925],
            poor: &[7544, 5926, 5576],
        },
        Faction::Wehrmacht => Bag {
            duel: &[5927, 5928, 5570, 7537, 258891],
            twos: &[5927, 5928, 7537, 5570, 7554],
            threes: &[5927, 5572, 5928, 7540, 7554],
            fours: &[5927, 5570, 5928, 5572, 7540],
            poor: &[5568, 7538, 452454],
        },
        Faction::Okw => Bag {
            duel: &[257800, 186417, 452452, 186418],
            twos: &[257800, 186417, 452452, 186419],
            threes: &[186417, 257800, 452452, 186418],
            fours: &[186417, 257800, 186419, 452452],
            poor: &[450494, 259657, 259929],
        },
        Faction::UsForces => Bag {
            duel: &[186415, 186414, 261335, 452456],
            twos: &[186414, 452456, 186415, 254449],
            threes: &[186414, 452456, 186415, 254449],
            fours: &[186414, 186415, 452456, 254449],
            // The Airborne Company wins in good hands and nowhere else.
            poor: &[186413, 450479, 450482],
        },
        Faction::British => Bag {
            duel: &[450075, 452455, 450554, 450243],
            twos: &[450075, 450554, 450243, 452455],
            threes: &[450554, 450075, 450286, 450553],
            fours: &[450554, 450075, 450553, 450243],
            poor: &[450268, 450074, 450073],
        },
    }
}

/// What a commander is mostly good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Forte {
    Armour,
    Fires,
    Men,
}

fn forte(id: u32) -> Forte {
    use crate::doctrine::DoctrineKind as K;
    let Some(row) = crate::RetailCommander::by_server_id(id) else {
        return Forte::Men;
    };
    let rows = row.doctrine();
    // Tanks are in the vehicle folder, and what the table of roles does not know there passes
    // for one too: scout cars, gliders and remote-controlled bombs.
    const NO_TANK: [&str; 7] = [
        "scout",
        "car",
        "goliath",
        "glider",
        "observation",
        "halftrack",
        "truck",
    ];
    let armour = rows.iter().any(|a| {
        a.squads.iter().any(|s| {
            let stem = s.rsplit('/').next().unwrap_or(s);
            matches!(
                crate::doctrine::role_for_sbps(s),
                SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
            ) && !NO_TANK.iter().any(|w| stem.contains(w))
        })
    });
    let fires = rows
        .iter()
        .filter(|a| matches!(a.play_kind(), K::Strike | K::Overwatch))
        .count();
    if armour {
        Forte::Armour
    } else if fires >= 2 {
        Forte::Fires
    } else {
        Forte::Men
    }
}

/// The commanders `player` of `army` brings to a game with `roster`, the best first.
///
/// The seats of a team choose one after the other, and everybody can work out what those
/// before him take: nobody brings the commander of a team mate, and a second one of the same
/// kind (heavy armour, artillery and aircraft, infantry) comes after one the team still lacks,
/// if that is almost as good.
fn team_picks(roster: &[RosterSeat], player: PlayerId, army: Faction) -> Vec<u32> {
    let size = Size::of(roster);
    let ranked = |army: Faction| {
        let b = bag(army);
        match size {
            Size::Duel => b.duel,
            Size::Twos => b.twos,
            Size::Threes => b.threes,
            Size::Fours => b.fours,
        }
    };
    let Some(team) = roster.iter().find(|r| r.player == player).map(|r| r.team) else {
        return ranked(army).to_vec();
    };
    let mut taken: Vec<u32> = Vec::new();
    for seat in roster.iter().filter(|r| r.team == team) {
        let mut mine: Vec<(usize, usize, u32)> = ranked(seat.army)
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let same = taken.iter().filter(|t| forte(**t) == forte(*id)).count();
                let gone = usize::from(taken.contains(id));
                // One of the same kind loses to the next in rank, not to the one after it.
                (2 * i + 3 * same.min(2) + 200 * gone, i, *id)
            })
            .collect();
        mine.sort_unstable();
        if seat.player == player {
            return mine.into_iter().map(|m| m.2).collect();
        }
        taken.extend(mine.first().map(|m| m.2));
    }
    ranked(army).to_vec()
}

/// The commanders of `army` for this game, the best first.
pub(crate) fn commanders(obs: &PlayerObservation, army: Faction) -> Vec<u32> {
    team_picks(&obs.m85.m86.roster, obs.player_id, army)
}

/// What a beginner brings: he likes the picture on the card.
pub(crate) fn beginners_commanders(obs: &PlayerObservation, army: Faction) -> Vec<u32> {
    let mut ids = bag(army).poor.to_vec();
    if !ids.is_empty() {
        let turn = u64::from(obs.player_id) + crate::ai::ai_elite::observation_seed(obs);
        let by = (turn % ids.len() as u64) as usize;
        ids.rotate_left(by);
    }
    ids
}

// ---------------------------------------------------------------------------- build orders

/// How often a strategy is picked, by game size: `[1v1, 2v2, 3v3, 4v4]`. One with 0 is not
/// played there. In big games the retail armies end on tank destroyers and rocket artillery,
/// in small ones on whatever takes ground early. The AI does worst with the Raketenwerfer and
/// flak half-track on nine of ten maps from two against two up (33 points four against four, the
/// Walking Stuka 40), so it plays them seldom.
static LEAN: [(&str, [u32; 4]); 20] = [
    ("sov-sniper-maxim-t70", [2, 2, 2, 2]),
    ("sov-penal-scoutcar-t34", [0, 1, 1, 1]),
    ("sov-conscript-zis-su85", [2, 3, 3, 3]),
    ("sov-guards-shock-katyusha", [4, 4, 4, 4]),
    ("ost-mg42-sniper-222-p4", [2, 2, 2, 2]),
    ("ost-grenadier-pak-panther", [2, 2, 2, 2]),
    ("ost-pgren-ostwind-brummbar", [2, 2, 2, 2]),
    ("ost-bunker-control-heavy", [2, 2, 2, 2]),
    ("okw-volks-kubel-luchs", [2, 2, 2, 2]),
    ("okw-raketen-flak-jagdpanzer", [1, 1, 1, 1]),
    ("okw-obers-stuka-grind", [3, 3, 4, 4]),
    ("okw-volks-flank-schwerer", [3, 3, 2, 2]),
    ("usf-rifles-lieutenant-stuart", [3, 3, 2, 2]),
    ("usf-captain-at-scott-jackson", [3, 3, 3, 3]),
    ("usf-airborne-sherman-wolfpack", [0, 0, 1, 1]),
    ("usf-triple-rifle-bar-blitz", [3, 3, 2, 2]),
    ("ukf-carrier-vickers-aec-cromwell", [1, 1, 1, 1]),
    ("ukf-sniper-vickers-mortar-firefly", [3, 3, 3, 3]),
    ("ukf-section-sapper-6pdr-churchill", [3, 3, 3, 3]),
    ("ukf-pyrotechnics-artillery-heavy", [3, 3, 3, 3]),
];

/// [`crate::ai_ladder::Rule::FreshBooks`]: [`LEAN`] as `poz2 ai-rubric --choices strategies:okw`
/// orders them now, one against one. Every army keeps a second and a third plan; the
/// Oberkommando West's with the flak half-track wins twice as often as its others.
static LEAN_NOW: [(&str, [u32; 4]); 20] = [
    ("sov-sniper-maxim-t70", [2, 2, 2, 2]),
    ("sov-penal-scoutcar-t34", [0, 1, 1, 1]),
    ("sov-conscript-zis-su85", [3, 3, 3, 3]),
    ("sov-guards-shock-katyusha", [3, 4, 4, 4]),
    ("ost-mg42-sniper-222-p4", [1, 2, 2, 2]),
    ("ost-grenadier-pak-panther", [4, 2, 2, 2]),
    ("ost-pgren-ostwind-brummbar", [4, 2, 2, 2]),
    ("ost-bunker-control-heavy", [1, 2, 2, 2]),
    ("okw-volks-kubel-luchs", [1, 2, 2, 2]),
    ("okw-raketen-flak-jagdpanzer", [7, 1, 1, 1]),
    ("okw-obers-stuka-grind", [1, 3, 4, 4]),
    ("okw-volks-flank-schwerer", [1, 3, 2, 2]),
    ("usf-rifles-lieutenant-stuart", [2, 3, 2, 2]),
    ("usf-captain-at-scott-jackson", [4, 3, 3, 3]),
    ("usf-airborne-sherman-wolfpack", [2, 1, 1, 1]),
    ("usf-triple-rifle-bar-blitz", [1, 3, 2, 2]),
    ("ukf-carrier-vickers-aec-cromwell", [2, 1, 1, 1]),
    ("ukf-sniper-vickers-mortar-firefly", [2, 3, 3, 3]),
    ("ukf-section-sapper-6pdr-churchill", [3, 3, 3, 3]),
    ("ukf-pyrotechnics-artillery-heavy", [3, 3, 3, 3]),
];

/// Whether an enemy plays `army`.
fn faces(obs: &PlayerObservation, army: Faction) -> bool {
    obs.m85
        .m86
        .roster
        .iter()
        .any(|r| r.team != obs.team && r.army == army)
}

/// The strategies `army` plays in this game, and how often.
fn weights(
    obs: &PlayerObservation,
    army: Faction,
    fresh: bool,
) -> Vec<(&'static Strategy, u32)> {
    let size = Size::of(&obs.m85.m86.roster) as usize;
    let table = if fresh { &LEAN_NOW } else { &LEAN };
    let mut out: Vec<(&'static Strategy, u32)> = strategies_for(army)
        .iter()
        .map(|s| {
            let base = table.iter().find(|l| l.0 == s.key).map_or(1, |l| l.1[size]);
            let matchup = match s.key {
                // Sections die to a sniper with a Panzerfaust beside him, and the first
                // carrier runs into it.
                "ost-mg42-sniper-222-p4" if faces(obs, Faction::British) => 2,
                // A carrier gets behind a machine gun before anybody there has a snare.
                "ukf-carrier-vickers-aec-cromwell" if faces(obs, Faction::Wehrmacht) => 2,
                _ => 1,
            };
            (s, base * matchup)
        })
        .filter(|(_, w)| *w > 0)
        .collect();
    out.sort_by_key(|(s, w)| (std::cmp::Reverse(*w), s.key));
    out
}

/// The strategy `player` plays: by the weights, with `seed` for the dice, and never the one a
/// team mate of the same army has.
pub(crate) fn strategy(
    obs: &PlayerObservation,
    army: Faction,
    seed: u64,
    fresh: bool,
) -> Option<&'static Strategy> {
    let all = weights(obs, army, fresh);
    let brothers: Vec<PlayerId> = obs
        .m85
        .m86
        .roster
        .iter()
        .filter(|r| r.team == obs.team && r.army == army)
        .map(|r| r.player)
        .collect();
    let n = brothers.len().clamp(1, all.len().max(1));
    let k = brothers
        .iter()
        .position(|p| *p == obs.player_id)
        .unwrap_or(0)
        % n;
    let mine: Vec<_> = all.into_iter().skip(k).step_by(n).collect();
    let total: u32 = mine.iter().map(|m| m.1).sum();
    let mut throw = dice([4, seed, u64::from(obs.player_id)]) % u64::from(total.max(1));
    for (s, w) in mine {
        if throw < u64::from(w) {
            return Some(s);
        }
        throw -= u64::from(w);
    }
    None
}

/// A unit an army wants early: the role, after how many line squads, and how many of them.
pub(crate) type Wish = (SquadRole, usize, usize);

/// The units `army` wants early in this game, the most urgent first.
fn early(obs: &PlayerObservation, army: Faction) -> &'static [Wish] {
    use SquadRole as R;
    let size = Size::of(&obs.m85.m86.roster);
    let small = size <= Size::Twos;
    match army {
        // BUG-624: the 81 mm mortar comes from the headquarters. It shells the machine guns
        // the riflemen die in front of: the army won 34 of a hundred matches one against one
        // without it, 44 with it after three rifle squads, 54 after two.
        Faction::UsForces => &[(R::Mortar, 2, 1)],
        // Sections die to a sniper with a Panzerfaust beside him.
        Faction::Wehrmacht if faces(obs, Faction::British) => {
            &[(R::Sniper, 3, 1), (R::Mortar, 4, 1)]
        }
        // BUG-624: one against one the Ostheer won 47 of a hundred matches with his mortar
        // after four squads and 68 with it after three, which was too much for everybody else.
        Faction::Wehrmacht if size == Size::Duel => &[(R::Mortar, 4, 1)],
        Faction::Wehrmacht => &[(R::Mortar, 3, 1)],
        // A carrier gets behind a machine gun before anybody there has a snare. In the big
        // games everybody opens with the Vickers.
        Faction::British if small && faces(obs, Faction::Wehrmacht) => &[(R::ScoutVehicle, 3, 1)],
        Faction::British if !small => &[(R::MachineGun, 1, 2)],
        // BUG-625: two infantry guns, out of the first truck.
        Faction::Okw => &[(R::Mortar, 3, 2)],
        Faction::Soviet | Faction::British => &[],
    }
}

/// [`crate::ai_ladder::Rule::FreshBooks`]: [`early`] as `poz2 ai-rubric --a want=...` found it
/// once squads were pinned down as in retail. A mortar breaks up what a machine gun holds
/// down, and comes sooner now: rubric 62 for the Wehrmacht with one after two squads (54 after
/// four), 57 for the US Forces with one after the first and another after the third (49). The
/// Oberkommando West does better with its fuel in armour than with two infantry guns.
fn early_now(obs: &PlayerObservation, army: Faction) -> &'static [Wish] {
    use SquadRole as R;
    match army {
        Faction::Wehrmacht if faces(obs, Faction::British) => {
            &[(R::Mortar, 2, 1), (R::Sniper, 3, 1)]
        }
        Faction::Wehrmacht => &[(R::Mortar, 2, 1)],
        Faction::UsForces => &[(R::Mortar, 1, 1), (R::Mortar, 3, 2)],
        Faction::Okw => &[],
        _ => early(obs, army),
    }
}

/// A Universal Carrier is bought no later than this (s).
const CARRIER_SECS: u64 = 300;

/// [`crate::ai_ladder::Rule::EarlyCarrier`]: whether it is too late for a Universal Carrier. It
/// is there to get behind a machine gun before anybody has an answer; a minute after the first
/// anti-tank gun or armored car it is 200 manpower for nothing.
pub(crate) fn no_carrier(obs: &PlayerObservation, army: Faction) -> bool {
    let answered = |e: &crate::ObservedEnemy| {
        e.role == SquadRole::AtGun || e.role.is_vehicle() && e.role != SquadRole::ScoutVehicle
    };
    army == Faction::British && (obs.tick >= CARRIER_SECS * SEC || obs.enemies.iter().any(answered))
}

/// Units the matchup or the size of the game asks for on top of the army's ladder: `(role,
/// whether it may delay the next tier)`. A bench can ask for other early units (`wishes`).
pub(crate) fn matchup(
    obs: &PlayerObservation,
    army: Faction,
    wishes: &[Wish],
    fresh: bool,
    kubel: bool,
) -> Vec<(SquadRole, bool)> {
    let have = |role: SquadRole| {
        obs.own_squads.iter().filter(|s| s.role == role).count()
            + obs.queued_roles.iter().filter(|r| **r == role).count()
    };
    let line = have(SquadRole::LineInfantry);
    let tanks = have(SquadRole::LightTank) + have(SquadRole::TankDestroyer);
    let wishes = match wishes {
        [] if fresh => early_now(obs, army),
        [] => early(obs, army),
        some => some,
    };
    let mut out: Vec<(SquadRole, bool)> = wishes
        .iter()
        .filter(|(role, after, many)| line >= *after && have(*role) < *many)
        .map(|w| (w.0, true))
        .collect();
    // Two in three Oberkommando West players open two against two with a Kubelwagen, every
    // second one in the bigger games. The AI lost with one that came before the third squad
    // (score 37 against 43 two against two), and is as strong with one after it as with none.
    // One that comes too late has no time to earn its first rank.
    let car = SquadRole::ScoutVehicle;
    let team = Size::of(&obs.m85.m86.roster) > Size::Duel;
    let early = obs.tick < 420 * SEC && line >= 3;
    if kubel && army == Faction::Okw && team && early && have(car) < 1 {
        out.insert(0, (car, true));
    }
    let rockets = SquadRole::RocketArtillery;
    // The Calliope and the Land Mattress come with a commander, not out of a building.
    let trains = matches!(army, Faction::Soviet | Faction::Wehrmacht | Faction::Okw);
    if trains && Size::of(&obs.m85.m86.roster) >= Size::Threes && tanks >= 1 && have(rockets) < 1 {
        out.push((rockets, false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARMIES: [Faction; 5] = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::Okw,
        Faction::UsForces,
        Faction::British,
    ];

    fn roster(ours: &[Faction], theirs: &[Faction]) -> Vec<RosterSeat> {
        let seats = ours
            .iter()
            .map(|a| (0, *a))
            .chain(theirs.iter().map(|a| (1, *a)));
        seats
            .zip(0u8..)
            .map(|((team, army), player)| RosterSeat { player, team, army })
            .collect()
    }

    fn view(ours: &[Faction], theirs: &[Faction], player: PlayerId) -> PlayerObservation {
        let map = crate::gameplay_tests::test_map(false);
        let players = vec![(0, Faction::Soviet), (1, Faction::Okw)];
        let setup = crate::MatchSetup { seed: 1, players };
        let stats = crate::ArmyStatsDb::defaults();
        let mut obs = crate::SimWorld::from_map_with_setup(map, stats, &setup).observe(0);
        obs.own_squads.clear();
        obs.queued_roles.clear();
        obs.player_id = player;
        obs.team = u8::from(usize::from(player) >= ours.len());
        obs.m85.m86.roster = roster(ours, theirs);
        obs
    }

    #[test]
    fn the_tables_name_the_armys_own_commanders_and_strategies() {
        for army in ARMIES {
            let b = bag(army);
            for list in [b.duel, b.twos, b.threes, b.fours, b.poor] {
                assert!(list.len() >= 3, "{army:?}");
                for id in list {
                    let row = crate::RetailCommander::by_server_id(*id);
                    assert_eq!(row.map(|r| r.faction), Some(army), "{id}");
                }
            }
            for list in [b.duel, b.twos, b.threes, b.fours] {
                assert!(!list.iter().any(|id| b.poor.contains(id)), "{army:?}");
            }
            for s in strategies_for(army) {
                for table in [&LEAN, &LEAN_NOW] {
                    let row = table.iter().find(|l| l.0 == s.key);
                    assert!(row.is_some(), "{} has no weights", s.key);
                }
            }
            for size in 0..4 {
                let own = |l: &&(&str, [u32; 4])| strategies_for(army).iter().any(|s| s.key == l.0);
                assert!(LEAN.iter().filter(own).any(|l| l.1[size] > 0));
                // Nobody can be sure what an army will play.
                assert!(LEAN_NOW.iter().filter(own).filter(|l| l.1[size] > 0).count() >= 3);
            }
        }
    }

    #[test]
    fn team_mates_of_one_army_bring_different_commanders_and_build_orders() {
        for army in ARMIES {
            let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
                Faction::Soviet
            } else {
                Faction::Wehrmacht
            };
            let (ours, theirs) = ([army; 4], [foe; 4]);
            let mut brought = Vec::new();
            let mut opened = Vec::new();
            for p in 0..4 {
                let obs = view(&ours, &theirs, p);
                brought.push(commanders(&obs, army)[0]);
                opened.push(strategy(&obs, army, 7, true).map(|s| s.key));
            }
            let all = brought.len();
            brought.sort_unstable();
            brought.dedup();
            assert_eq!(brought.len(), all, "{army:?} {brought:?}");
            opened.sort_unstable();
            opened.dedup();
            assert!(opened.len() >= 3, "{army:?} {opened:?}");
        }
    }

    #[test]
    fn the_game_size_and_the_enemy_change_what_an_army_does() {
        let duel = roster(&[Faction::Soviet], &[Faction::Okw]);
        assert_eq!(Size::of(&duel), Size::Duel);
        let uneven = roster(&[Faction::Soviet], &[Faction::Okw; 3]);
        assert_eq!(Size::of(&uneven), Size::Threes);

        let vs = |foe: Faction| {
            let mut obs = view(&[Faction::Wehrmacht], &[foe], 0);
            obs.queued_roles = vec![SquadRole::LineInfantry; 4];
            matchup(&obs, Faction::Wehrmacht, &[], false, false)[0]
        };
        assert_eq!(vs(Faction::British), (SquadRole::Sniper, true));
        assert_eq!(vs(Faction::Soviet), (SquadRole::Mortar, true));

        let mut us = view(&[Faction::UsForces], &[Faction::Okw], 0);
        us.queued_roles = vec![SquadRole::LineInfantry; 2];
        let us_wants = |us: &PlayerObservation, wish: &[Wish]| matchup(us, Faction::UsForces, wish, false, false);
        assert_eq!(us_wants(&us, &[]), [(SquadRole::Mortar, true)]);
        let wish = [(SquadRole::MachineGun, 1, 2)];
        assert_eq!(us_wants(&us, &wish), [(SquadRole::MachineGun, true)]);
        us.queued_roles.push(SquadRole::Mortar);
        assert_eq!(us_wants(&us, &[]), [], "one is enough");

        let mut obs = view(&[Faction::Soviet; 4], &[Faction::Okw; 4], 0);
        assert_eq!(
            matchup(&obs, Faction::Soviet, &[], false, false),
            [],
            "no tank yet"
        );
        obs.queued_roles.push(SquadRole::LightTank);
        let late = matchup(&obs, Faction::Soviet, &[], false, false);
        assert_eq!(late, [(SquadRole::RocketArtillery, false)]);
        // The Calliope comes with a commander, never out of the Motor Pool.
        obs.queued_roles.push(SquadRole::Mortar);
        assert_eq!(matchup(&obs, Faction::UsForces, &[], false, false), []);
    }

    #[test]
    fn a_team_brings_different_kinds_of_commanders() {
        for id in [5923, 5924, 5928] {
            assert_eq!(forte(id), Forte::Armour, "{id}");
        }
        assert_ne!(forte(6120), Forte::Armour);
        // The second seat passes over one of the first one's kind when the next is another.
        for army in ARMIES {
            let ours = [army; 2];
            let theirs = [Faction::Soviet; 2];
            let ranked = bag(army).twos;
            let second = commanders(&view(&ours, &theirs, 1), army)[0];
            let same = |id: u32| forte(id) == forte(ranked[0]);
            let want = if same(ranked[1]) && !same(ranked[2]) {
                ranked[2]
            } else {
                ranked[1]
            };
            assert_eq!(second, want, "{army:?}");
        }
    }

    #[test]
    fn a_beginner_brings_what_a_good_player_leaves_at_home() {
        for army in ARMIES {
            let obs = view(&[army], &[Faction::Soviet], 0);
            let good = commanders(&obs, army);
            let poor = beginners_commanders(&obs, army);
            assert!(!poor.is_empty() && !poor.iter().any(|p| good.contains(p)));
        }
    }
}
