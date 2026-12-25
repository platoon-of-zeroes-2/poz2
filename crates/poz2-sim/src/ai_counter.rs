//! What the commanders of the enemy call for
//! ([`crate::ai_ladder::Rule::CounterCommander`]).
//!
//! In the lobby nobody sees what the others bring, and neither does the AI: [`Rival`]s are in
//! the observation only once no loadout can change any more
//! ([`crate::abilities::bulletin_effects::LOADOUT_WINDOW_TICKS`]). From then on the three commanders of an enemy are
//! known, and after he has chosen, the one he plays. The AI then
//!
//! * takes the one of its own three that answers them best ([`choose`]), its usual order
//!   breaking the tie,
//! * and builds for what is coming ([`Threat`]): something that shoots at planes, a second
//!   machine gun against troops that want to get close, a tank destroyer and a second
//!   anti-tank gun before the heavy tank is there.

use crate::{
    Faction, PlayerId, PlayerObservation, RetailCommander, SimWorld, SquadRole, ai::ai_elite::Unit,
    doctrine::DoctrineKind, abilities::bulletin_effects::LOADOUT_WINDOW_TICKS,
};

/// An enemy, and the commanders he brought.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rival {
    pub player: PlayerId,
    pub army: Faction,
    /// The three he can choose from.
    pub candidates: Vec<u32>,
    /// The one he has chosen.
    pub active: Option<u32>,
}

/// What a player sees of the commanders on the other side.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CounterView {
    /// Empty as long as somebody can still change his loadout.
    pub rivals: Vec<Rival>,
    /// The player's own vehicles that shoot at planes.
    pub flak: u8,
}

impl SimWorld {
    pub(crate) fn counter_view(&self, player: PlayerId) -> CounterView {
        let locked = self.tick > LOADOUT_WINDOW_TICKS;
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        CounterView {
            rivals: self
                .players
                .iter()
                .filter(|p| locked && p.team != team)
                .map(|p| Rival {
                    player: p.id,
                    army: p.faction,
                    candidates: p.retail_commanders.iter().flatten().copied().collect(),
                    active: p.active_retail_commander,
                })
                .collect(),
            flak: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && !s.abandoned_vehicle)
                .filter(|s| FLAK.iter().any(|name| s.retail_squad.contains(name)))
                .count()
                .min(9) as u8,
        }
    }
}

/// How much of a thing an enemy's commanders promise: 0 for none, 1 for certain.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Threat {
    /// Bombs, strafes and rockets from the air.
    pub planes: f32,
    /// Tanks an ordinary anti-tank gun does not get through from the front.
    pub heavies: f32,
    /// Troops with submachine guns, flamethrowers and satchels.
    pub storm: f32,
    /// Howitzers, big mortars, dug-in guns.
    pub guns: f32,
}

/// Cards that promise a threat, by the stem of the commander ability.
const PLANES: [&str; 8] = [
    "il-2_sturmovik",
    "il-2_bomb",
    "il-2_anti_tank",
    "stuka_",
    "p47_",
    "straffing_run",
    "strategic_bombing",
    "airborne_assault",
];
const HEAVIES: [&str; 13] = [
    "tiger",
    "elefant",
    "is-2",
    "isu152",
    "kv1",
    "kv2",
    "kv-8",
    "command_panther",
    "churchill_avre",
    "breakthrough_operation",
    "pershing",
    "pak_43",
    "t34_85",
];
const STORM: [&str; 11] = [
    "shock_troops",
    "assault_guards",
    "guards_airbourne",
    "stormtroopers",
    "urban_assault_panzer",
    "assault_grenadiers",
    "fallschrimjager",
    "paratroopers",
    "commandos",
    "ranger",
    "assault_tommys",
];
const GUNS: [&str; 13] = [
    "howitzer_105mm_emplacement",
    "howtizer_203mm",
    "ml_20_howitzer",
    "pak_43",
    "hm120_mortar",
    "priest",
    "sexton",
    "calliope",
    "land_mattress",
    "heavy_fortifications",
    "advanced_assembly",
    "improved_fortification",
    "defensive_operations",
];

/// Cards that answer one.
const AGAINST_PLANES: [&str; 3] = ["ostwind", "m5_halftrack", "heavy_fortifications"];
const AGAINST_HEAVIES: [&str; 18] = [
    "guard_troops",
    "mark_vehicle",
    "anti_tank",
    "tank_hunter",
    "conscript_ptrs",
    "isu152",
    "is-2",
    "pak_43",
    "elefant",
    "jagdtiger",
    "tiger_tank",
    "command_panther",
    "heat_shells",
    "puma",
    "m10_",
    "close_air_support",
    "rocket",
    "sturmovik_attack",
];
const AGAINST_STORM: [&str; 13] = [
    "kv-8",
    "dshk",
    "mortar_halftrack",
    "hm120_mortar",
    "fire_artillery",
    "fragmentation",
    "30_caliber",
    "paradrop_machine_gun",
    "hetzer",
    "light_artillery",
    "calliope",
    "land_mattress",
    "mortar_81mm",
];

fn has(id: u32, cards: &[&str]) -> usize {
    let Some(row) = RetailCommander::by_server_id(id) else {
        return 0;
    };
    let stems = row
        .abilities
        .iter()
        .map(|a| crate::doctrine::sbps_stem(a.rgd_path));
    stems
        .filter(|stem| cards.iter().any(|c| stem.contains(c)))
        .count()
}

impl Threat {
    /// What commander `id` brings.
    fn of(id: u32) -> Self {
        let any = |cards: &[&str]| f32::from(u8::from(has(id, cards) > 0));
        Self {
            planes: any(&PLANES),
            heavies: any(&HEAVIES),
            storm: any(&STORM),
            guns: any(&GUNS),
        }
    }

    fn add(&mut self, other: Self, share: f32) {
        self.planes += other.planes * share;
        self.heavies += other.heavies * share;
        self.storm += other.storm * share;
        self.guns += other.guns * share;
    }

    /// What the enemies promise together: the commander one plays counts for certain, each of
    /// the three he may still choose from as much as any other.
    pub(crate) fn ahead(rivals: &[Rival]) -> Self {
        let mut out = Self::default();
        for r in rivals {
            let known = r.active.as_slice();
            let ids = if known.is_empty() {
                &r.candidates[..]
            } else {
                known
            };
            for id in ids {
                out.add(Self::of(*id), 1.0 / (ids.len() * rivals.len()) as f32);
            }
        }
        out
    }
}

/// How far down its own list the AI reaches for a commander that answers everything the enemy
/// may bring.
const REACH: f32 = 1.0;

/// How well commander `id` answers `threat`.
fn answers(id: u32, threat: Threat) -> f32 {
    // The second card of a kind adds less than the first.
    let worth = |n: usize| [0.0, 0.7, 1.0][n.min(2)];
    let shells = RetailCommander::by_server_id(id).map_or(0, |row| {
        row.doctrine()
            .iter()
            .filter(|d| d.kind == DoctrineKind::Strike && !d.rgd_path.contains("smoke"))
            .count()
    });
    threat.planes * worth(has(id, &AGAINST_PLANES))
        + threat.heavies * worth(has(id, &AGAINST_HEAVIES))
        + threat.storm * worth(has(id, &AGAINST_STORM))
        + threat.guns * worth(shells)
}

/// The best of `brought` (the AI's own commanders, its favorite first) against `rivals`.
pub(crate) fn choose(brought: &[u32], rivals: &[Rival]) -> Option<u32> {
    let threat = Threat::ahead(rivals);
    let score = |(rank, id): (usize, &u32)| REACH * answers(*id, threat) - rank as f32 * 0.5;
    brought
        .iter()
        .enumerate()
        .max_by(|a, b| score(*a).total_cmp(&score(*b)).then(b.0.cmp(&a.0)))
        .map(|(_, id)| *id)
}

/// The threat has to be more likely than not before anything is built for it.
const LIKELY: f32 = 0.55;
/// Command points at which planes, and heavy tanks, are a few minutes away. The enemy's own
/// count is about the same.
const PLANES_CP: u32 = 5;
const HEAVIES_CP: u32 = 8;

/// The vehicles whose guns point up. (Not [`SimWorld::squad_fires_anti_aircraft`]: it looks for
/// "quad" in the name, and every "squad" has that.)
const FLAK: [&str; 5] = ["ostwind", "251_17", "m15a1", "m5_halftrack", "centaur"];

/// The vehicle of `army` that shoots at planes and comes out of a building.
fn flak_of(army: Faction) -> Option<Unit> {
    match army {
        Faction::Soviet => Some(Unit::Role(SquadRole::Halftrack)),
        Faction::Wehrmacht => Some(Unit::Retail("ostwind_squad_mp")),
        Faction::Okw => Some(Unit::Retail("sdkfz_251_17_flak_halftrack_squad_mp")),
        Faction::UsForces => Some(Unit::Retail("m15a1_aa_halftrack_squad_mp")),
        // The Bofors is a building, and the AI does not raise emplacements for one plane.
        Faction::British => None,
    }
}

/// The anti-aircraft vehicle that is due.
pub(crate) fn flak(obs: &PlayerObservation, army: Faction) -> Option<Unit> {
    let view = &obs.m85.m86.counter;
    let unit = flak_of(army)?;
    let due = obs.command_points >= PLANES_CP
        && view.flak == 0
        && !obs.queued_roles.contains(&unit.role())
        && Threat::ahead(&view.rivals).planes >= LIKELY;
    (due && unit.unlocked(obs)).then_some(unit)
}

/// A second machine gun against troops that have to come close.
pub(crate) fn second_gun(obs: &PlayerObservation) -> bool {
    Threat::ahead(&obs.m85.m86.counter.rivals).storm >= LIKELY
}

/// Whether to buy for a heavy tank nobody has seen yet.
pub(crate) fn heavies_ahead(obs: &PlayerObservation) -> bool {
    obs.command_points >= HEAVIES_CP && Threat::ahead(&obs.m85.m86.counter.rivals).heavies >= LIKELY
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArmyStatsDb, MatchSetup, SimCommand, gameplay_tests};

    const ELITE_TROOPS: u32 = 7537;
    const CLOSE_AIR_SUPPORT: u32 = 7554;
    const FORTIFIED_ARMOR: u32 = 5927;
    const SHOCK_RIFLE: u32 = 5580;

    fn rival(candidates: &[u32], active: Option<u32>) -> Rival {
        Rival {
            player: 1,
            army: Faction::Wehrmacht,
            candidates: candidates.to_vec(),
            active,
        }
    }

    #[test]
    fn nobody_sees_the_commanders_before_the_loadouts_are_locked() {
        let players = vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)];
        let setup = MatchSetup { seed: 1, players };
        let map = gameplay_tests::test_map(false);
        let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
        let picks = [Some(CLOSE_AIR_SUPPORT), Some(5570), None];
        let load = SimCommand::SetRetailLoadout {
            commanders: picks,
            bulletins: [None; 3],
        };
        w.apply_commands(1, std::slice::from_ref(&load));
        while w.tick < LOADOUT_WINDOW_TICKS {
            assert_eq!(w.observe(0).m85.m86.counter.rivals, [], "tick {}", w.tick);
            w.step();
        }
        assert_eq!(w.observe(0).m85.m86.counter.rivals, []);
        w.step();
        let rivals = w.observe(0).m85.m86.counter.rivals;
        assert_eq!(rivals, [rival(&[CLOSE_AIR_SUPPORT, 5570], None)]);
        // What is shown is final.
        let late = SimCommand::SetRetailLoadout {
            commanders: [Some(7544), None, None],
            bulletins: [None; 3],
        };
        w.apply_commands(0, std::slice::from_ref(&late));
        assert_ne!(w.observe(1).m85.m86.counter.rivals[0].candidates, [7544]);
        // The one he plays is shown once he has chosen, and nobody sees his own as a rival.
        let plays = SimCommand::SelectRetailCommander {
            server_id: CLOSE_AIR_SUPPORT,
        };
        w.apply_commands(1, std::slice::from_ref(&plays));
        let view = w.observe(0).m85.m86.counter;
        assert_eq!(view.rivals[0].active, Some(CLOSE_AIR_SUPPORT));
        assert_eq!(w.observe(1).m85.m86.counter.rivals[0].player, 0);
    }

    #[test]
    fn a_chosen_commander_counts_for_certain_and_a_candidate_for_a_third() {
        let maybe = Threat::ahead(&[rival(&[CLOSE_AIR_SUPPORT, FORTIFIED_ARMOR, 7249], None)]);
        assert!((maybe.planes - 1.0 / 3.0).abs() < 1e-4, "{maybe:?}");
        assert!((maybe.heavies - 1.0 / 3.0).abs() < 1e-4, "{maybe:?}");
        let sure = Threat::ahead(&[rival(
            &[CLOSE_AIR_SUPPORT, FORTIFIED_ARMOR, 7249],
            Some(CLOSE_AIR_SUPPORT),
        )]);
        assert_eq!((sure.planes, sure.heavies), (1.0, 0.0));
        assert_eq!(Threat::ahead(&[]), Threat::default());
    }

    #[test]
    fn the_commander_that_answers_the_enemy_is_taken() {
        // Conscripts Support has nothing for a heavy tank, Mechanized Support has the guards,
        // the button that marks a target, and the ISU-152.
        let brought = [5922, 5924];
        let heavy = [rival(&[FORTIFIED_ARMOR, 5928, 5572], None)];
        assert_eq!(choose(&brought, &heavy), Some(5924));
        // With nothing to answer it is the favorite.
        assert_eq!(choose(&brought, &[]), Some(5922));
        assert_eq!(choose(&[], &heavy), None);
    }

    #[test]
    fn the_build_follows_what_the_enemy_plays() {
        let players = vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)];
        let setup = MatchSetup { seed: 1, players };
        let map = gameplay_tests::test_map(false);
        let w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
        let mut obs = w.observe(0);
        let see = |obs: &mut PlayerObservation, id: u32| {
            obs.m85.m86.counter.rivals = vec![rival(&[id], Some(id))];
        };
        obs.built_structures.push(crate::BuildingKind::MotorPool);
        obs.command_points = 9;
        see(&mut obs, SHOCK_RIFLE);
        assert!(second_gun(&obs) && heavies_ahead(&obs));
        assert_eq!(flak(&obs, Faction::Wehrmacht), None);
        // Armored Assault brings the Sturmovik.
        see(&mut obs, 5923);
        let ostwind = Some(Unit::Retail("ostwind_squad_mp"));
        assert_eq!(flak(&obs, Faction::Wehrmacht), ostwind);
        obs.m85.m86.counter.flak = 1;
        assert_eq!(flak(&obs, Faction::Wehrmacht), None, "one is enough");
        obs.m85.m86.counter.flak = 0;
        obs.command_points = 1;
        assert_eq!(flak(&obs, Faction::Wehrmacht), None, "not in minute three");
        assert!(!heavies_ahead(&obs));
    }

    #[test]
    fn every_card_word_is_on_a_card() {
        let stems: Vec<&str> = crate::RETAIL_COMMANDERS
            .iter()
            .flat_map(|c| c.abilities.iter())
            .map(|a| crate::doctrine::sbps_stem(a.rgd_path))
            .collect();
        let words = PLANES
            .iter()
            .chain(&HEAVIES)
            .chain(&STORM)
            .chain(&GUNS)
            .chain(&AGAINST_PLANES)
            .chain(&AGAINST_HEAVIES)
            .chain(&AGAINST_STORM);
        for word in words {
            assert!(stems.iter().any(|s| s.contains(word)), "{word}");
        }
        let elite = Threat::of(ELITE_TROOPS);
        assert_eq!((elite.storm, elite.heavies, elite.planes), (1.0, 1.0, 0.0));
    }
}
