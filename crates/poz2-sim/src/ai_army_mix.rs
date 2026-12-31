//! An army that is more than one tank twice over.
//!
//! * **Guns against armour** ([`Rule::GunAnswer`]). Two enemy tanks were seen: two anti-tank
//!   guns, three for four of them, before anything else that is not a tank.
//! * **A mixed late army** ([`Rule::ArmyMix`]). The second tank of a kind waits until the army
//!   has the others that belong to it: the Oberkommando West its Walking Stuka and
//!   Jagdpanzer IV beside the Panzer IV, and Obersoldaten in place of the fourth Volksgrenadier
//!   squad.
//! * **Rockets on a nest of guns** ([`Rule::BlobRockets`]). Three crewed weapons in one place
//!   are what a Katyusha, a Panzerwerfer or a Walking Stuka is for.

use crate::ai::ai_elite::Unit;
use crate::ai::{count_with_queue, pop_ok};
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::dist;
use crate::ai_tactics::CounterNeeds;
use crate::{Faction, PlayerObservation, SimCommand, SquadRole};

use SquadRole as R;

/// The late army begins here (s).
const LATE_SECS: u64 = 720;
/// The bank is saved for a gun or a launcher that it lacks no more than this for (MP).
const SHORT_MP: f32 = 130.0;
/// ... and fuel; and no longer than this (s).
const SHORT_FUEL: f32 = 45.0;
const SAVES_SECS: u64 = 50;
/// So much manpower (MP) left over after a unit is nobody's.
const FLOATS_MP: f32 = 250.0;
/// Enemy crewed weapons this near (m) to one another make a nest.
const NEST_M: f32 = 45.0;
const NEST_GUNS: usize = 3;
/// A Soviet army with its line in the field trains a mortar from this second on.
const TUBE_SECS: u64 = 240;
/// Rifle squads an army has before it spends on anything here.
const LINE: usize = 3;

/// What the army has beside its first tank, in the order it comes: the unit, how many of its
/// role, and whether it is there for crewed weapons.
fn company(army: Faction) -> &'static [(Unit, usize, bool)] {
    const fn unit(role: R, n: usize) -> (Unit, usize, bool) {
        (Unit::Role(role), n, false)
    }
    const fn launcher(role: R) -> (Unit, usize, bool) {
        (Unit::Role(role), 1, true)
    }
    static SOVIET: [(Unit, usize, bool); 4] = [
        launcher(R::RocketArtillery),
        unit(R::TankDestroyer, 1),
        unit(R::LightTank, 3),
        unit(R::TankDestroyer, 2),
    ];
    static OST: [(Unit, usize, bool); 5] = [
        launcher(R::RocketArtillery),
        unit(R::TankDestroyer, 1),
        (Unit::Retail("brummbar_squad_mp"), 1, true),
        unit(R::LightTank, 2),
        unit(R::TankDestroyer, 2),
    ];
    static WEST: [(Unit, usize, bool); 5] = [
        launcher(R::RocketArtillery),
        unit(R::AssaultGun, 1),
        unit(R::LightTank, 2),
        unit(R::TankDestroyer, 1),
        unit(R::AssaultGun, 2),
    ];
    static US: [(Unit, usize, bool); 4] = [
        unit(R::TankDestroyer, 1),
        launcher(R::AssaultGun),
        unit(R::LightTank, 3),
        unit(R::TankDestroyer, 2),
    ];
    static UK: [(Unit, usize, bool); 3] = [
        unit(R::TankDestroyer, 1),
        unit(R::LightTank, 3),
        unit(R::TankDestroyer, 2),
    ];
    match army {
        Faction::Soviet => &SOVIET,
        Faction::Wehrmacht => &OST,
        Faction::Okw => &WEST,
        Faction::UsForces => &US,
        Faction::British => &UK,
    }
}

fn role_of(cmd: &SimCommand) -> Option<R> {
    match cmd {
        SimCommand::Produce { role } => Some(*role),
        SimCommand::ProduceVariant { variant } => Some(variant.role()),
        SimCommand::ProduceRetail { sbps } => crate::roster_unit(sbps).map(|u| u.role),
        _ => None,
    }
}

fn armour(role: R) -> bool {
    matches!(role, R::LightTank | R::TankDestroyer | R::AssaultGun)
}

/// The most enemy crewed weapons near one of them, seen in the last half minute.
fn nest(obs: &PlayerObservation) -> usize {
    let guns: Vec<_> = (obs.enemies.iter())
        .filter(|e| e.role.is_team_weapon() && e.models > 0)
        .collect();
    (guns.iter())
        .map(|g| {
            let near = |o: &&&crate::ObservedEnemy| dist((o.x, o.z), (g.x, g.z)) <= NEST_M;
            guns.iter().filter(near).count()
        })
        .max()
        .unwrap_or(0)
}

impl AiM86 {
    /// What the army trains in place of `pick`: `held` says that its manpower is spoken for,
    /// and `goal_fuel` what it saves for.
    pub(crate) fn mix(
        &mut self,
        obs: &PlayerObservation,
        army: Faction,
        needs: CounterNeeds,
        pick: Option<SimCommand>,
        held: bool,
        goal_fuel: f32,
    ) -> Option<SimCommand> {
        let own = self.mixed(obs, army, needs, pick, held);
        if held {
            return own;
        }
        // Nothing ordered with enemy armour about and no gun against it: the ladder saves for one.
        let guns = count_with_queue(obs, R::AtGun) + count_with_queue(obs, R::TankDestroyer);
        if own.is_none() && guns == 0 && needs.armor() > 0 {
            return None;
        }
        let wanted = own.as_ref().and_then(role_of);
        self.lean(obs, own, wanted, goal_fuel)
    }

    fn mixed(
        &mut self,
        obs: &PlayerObservation,
        army: Faction,
        needs: CounterNeeds,
        pick: Option<SimCommand>,
        held: bool,
    ) -> Option<SimCommand> {
        let count = |role: R| count_with_queue(obs, role);
        let r = &obs.resources;
        let pays = |unit: Unit| {
            let (mp, mun, fuel) = unit.cost(obs);
            r.manpower >= mp + 20.0 && r.munitions >= mun && r.fuel >= fuel
        };
        let can = |unit: Unit| unit.unlocked(obs) && pop_ok(obs, unit.role());
        let wanted = pick.as_ref().and_then(role_of);
        let tank = wanted.is_some_and(armour);
        let line = count(R::LineInfantry) + count(R::EliteInfantry);
        if line < LINE || held || self.saves_for_heavy(obs) {
            return pick;
        }
        // The next rifle squad waits for the men the commander can send.
        if matches!(wanted, None | Some(R::LineInfantry))
            && self
                .raids
                .price
                .is_some_and(|mp| mp - r.manpower <= SHORT_MP)
        {
            return None;
        }
        let gun = Unit::Role(R::AtGun);
        let guns = match needs.armor() {
            0 | 1 => 1,
            2 | 3 => 2,
            _ => 3,
        };
        if self.has(Rule::GunAnswer)
            && !tank
            && needs.armor() >= 1
            && count(R::AtGun) < guns
            && can(gun)
        {
            if pays(gun) {
                if wanted != Some(R::AtGun) {
                    self.count(Rule::GunAnswer);
                }
                return Some(gun.command());
            }
            if gun.cost(obs).0 + 20.0 - r.manpower <= SHORT_MP {
                return None;
            }
        }
        // The one army whose mortar lights up what it cannot see gets one to do it.
        let tube = Unit::Role(R::Mortar);
        if self.has(Rule::ProbeFlares)
            && army == Faction::Soviet
            && !tank
            && line > LINE
            && obs.tick >= TUBE_SECS * SEC
            && count(R::Mortar) < 1
            && can(tube)
            && pays(tube)
        {
            return Some(tube.command());
        }
        let tanks = count(R::LightTank) + count(R::TankDestroyer) + count(R::AssaultGun);
        let rockets = Unit::Role(R::RocketArtillery);
        if self.has(Rule::BlobRockets)
            && tanks >= 1
            && count(R::RocketArtillery) < 1
            && can(rockets)
            && nest(obs) >= NEST_GUNS
            && pays(rockets)
        {
            self.count(Rule::BlobRockets);
            return Some(rockets.command());
        }
        if !self.has(Rule::ArmyMix) {
            return pick;
        }
        if let Some(role) = wanted.filter(|r| armour(*r) && count(*r) >= 1) {
            let soft = (obs.enemies.iter())
                .filter(|e| e.role.is_team_weapon())
                .count()
                >= 2
                || needs.machine_guns >= 2;
            let next = (company(army).iter())
                .filter(|(unit, n, guns)| count(unit.role()) < *n && (soft || !guns))
                .map(|c| c.0)
                .find(|unit| {
                    let (mp, mun, fuel) = unit.cost(obs);
                    can(*unit)
                        && r.munitions >= mun
                        && mp - r.manpower <= SHORT_MP
                        && fuel - r.fuel <= SHORT_FUEL
                });
            if let Some(unit) = next.filter(|u| u.role() != role) {
                if pays(unit) {
                    self.note(Rule::ArmyMix, 0, obs.tick);
                    self.done.remove(&(Rule::ArmyMix, 1));
                    return Some(unit.command());
                }
                // What is dearer than the tank is saved for, but not for ever.
                let since = *self.done.entry((Rule::ArmyMix, 1)).or_insert(obs.tick);
                if obs.tick.saturating_sub(since) <= SAVES_SECS * SEC {
                    return None;
                }
                if obs.tick.saturating_sub(since) > 4 * SAVES_SECS * SEC {
                    self.done.remove(&(Rule::ArmyMix, 1));
                }
            }
        }
        let elite = Unit::Role(R::EliteInfantry);
        if matches!(wanted, None | Some(R::LineInfantry))
            && matches!(army, Faction::Okw | Faction::Wehrmacht)
            && obs.tick >= LATE_SECS * SEC
            && count(R::LineInfantry) >= LINE
            && count(R::EliteInfantry) < 3
            && can(elite)
            && pays(elite)
            && (wanted.is_some() || r.manpower >= elite.cost(obs).0 + FLOATS_MP)
        {
            self.count(Rule::ArmyMix);
            return Some(elite.command());
        }
        pick
    }
}
