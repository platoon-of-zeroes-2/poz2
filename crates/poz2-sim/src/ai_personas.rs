//! WWII general personas for the computer player: who it plays as, and how that shows.
//!
//! A persona is a named playstyle on top of the ordinary AI. It leans on what the AI already
//! has: which build order it opens with ([`crate::ai_ladder::strategies_for`], ranks 16 to
//! 20), which commander it brings, how many squads go raiding, how much it digs in, and
//! which units it asks for early. It never changes the skill level, the income, the unit
//! stats or the fog of war: a level 8 Zhukov is a level 8 AI.
//!
//! The roster is curated and closed. Openings learned from replay files are credited to one
//! of these generals ([`from_legacy_id`]), so no community player's handle reaches the UI.
//!
//! Everything here is a pure function of ids, seeds and the match seat.

use std::collections::{BTreeMap, BTreeSet};

use crate::ai_ladder::dice;
use crate::{Faction, PlayerId, SquadRole};

/// Saved in place of a general's id: the match seed picks one when the match starts.
pub const RANDOM_GENERAL_ID: &str = "general:random";
/// What the lobby calls [`RANDOM_GENERAL_ID`].
pub const RANDOM_GENERAL_LABEL: &str = "Random General";
/// Every general's id starts with this.
const GENERAL_PREFIX: &str = "general:";

/// A bias at or above this changes what the AI does.
const STRONG: f32 = 0.7;
/// A bias at or below this does the opposite.
const WEAK: f32 = 0.25;

/// How a general leans, each from 0 to 1. `0.5` plays like the Standard AI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PersonaBias {
    /// Pull of the victory points, and how early a combined-arms push goes in.
    pub aggression: f32,
    /// Squads sent raiding, and squads sent round a pinning machine gun.
    pub flanking: f32,
    /// Mortars and rocket artillery.
    pub artillery: f32,
    /// Mines, garrisons and a second machine gun.
    pub emplacements: f32,
    /// Tanks ahead of more infantry, and a third one where the Standard AI stops at two.
    pub armor: f32,
}

/// One general.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiPersona {
    /// `general:<army>:<name>`, stable across versions: it is what the lobby saves.
    pub id: &'static str,
    /// Surname, for scorecards and badges.
    pub name: &'static str,
    /// Rank and full name.
    pub title: &'static str,
    pub faction: Faction,
    /// The playstyle in two or three words.
    pub style: &'static str,
    /// One line for the lobby.
    pub tooltip: &'static str,
    /// Build orders by strategy key, with weights. Ranks 16 to 20 play them.
    pub builds: &'static [(&'static str, u32)],
    /// `server_id` of the retail commander the general brings.
    pub commander: u32,
    pub bias: PersonaBias,
}

const fn bias(
    aggression: f32,
    flanking: f32,
    artillery: f32,
    emplacements: f32,
    armor: f32,
) -> PersonaBias {
    PersonaBias {
        aggression,
        flanking,
        artillery,
        emplacements,
        armor,
    }
}

static SOVIET: [AiPersona; 5] = [
    AiPersona {
        id: "general:soviet:zhukov",
        name: "Zhukov",
        title: "Marshal Georgy Zhukov",
        faction: Faction::Soviet,
        style: "Combined Arms Assault",
        tooltip: "Masses infantry, guns and tanks, then strikes the victory points together.",
        builds: &[("sov-conscript-zis-su85", 5), ("sov-guards-shock-katyusha", 3)],
        commander: 6120,
        bias: bias(0.8, 0.5, 0.6, 0.4, 0.6),
    },
    AiPersona {
        id: "general:soviet:rokossovsky",
        name: "Rokossovsky",
        title: "Marshal Konstantin Rokossovsky",
        faction: Faction::Soviet,
        style: "Deep Armored Thrust",
        tooltip: "Scout cars early, T-34s after them, always aimed at your weak flank.",
        builds: &[("sov-penal-scoutcar-t34", 6), ("sov-conscript-zis-su85", 2)],
        commander: 5923,
        bias: bias(0.75, 0.8, 0.3, 0.2, 0.9),
    },
    AiPersona {
        id: "general:soviet:chuikov",
        name: "Chuikov",
        title: "General Vasily Chuikov",
        faction: Faction::Soviet,
        style: "Urban Grinding Defense",
        tooltip: "Holds houses with Maxims, snipers and mines, and makes every meter cost.",
        builds: &[("sov-sniper-maxim-t70", 6), ("sov-conscript-zis-su85", 2)],
        commander: 7546,
        bias: bias(0.3, 0.3, 0.5, 0.95, 0.3),
    },
    AiPersona {
        id: "general:soviet:konev",
        name: "Konev",
        title: "Marshal Ivan Konev",
        faction: Faction::Soviet,
        style: "Heavy Artillery Barrage",
        tooltip: "Softens the line with mortars, howitzers and Katyushas before he attacks.",
        builds: &[("sov-guards-shock-katyusha", 6), ("sov-sniper-maxim-t70", 2)],
        commander: 5925,
        bias: bias(0.5, 0.3, 0.95, 0.6, 0.4),
    },
    AiPersona {
        id: "general:soviet:vatutin",
        name: "Vatutin",
        title: "General Nikolai Vatutin",
        faction: Faction::Soviet,
        style: "Relentless Counterattack",
        tooltip: "Never waits: shock troops and raiders hit back wherever you have just won.",
        builds: &[("sov-guards-shock-katyusha", 3), ("sov-penal-scoutcar-t34", 4)],
        commander: 7246,
        bias: bias(0.95, 0.75, 0.4, 0.2, 0.5),
    },
];

static WEHRMACHT: [AiPersona; 5] = [
    AiPersona {
        id: "general:german:guderian",
        name: "Guderian",
        title: "General Heinz Guderian",
        faction: Faction::Wehrmacht,
        style: "Armored Spearhead",
        tooltip: "Rushes the tiers for panzers and drives them at a single point.",
        builds: &[("ost-mg42-sniper-222-p4", 4), ("ost-grenadier-pak-panther", 5)],
        commander: 5928,
        bias: bias(0.9, 0.6, 0.3, 0.2, 0.95),
    },
    AiPersona {
        id: "general:german:model",
        name: "Model",
        title: "Field Marshal Walter Model",
        faction: Faction::Wehrmacht,
        style: "Elastic Defense",
        tooltip: "Gives ground, mines the road, and retakes it once you are stretched.",
        builds: &[("ost-bunker-control-heavy", 5), ("ost-grenadier-pak-panther", 3)],
        commander: 5570,
        bias: bias(0.35, 0.5, 0.5, 0.8, 0.6),
    },
    AiPersona {
        id: "general:german:kesselring",
        name: "Kesselring",
        title: "Field Marshal Albert Kesselring",
        faction: Faction::Wehrmacht,
        style: "Fortified Attrition",
        tooltip: "Bunkers, MG42s and mortars on every approach. Bring smoke and flanks.",
        builds: &[("ost-bunker-control-heavy", 6), ("ost-mg42-sniper-222-p4", 2)],
        commander: 5927,
        bias: bias(0.2, 0.2, 0.8, 0.95, 0.4),
    },
    AiPersona {
        id: "general:german:manstein",
        name: "Manstein",
        title: "Field Marshal Erich von Manstein",
        faction: Faction::Wehrmacht,
        style: "Mobile Counterattack",
        tooltip: "Lets you overreach, then cuts you off with fast armor from the side.",
        builds: &[("ost-pgren-ostwind-brummbar", 4), ("ost-mg42-sniper-222-p4", 4)],
        commander: 258891,
        bias: bias(0.6, 0.9, 0.4, 0.4, 0.75),
    },
    AiPersona {
        id: "general:german:rommel",
        name: "Rommel",
        title: "Field Marshal Erwin Rommel",
        faction: Faction::Wehrmacht,
        style: "Bold Encirclement",
        tooltip: "Raids fuel and cutoff points from the first minute. Watch your back line.",
        builds: &[("ost-pgren-ostwind-brummbar", 5), ("ost-grenadier-pak-panther", 3)],
        commander: 7540,
        bias: bias(0.85, 0.95, 0.3, 0.3, 0.6),
    },
];

static USF: [AiPersona; 5] = [
    AiPersona {
        id: "general:aef:patton",
        name: "Patton",
        title: "General George S. Patton",
        faction: Faction::UsForces,
        style: "Relentless Mobility",
        tooltip: "Attacks, regroups and attacks again. Riflemen first, Shermans right behind.",
        builds: &[("usf-triple-rifle-bar-blitz", 5), ("usf-rifles-lieutenant-stuart", 4)],
        commander: 261335,
        bias: bias(1.0, 0.8, 0.2, 0.1, 0.7),
    },
    AiPersona {
        id: "general:aef:bradley",
        name: "Bradley",
        title: "General Omar Bradley",
        faction: Faction::UsForces,
        style: "Combined Infantry Support",
        tooltip: "Steady rifle lines covered by mortars, guns and time-on-target artillery.",
        builds: &[("usf-captain-at-scott-jackson", 6), ("usf-rifles-lieutenant-stuart", 2)],
        commander: 186414,
        bias: bias(0.45, 0.4, 0.8, 0.6, 0.4),
    },
    AiPersona {
        id: "general:aef:ridgway",
        name: "Ridgway",
        title: "General Matthew Ridgway",
        faction: Faction::UsForces,
        style: "Airborne Flanker",
        tooltip: "Airdropped squads and pathfinders land where the line is thin and never stop raiding.",
        builds: &[("usf-airborne-sherman-wolfpack", 7), ("usf-triple-rifle-bar-blitz", 2)],
        // Recon Support drops a combat group too, and the AI wins far more with it than with
        // the Airborne Company (`live_general_table`).
        commander: 254449,
        bias: bias(0.7, 0.95, 0.3, 0.3, 0.4),
    },
    AiPersona {
        id: "general:aef:abrams",
        name: "Abrams",
        title: "Lt. Colonel Creighton Abrams",
        faction: Faction::UsForces,
        style: "Tank Vanguard",
        tooltip: "Saves for armor and leads with it: Shermans, Wolverines, more Shermans.",
        builds: &[("usf-airborne-sherman-wolfpack", 5), ("usf-rifles-lieutenant-stuart", 3)],
        commander: 186415,
        bias: bias(0.8, 0.5, 0.3, 0.3, 1.0),
    },
    AiPersona {
        id: "general:aef:collins",
        name: "Collins",
        title: "General J. Lawton Collins",
        faction: Faction::UsForces,
        style: "Urban Assault",
        tooltip: "Rangers and riflemen clear house after house with Calliope fire overhead.",
        builds: &[("usf-triple-rifle-bar-blitz", 4), ("usf-captain-at-scott-jackson", 4)],
        commander: 452456,
        bias: bias(0.75, 0.5, 0.7, 0.4, 0.5),
    },
];

static OKW: [AiPersona; 5] = [
    AiPersona {
        id: "general:west_german:manteuffel",
        name: "Manteuffel",
        title: "General Hasso von Manteuffel",
        faction: Faction::Okw,
        style: "Aggressive Mechanized",
        tooltip: "Fast half-tracks and a Luchs before you have an answer for them.",
        builds: &[("okw-volks-kubel-luchs", 7), ("okw-volks-flank-schwerer", 2)],
        commander: 186419,
        bias: bias(0.9, 0.8, 0.3, 0.2, 0.7),
    },
    AiPersona {
        id: "general:west_german:dietrich",
        name: "Dietrich",
        title: "General Josef Dietrich",
        faction: Faction::Okw,
        style: "Heavy Armor Hammer",
        tooltip: "Slow to arrive, hard to stop: everything is saved for the heaviest tanks.",
        builds: &[("okw-raketen-flak-jagdpanzer", 5), ("okw-volks-flank-schwerer", 3)],
        commander: 452452,
        bias: bias(0.7, 0.2, 0.4, 0.5, 1.0),
    },
    AiPersona {
        id: "general:west_german:student",
        name: "Student",
        title: "General Kurt Student",
        faction: Faction::Okw,
        style: "Elite Infiltration",
        tooltip: "Fallschirmjaeger and Obersoldaten slip behind the front and hold on.",
        builds: &[("okw-obers-stuka-grind", 6), ("okw-volks-flank-schwerer", 3)],
        commander: 186418,
        bias: bias(0.65, 0.95, 0.4, 0.5, 0.2),
    },
    AiPersona {
        id: "general:west_german:brandenberger",
        name: "Brandenberger",
        title: "General Erich Brandenberger",
        faction: Faction::Okw,
        style: "Forward Support",
        tooltip: "Trucks, repairs and artillery close to the front keep his squads in the fight.",
        builds: &[("okw-obers-stuka-grind", 4), ("okw-raketen-flak-jagdpanzer", 4)],
        commander: 257800,
        bias: bias(0.4, 0.3, 0.85, 0.8, 0.5),
    },
    AiPersona {
        id: "general:west_german:bayerlein",
        name: "Bayerlein",
        title: "General Fritz Bayerlein",
        faction: Faction::Okw,
        style: "Night Hunter",
        tooltip: "Infrared rifles and a command Panther work together from the flanks.",
        builds: &[("okw-volks-flank-schwerer", 5), ("okw-volks-kubel-luchs", 3)],
        commander: 186417,
        bias: bias(0.55, 0.75, 0.3, 0.4, 0.8),
    },
];

static BRITISH: [AiPersona; 5] = [
    AiPersona {
        id: "general:british:montgomery",
        name: "Montgomery",
        title: "Field Marshal Bernard Montgomery",
        faction: Faction::British,
        style: "Methodical Set-Piece",
        tooltip: "Waits until guns, sections and Churchills stand ready, then rolls forward.",
        builds: &[("ukf-section-sapper-6pdr-churchill", 6), ("ukf-pyrotechnics-artillery-heavy", 3)],
        commander: 450286,
        bias: bias(0.25, 0.2, 0.8, 0.6, 0.6),
    },
    AiPersona {
        id: "general:british:oconnor",
        name: "O'Connor",
        title: "General Richard O'Connor",
        faction: Faction::British,
        style: "Mobile Cruiser Raid",
        tooltip: "Carriers, an early AEC and Cromwells race round you to the cutoff points.",
        builds: &[("ukf-carrier-vickers-aec-cromwell", 8)],
        commander: 450554,
        bias: bias(0.85, 0.95, 0.2, 0.1, 0.75),
    },
    AiPersona {
        id: "general:british:slim",
        name: "Slim",
        title: "Field Marshal William Slim",
        faction: Faction::British,
        style: "Balanced Combined Arms",
        tooltip: "No weak side: sections, Vickers, anti-tank guns and tanks in equal measure.",
        builds: &[
            ("ukf-carrier-vickers-aec-cromwell", 3),
            ("ukf-sniper-vickers-mortar-firefly", 3),
            ("ukf-section-sapper-6pdr-churchill", 3),
        ],
        commander: 452455,
        bias: bias(0.55, 0.5, 0.5, 0.5, 0.5),
    },
    AiPersona {
        id: "general:british:hobart",
        name: "Hobart",
        title: "Major General Percy Hobart",
        faction: Faction::British,
        style: "Specialized Armor & Emplacements",
        tooltip: "Sappers dig in on the points while AVREs and Churchills open the way.",
        builds: &[("ukf-section-sapper-6pdr-churchill", 5), ("ukf-sniper-vickers-mortar-firefly", 3)],
        commander: 450075,
        bias: bias(0.4, 0.2, 0.5, 0.95, 0.85),
    },
    AiPersona {
        id: "general:british:horrocks",
        name: "Horrocks",
        title: "Lt. General Brian Horrocks",
        faction: Faction::British,
        style: "Vanguard Breakthrough",
        tooltip: "One road, one corps, full speed: armor in front and strafing runs above.",
        builds: &[("ukf-carrier-vickers-aec-cromwell", 4), ("ukf-pyrotechnics-artillery-heavy", 3)],
        commander: 450243,
        bias: bias(0.95, 0.4, 0.6, 0.2, 0.8),
    },
];

/// The generals of an army, in the order the lobby lists them.
pub fn personas_for(faction: Faction) -> &'static [AiPersona] {
    match faction {
        Faction::Soviet => &SOVIET,
        Faction::Wehrmacht => &WEHRMACHT,
        Faction::UsForces => &USF,
        Faction::Okw => &OKW,
        Faction::British => &BRITISH,
    }
}

/// Every general of every army.
pub fn all_personas() -> impl Iterator<Item = &'static AiPersona> {
    Faction::all().into_iter().flat_map(personas_for)
}

/// The general with this id.
pub fn by_id(id: &str) -> Option<&'static AiPersona> {
    all_personas().find(|p| p.id == id)
}

/// Whether `id` belongs to this module (a general, or [`RANDOM_GENERAL_ID`]) rather than to
/// an opening learned from replays.
pub fn is_general_id(id: &str) -> bool {
    id.starts_with(GENERAL_PREFIX)
}

/// The general who plays in place of a replay opening of `faction`: the same id gives the
/// same general on every machine and in every version (FNV-1a over the id).
pub fn from_legacy_id(id: &str, faction: Faction) -> &'static AiPersona {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let all = personas_for(faction);
    &all[(hash % all.len() as u64) as usize]
}

/// The general seat `player` plays when the lobby saved `id` for it: himself,
/// [`RANDOM_GENERAL_ID`] by the match seed, or the stand-in of a replay opening. `None` for
/// a general of another army.
pub fn for_seat(
    id: &str,
    faction: Faction,
    seed: u64,
    player: PlayerId,
) -> Option<&'static AiPersona> {
    if id == RANDOM_GENERAL_ID {
        let all = personas_for(faction);
        let throw = dice([21, seed, u64::from(player)]);
        return Some(&all[(throw % all.len() as u64) as usize]);
    }
    if is_general_id(id) {
        return by_id(id).filter(|p| p.faction == faction);
    }
    Some(from_legacy_id(id, faction))
}

/// Who commands each seat of a match about to start, from what the lobby saved. Two random
/// seats never share a general, nor take one that somebody picked, while the army has another
/// one free. Seats whose id fits no general of their army are left out (Standard AI).
pub fn resolve_seats(
    seats: &[(PlayerId, Faction, &str)],
    seed: u64,
) -> BTreeMap<PlayerId, &'static AiPersona> {
    let (random, picked): (Vec<_>, Vec<_>) =
        seats.iter().partition(|(_, _, id)| *id == RANDOM_GENERAL_ID);
    let mut out: BTreeMap<PlayerId, &'static AiPersona> = picked
        .into_iter()
        .filter_map(|(player, faction, id)| Some((player, for_seat(id, faction, seed, player)?)))
        .collect();
    let mut taken: BTreeSet<&str> = out.values().map(|p| p.id).collect();
    for (player, faction, id) in random {
        let Some(first) = for_seat(id, faction, seed, player) else {
            continue;
        };
        let all = personas_for(faction);
        let start = all.iter().position(|p| p.id == first.id).unwrap_or(0);
        let general = (0..all.len())
            .map(|k| &all[(start + k) % all.len()])
            .find(|p| !taken.contains(p.id))
            .unwrap_or(first);
        taken.insert(general.id);
        out.insert(player, general);
    }
    out
}

impl AiPersona {
    /// `Zhukov - Combined Arms Assault`, a row of the lobby list.
    pub fn row_label(&self) -> String {
        format!("{} - {}", self.name, self.style)
    }

    /// The build order for one match: weighted by [`Self::builds`], thrown by the seed.
    pub fn pick_build(&self, seed: u64, player: PlayerId) -> Option<&'static str> {
        let total: u32 = self.builds.iter().map(|b| b.1).sum();
        let mut throw = dice([22, seed, u64::from(player)]) % u64::from(total.max(1));
        for &(key, weight) in self.builds {
            if throw < u64::from(weight) {
                return Some(key);
            }
            throw -= u64::from(weight);
        }
        None
    }

    /// What the controller's own aggression becomes (Standard AI: `base`).
    pub(crate) fn aggression(&self, base: f32) -> f32 {
        (base + (self.bias.aggression - 0.5) * 0.3).clamp(0.1, 1.0)
    }

    /// Multiplier on the strength a push must bring: under 1 for a bold general.
    pub(crate) fn push_caution(&self) -> f32 {
        1.0 - (self.bias.aggression - 0.5) * 0.3
    }

    /// Raiding squads, and squads round a pinning gun, on top of the rank's own.
    pub(crate) fn extra_flankers(&self) -> usize {
        usize::from(self.bias.flanking >= STRONG)
    }

    /// A cap on mines or garrisoned houses, as this general sees it.
    pub(crate) fn field_cap(&self, cap: usize) -> usize {
        if self.bias.emplacements >= STRONG {
            cap + 1
        } else if self.bias.emplacements <= WEAK {
            cap.saturating_sub(1).max(1)
        } else {
            cap
        }
    }

    /// The units the general asks for on top of the army's own ladder: `(role, may delay the
    /// next tier)`. `have` counts squads fielded and in production. A role the army cannot
    /// train yet is skipped by the ladder.
    pub(crate) fn wishes(&self, have: impl Fn(SquadRole) -> usize) -> Vec<(SquadRole, bool)> {
        use SquadRole as R;
        let line = have(R::LineInfantry);
        let armor = have(R::LightTank) + have(R::TankDestroyer);
        let mut out = Vec::new();
        if self.bias.emplacements >= STRONG && line >= 3 && have(R::MachineGun) < 2 {
            out.push((R::MachineGun, false));
        }
        if self.bias.artillery >= STRONG && line >= 3 {
            if have(R::Mortar) < 1 {
                out.push((R::Mortar, false));
            }
            // The Calliope and the Land Mattress come with a commander, not out of a building.
            let trains = !matches!(self.faction, Faction::UsForces | Faction::British);
            if trains && armor >= 1 && have(R::RocketArtillery) < 1 {
                out.push((R::RocketArtillery, false));
            }
        }
        if self.bias.armor >= STRONG && line >= 3 && armor < 3 {
            out.push((R::LightTank, false));
        }
        out
    }
}

#[cfg(test)]
#[path = "ai_personas_tests.rs"]
mod tests;
