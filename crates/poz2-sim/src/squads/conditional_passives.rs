//! What a squad's passives give it as it stands: how many soldiers are left, whether they are
//! in cover, whether they have halted.
//!
//! The match works these out squad by squad once a tick
//! ([`crate::combat::situational_modifiers`], [`super::infantry_sections`]). [`passives_of`]
//! says the same of a squad that is on no map, for the encyclopedia: it reads the very tables
//! the match reads, and `a_sheet_and_a_match_agree_on_every_passive` holds the two together.
//! Nothing here changes a match or [`crate::stats::ArmyStatsDb`].
//!
//! **To the Last Man** ([`last_man_steps`]). Retail
//! `abilities/soviet/always_on_ability/to_the_last_man_mp` gives the Penal Battalion of
//! veterancy 1 one more step for every member missing below six: five nested
//! `requirement_action`s, at [`LAST_MAN_MEMBERS`] members or fewer, of [`LAST_MAN_STEP`] each.
//! `live_the_last_man_is_the_games` holds the numbers to the installed game.

use crate::combat::situational_modifiers as m86;
use crate::combat::situational_modifiers::SightWhen;
use crate::squads::infantry_sections as sections;
use crate::stats::VetRankModifiers;

pub const PENAL_BATTALION: &str = "penal_battalion_mp";
/// The passive's place on the command card; its words name it.
pub const LAST_MAN_ABILITY: &str = "penal_last_man_ui_mp";
/// `required_squad_veterancy` of the ability.
pub const LAST_MAN_VET: u8 = 1;
/// The most members the squad may have left for each step.
pub const LAST_MAN_MEMBERS: [u8; 5] = [5, 4, 3, 2, 1];
/// What every step multiplies: accuracy, cooldown, received accuracy.
pub const LAST_MAN_STEP: (f32, f32, f32) = (1.04, 0.98, 0.97);

/// How many of its steps a squad `stem` of `vet` with `members` soldiers left has reached.
pub fn last_man_steps(stem: &str, vet: u8, members: u32) -> i32 {
    if stem != PENAL_BATTALION || vet < LAST_MAN_VET {
        return 0;
    }
    LAST_MAN_MEMBERS.iter().filter(|most| members <= u32::from(**most)).count() as i32
}

/// A squad as far as its passives ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub vet: u8,
    /// Soldiers left.
    pub members: u8,
    /// Light, heavy or garrison cover.
    pub in_cover: bool,
    pub halted: bool,
}

/// What a passive waits for besides its veterancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassiveWhen {
    Always,
    /// This many soldiers left, or fewer.
    MembersAtMost(u8),
    InCover,
    OutOfCover,
    Halted,
    /// The four below hang on the match around the squad, which a [`Standing`] leaves out.
    OutOfCombat,
    /// And in a sector that supply reaches.
    OutOfCombatInSupply,
    NearOwnVehicle,
    InHomeSector,
}

impl PassiveWhen {
    /// Whether it holds for `squad`; `None` where only a match can tell.
    pub fn holds(self, squad: &Standing) -> Option<bool> {
        Some(match self {
            Self::Always => true,
            Self::MembersAtMost(most) => squad.members <= most,
            Self::InCover => squad.in_cover,
            Self::OutOfCover => !squad.in_cover,
            Self::Halted => squad.halted,
            Self::OutOfCombat | Self::OutOfCombatInSupply | Self::NearOwnVehicle | Self::InHomeSector => return None,
        })
    }
}

/// One passive of a squad, or one step of it.
#[derive(Debug, Clone)]
pub struct ConditionalPassive {
    /// The command-card ability that names it; empty where the game gives it no name.
    pub ability: &'static str,
    pub vet: u8,
    pub when: PassiveWhen,
    pub mods: VetRankModifiers,
    /// m/s.
    pub speed_add: f32,
    /// Its soldiers mend.
    pub mends: bool,
}

impl ConditionalPassive {
    /// Whether it holds for `squad`; `None` where only a match can tell.
    pub fn holds(&self, squad: &Standing) -> Option<bool> {
        if squad.vet < self.vet { Some(false) } else { self.when.holds(squad) }
    }
}

fn of(vet: u8, when: PassiveWhen, set: impl FnOnce(&mut VetRankModifiers)) -> ConditionalPassive {
    let mut mods = VetRankModifiers::default();
    set(&mut mods);
    ConditionalPassive { ability: "", vet, when, mods, speed_add: 0.0, mends: false }
}

/// Every passive of retail squad `stem` whose main weapon is `weapon`; `has` says which
/// upgrades it holds.
pub fn passives_of(stem: &str, weapon: &str, has: impl Fn(&str) -> bool) -> Vec<ConditionalPassive> {
    use PassiveWhen as When;
    let mut out = Vec::new();
    if stem == PENAL_BATTALION {
        let (accuracy, cooldown, received) = LAST_MAN_STEP;
        out.extend(LAST_MAN_MEMBERS.map(|most| ConditionalPassive {
            ability: LAST_MAN_ABILITY,
            ..of(LAST_MAN_VET, When::MembersAtMost(most), |m| {
                (m.accuracy_mult, m.cooldown_mult, m.received_accuracy_mult) = (accuracy, cooldown, received);
            })
        }));
    }
    if !has(sections::SECTION_ASSAULT_PACKAGE) {
        if sections::SECTION_OPEN_PENALTY.contains(&stem) {
            out.push(of(0, When::OutOfCover, |m| {
                (m.cooldown_mult, m.reload_mult) = (sections::SECTION_OPEN_COOLDOWN_MULT, sections::SECTION_OPEN_RELOAD_MULT);
            }));
        }
        if sections::SECTION_COVER_ARMOUR.contains(&stem) {
            out.push(of(0, When::InCover, |m| m.received_accuracy_mult = sections::SECTION_COVER_RECEIVED_ACCURACY));
        }
    }
    if m86::OSTRUPPEN.contains(&stem) {
        out.push(of(0, When::Always, |m| m.accuracy_mult = m86::OSTRUPPEN_ACCURACY));
        if weapon != m86::OSTRUPPEN_KAR98K {
            out.push(of(0, When::InCover, |m| m.accuracy_mult = m86::OSTRUPPEN_COVER_ACCURACY));
        }
    }
    if weapon == m86::SAPPER_STEN {
        for (squads, when) in [(m86::SAPPERS_STANDING, When::Halted), (m86::SAPPERS_IN_COVER, When::InCover)] {
            if squads.contains(&stem) {
                out.push(of(1, when, |m| (m.cooldown_mult, m.reload_mult) = m86::SAPPER_STEN_MULTS));
            }
        }
    }
    if m86::EXPOSED_GUN_CREWS.contains(&stem) {
        out.push(of(0, When::Always, |m| m.received_accuracy_mult = m86::EXPOSED_GUN_CREW_MULT));
    }
    out.extend(m86::TOUGH.iter().filter(|t| t.0 == stem).map(|t| of(0, When::Always, |m| m.received_damage_mult = t.1)));
    for &(_, sight, vet, when) in m86::SIGHT.iter().filter(|s| s.0 == stem) {
        let when = match when {
            SightWhen::Always => When::Always,
            SightWhen::InCover => When::InCover,
            SightWhen::Halted => When::Halted,
        };
        out.push(of(vet, when, |m| m.sight_add = sight));
    }
    if stem == m86::PANZERGRENADIERS {
        out.push(of(1, When::NearOwnVehicle, |m| (m.received_accuracy_mult, m.speed_mult) = m86::PANZERGRENADIER_ESCORT));
    }
    if stem == m86::FORTIFIED_AT_HOME.0 {
        out.push(of(0, When::InHomeSector, |m| m.received_damage_mult = m86::FORTIFIED_AT_HOME.1));
    }
    let kubelwagen = (m86::KUBELWAGEN_REGEN.0, m86::KUBELWAGEN_REGEN.1);
    for &(_, vet) in m86::REGEN.iter().chain([&kubelwagen]).filter(|r| r.0 == stem) {
        out.push(ConditionalPassive { mends: true, ..of(vet, When::OutOfCombat, |_| ()) });
    }
    if m86::HMG_HASTE.contains(&stem) {
        out.push(ConditionalPassive { speed_add: m86::HMG_HASTE_MPS, ..of(0, When::OutOfCombatInSupply, |_| ()) });
    }
    out
}

/// What the passives of `list` that hold for `squad` come to.
pub fn sum_of<'a>(list: impl IntoIterator<Item = &'a ConditionalPassive>, squad: &Standing) -> VetRankModifiers {
    let mut all = VetRankModifiers::default();
    for passive in list.into_iter().filter(|p| p.holds(squad) == Some(true)) {
        all.combine(&passive.mods);
    }
    all
}
