//! What the AI saves for, arms its squads with and techs to.
//!
//! * **Weapons, tiers and tanks are saved for** ([`AiM85::arm`], [`AiM85::side_tech`],
//!   [`own_path`], [`AiM85::light_vehicle`]; BUG-533, 537, 545, 548), cards and shells go
//!   where they hit somebody ([`AiM85::still_target`], [`AiM85::shell_target`]; BUG-536,
//!   547).
//! * **Every order is paid for** ([`Purse`], BUG-553): a purchase finds the bank as the
//!   orders of the same think before it leave it, and a man on his way is not ordered twice.

use crate::{
    dist_sq, BuildingKind, BuildingTech, Faction, ObservedEnemy, ObservedSquad, PlayerObservation,
    SimCommand, SquadId, SquadRole, SquadUpgrade,
};
use crate::ai::TechStep;
use crate::ai::ai_elite::Unit;
use crate::ai_capture_discipline::own;
use crate::ai_healing::{FORWARD_ASSEMBLY, FORWARD_ASSEMBLY_MP, MEDICS_MUN};
use crate::ai_infantry_contact::sits_in_house;
use crate::ai_objectives::{foe_strength, AiM85, SEC};
use crate::ai_observed_match::ArmsOffer;
use crate::doctrine::DoctrineAbility;

/// Whether the off-map strike `card` lays nothing but smoke.
pub(crate) fn only_smoke(card: &DoctrineAbility) -> bool {
    if card.is_smoke_plane_run() {
        return true;
    }
    let book = crate::indirect::indirect_fire::offline_book();
    book.strikes.get(card.rgd_path).is_some_and(|b| {
        !b.groups.is_empty()
            && b.groups.iter().all(|g| {
                book.shells
                    .get(&g.weapon)
                    .is_some_and(|s| s.cycle.damage <= 0.0 && s.smoke_secs > 0.0)
            })
    })
}

/// A squad is not offered another weapon for this long: the last one is being fitted, or it
/// is on its way to the racks.
const ARM_AGAIN_TICKS: u64 = 20 * SEC;
/// Squads this near (m) to the base go and fetch a weapon.
const RACK_WALK_M: f32 = 45.0;
/// How much later a squad's second weapon of a kind comes than another squad's first.
const SECOND_WEAPON: f32 = 0.15;

impl AiM85 {
    /// Munitions that are not there for anything but the next weapon.
    pub(crate) fn saving(&self) -> f32 {
        self.saving
    }

    /// Nothing is saved for a weapon any more.
    pub(crate) fn spend_all(&mut self) {
        self.saving = 0.0;
    }

    /// BUG-533: the next weapon for a squad, an LMG or assault rifles first, an anti-tank
    /// weapon when enemy `armor` was seen and too few squads carry one.
    ///
    /// The old rule wrote a squad down as armed whether the order was carried out or not, and
    /// US and British squads can only be armed at the racks: not one of them ever was. The
    /// munitions went into smoke cards, buffs and grenades instead.
    ///
    /// The second value tells whether the squad has to walk to a rack for it, which no `busy`
    /// one is sent to.
    pub(crate) fn arm(
        &mut self,
        obs: &PlayerObservation,
        armor: usize,
        busy: &dyn Fn(u32) -> bool,
    ) -> Option<(SimCommand, bool)> {
        use SquadUpgrade as U;
        self.saving = 0.0;
        let hunters = obs.m66.anti_tank.len();
        let rank = |o: &ArmsOffer, sq: &ObservedSquad| -> f32 {
            let line = if sq.role == SquadRole::Pioneer {
                0.4
            } else {
                1.0
            };
            match o.upgrade {
                U::Mg42Lmg | U::Stg44 | U::Bar | U::Bren | U::Dp28 => line,
                U::SevenMan if self.late_men => 1.2,
                U::SevenMan | U::QuadFifty => 0.8,
                U::Ptrs | U::Panzerschreck | U::Bazooka | U::Piat => {
                    if armor > hunters {
                        1.3 * line
                    } else {
                        0.0
                    }
                }
                // BUG-558: one an army, once the enemy sits in a house; the squad nearest to
                // it gets it.
                U::Flamethrower if obs.m85.flamers.is_empty() => obs
                    .enemies
                    .iter()
                    .filter(|e| sits_in_house(e))
                    .map(|e| dist_sq(e.x, e.z, sq.x, sq.z).sqrt())
                    .min_by(f32::total_cmp)
                    .map_or(0.0, |d| 1.05 - d / 2000.0),
                U::Flamethrower | U::MineSweeper | U::AmbushCamo => 0.0,
            }
        };
        let best = obs
            .m85
            .arms
            .iter()
            .filter_map(|o| {
                let sq = own(obs, o.squad)?;
                let fresh = self
                    .armed
                    .get(&o.squad)
                    .is_some_and(|t| obs.tick.saturating_sub(*t) < ARM_AGAIN_TICKS);
                if fresh || sq.retreating || o.away > 0.0 && busy(o.squad) {
                    return None;
                }
                let r = rank(o, sq);
                // Every squad gets its first weapon before one gets its second.
                let later = if o.second { SECOND_WEAPON } else { 0.0 };
                (r > 0.0).then_some((r - later - o.away / 1000.0, o, sq))
            })
            .max_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(b.1.squad.cmp(&a.1.squad))
                    .then(b.1.upgrade.label().cmp(a.1.upgrade.label()))
            });
        let (_, offer, sq) = best?;
        self.saving = offer.munitions;
        if obs.resources.munitions < offer.munitions + 5.0 {
            return None;
        }
        if offer.away > 0.0 {
            // British squads walk to the rack by themselves; US squads are armed when they
            // are home anyway.
            if obs.faction != Some(Faction::British) || offer.away > RACK_WALK_M || sq.in_combat {
                return None;
            }
        }
        self.saving = 0.0;
        self.armed.insert(offer.squad, obs.tick);
        let order = SimCommand::UpgradeSquad {
            squad_id: offer.squad,
            upgrade: offer.upgrade,
        };
        Some((order, offer.away > 0.0))
    }

    /// BUG-533: the research that opens the weapon racks (or puts Molotovs and anti-tank
    /// grenades into Soviet hands) comes right after the first post, not after the tanks.
    pub(crate) fn side_tech(&self, obs: &PlayerObservation, army: Faction) -> Option<SimCommand> {
        use BuildingTech as T;
        // Medics first: a squad comes home thirteen times in twenty minutes, and the men who
        // lived went back to the front with their wounds.
        let wanted: &[T] = match army {
            Faction::Soviet => &[T::SovietFieldInfirmary, T::SovietGrenadePackage],
            Faction::Okw => &[T::OkwBattlegroupMedics],
            Faction::UsForces => &[T::UsfWeaponRacks],
            Faction::British => &[T::BritishWeaponRacks],
            Faction::Wehrmacht => return None,
        };
        let line = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.role == SquadRole::LineInfantry
                    || self.officers
                        && army == Faction::UsForces
                        && s.role == SquadRole::EliteInfantry
            })
            .count();
        let post = army == Faction::Soviet
            || obs.built_structures.contains(&BuildingKind::Barracks)
            // Milestone 86: the Captain's post will do as well as the Lieutenant's.
            || self.officers
                && army == Faction::UsForces
                && obs.built_structures.contains(&BuildingKind::SupportDepot);
        if !post
            || line < 3
            || !obs.building_techs_researching.is_empty()
            || !obs.faction_techs_researching.is_empty()
        {
            return None;
        }
        let tech = *wanted.iter().find(|t| !obs.building_techs.contains(t))?;
        let (mp, _, fuel) = tech.cost();
        let ready = obs.building_techs_available.contains(&tech)
            && obs.resources.manpower >= mp + 40.0
            && obs.resources.fuel >= fuel;
        ready.then_some(SimCommand::ResearchBuildingTech { tech })
    }

    /// Where shells that take some seconds to fall do the most harm: the middle of the
    /// strongest group of enemies that have stood still for a while, with nobody of ours
    /// near. Returns the spot and what stands there ([`foe_strength`]).
    pub(crate) fn still_target(
        &self,
        obs: &PlayerObservation,
        radius: f32,
    ) -> Option<(f32, f32, f32)> {
        self.still_target_among(obs, radius, |_| true)
    }

    /// PT-20: [`Self::still_target`] among enemies on foot alone, for what does nothing to a
    /// vehicle: propaganda shells frighten men, not tanks.
    pub(crate) fn still_infantry(
        &self,
        obs: &PlayerObservation,
        radius: f32,
    ) -> Option<(f32, f32, f32)> {
        self.still_target_among(obs, radius, |e| !e.role.is_vehicle())
    }

    fn still_target_among(
        &self,
        obs: &PlayerObservation,
        radius: f32,
        counts: impl Fn(&ObservedEnemy) -> bool,
    ) -> Option<(f32, f32, f32)> {
        let still = |e: &&ObservedEnemy| {
            counts(e)
                && e.ticks_since_seen <= 2 * SEC
                && self
                    .stands
                    .get(&e.squad_id)
                    .is_some_and(|s| obs.tick.saturating_sub(s.since) >= 3 * SEC)
        };
        let clear = |x: f32, z: f32| {
            let near = (radius + 12.0) * (radius + 12.0);
            !obs.own_squads
                .iter()
                .any(|o| dist_sq(o.x, o.z, x, z) <= near)
                && !obs
                    .m71
                    .allies
                    .iter()
                    .any(|a| dist_sq(a.x, a.z, x, z) <= near)
        };
        obs.enemies
            .iter()
            .filter(still)
            .filter(|e| clear(e.x, e.z))
            .map(|e| {
                let worth: f32 = obs
                    .enemies
                    .iter()
                    .filter(still)
                    .filter(|o| dist_sq(o.x, o.z, e.x, e.z) <= radius * radius)
                    .map(foe_strength)
                    .sum();
                (worth, e)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.squad_id.cmp(&a.1.squad_id)))
            .map(|(worth, e)| (e.x, e.z, worth))
    }
}

// ---------------------------------------------------------------------------- what to build

/// BUG-537: line squads come before the second squad of engineers, until there is a tank to
/// repair: engineers in the front line lost every fight they got into (BUG-541).
pub(crate) const LINE_BEFORE_ENGINEERS: usize = 5;
/// BUG-537: before enemy armour is seen the first anti-tank gun waits for this second of the
/// match. It came at minute six and stood about until the first vehicle in minute fourteen.
pub(crate) const FIRST_AT_GUN_SECS: u64 = 720;

/// BUG-537: the order in which an army of level 10+ builds its tiers. The Soviet Barracks
/// (tier one) went up in every match and never trained anybody: Conscripts come from the
/// HQ, and tier three needs only one of the two early buildings.
///
/// BUG-609: the Oberkommando West sends its first truck out for the Mechanized headquarters
/// and the Luchs, the second for the Panzer headquarters, and has its medics and infantry guns
/// last. With these first it had its light tank six minutes later and won 38% of 480 matches
/// against the other armies; so it wins 51%.
pub(crate) fn own_path(army: Faction) -> Vec<TechStep> {
    let mut path = crate::ai::tech_path(army);
    let barracks = TechStep::Build(BuildingKind::Barracks);
    match army {
        Faction::Soviet => path.retain(|s| *s != barracks),
        Faction::Okw => path.sort_by_key(|s| *s == barracks),
        _ => {}
    }
    path
}

/// [`crate::ai_ladder::Rule::LeanTech`]: the path of an army that does better without its middle
/// tier until its armour stands.
///
/// The Oberkommando West goes from the Battlegroup headquarters, its medics and infantry guns,
/// straight to the Panzer headquarters: 48 of a hundred matches one against one, where its
/// [`own_path`] won 21 and the Mechanized headquarters first 40. No other order the Soviets,
/// the Wehrmacht or the US Forces tried did better than their own over a full match.
pub(crate) fn lean_path(army: Faction) -> Option<Vec<TechStep>> {
    use BuildingKind as B;
    let order = [B::Barracks, B::MotorPool, B::SupportDepot];
    (army == Faction::Okw).then(|| order.map(TechStep::Build).to_vec())
}

impl AiM85 {
    pub(crate) fn tech_path(&self, army: Faction) -> Vec<TechStep> {
        self.path.clone().unwrap_or_else(|| own_path(army))
    }
}

// ---------------------------------------------------------------------------- BUG-553

/// An own squad short of men, beside a building that sends it one.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Refill {
    pub squad: SquadId,
    /// Manpower the next man costs.
    pub price: f32,
}

/// BUG-553: the bank as the next purchase of a think finds it.
///
/// Every rule that buys something looked at the whole bank, whatever the rules before it had
/// spent in the same think. One light vehicle in seven was refused for want of the price of a
/// soldier ordered a moment before, and was not ordered again for six minutes. A Wehrmacht
/// army whose last engineers had died founded a Motor Pool nobody could build, was refused
/// new engineers for want of that money, took the Motor Pool back, and began again: every
/// second, until the match was over.
pub(crate) struct Purse {
    pub(crate) left: PlayerObservation,
    pub(crate) army: Faction,
    billed: usize,
}

impl Purse {
    pub(crate) fn new(obs: &PlayerObservation, army: Faction) -> Self {
        Self {
            left: obs.clone(),
            army,
            billed: 0,
        }
    }

    /// What the player sees, with the bank as this think's orders so far, `cmds`, leave it.
    pub(crate) fn after(&mut self, cmds: &[SimCommand]) -> &PlayerObservation {
        for cmd in cmds.get(self.billed..).unwrap_or_default() {
            let (mp, mun, fuel) = price(&self.left, self.army, cmd);
            let bank = &mut self.left.resources;
            bank.manpower -= mp;
            bank.munitions -= mun;
            bank.fuel -= fuel;
        }
        self.billed = cmds.len();
        &self.left
    }

    /// Take off what the rules of Milestone 86 spent: they keep the account themselves, for
    /// their orders replace some that were billed, and these are not billed again.
    pub(crate) fn settle(&mut self, manpower: f32, munitions: f32, cmds: &[SimCommand]) {
        self.left.resources.manpower -= manpower;
        self.left.resources.munitions -= munitions;
        self.billed = cmds.len();
    }

    /// Set `manpower` aside: nothing else is bought with it in this think.
    pub(crate) fn keep(&mut self, manpower: f32) {
        self.left.resources.manpower -= manpower;
    }
}

/// `(manpower, munitions, fuel)` an order costs, as far as the AI buys with it before or
/// among its purchases.
pub(crate) fn price(obs: &PlayerObservation, army: Faction, cmd: &SimCommand) -> (f32, f32, f32) {
    use SimCommand as C;
    let munitions = |n: f32| (0.0, n, 0.0);
    match cmd {
        C::Reinforce { squad_id } => {
            let man = obs.m85.refills.iter().find(|r| r.squad == *squad_id);
            (man.map_or(0.0, |r| r.price), 0.0, 0.0)
        }
        C::Produce { role } => crate::ai::unit_cost(obs, *role),
        C::ProduceVariant { variant } => Unit::Variant(*variant).cost(obs),
        C::ProduceRetail { sbps } => {
            crate::roster_unit(sbps).map_or((0.0, 0.0, 0.0), |u| (u.manpower, u.munitions, u.fuel))
        }
        C::BuildStructure { kind, .. } => {
            let (mp, fuel) =
                crate::construction::okw_supply_trucks::base_building_price(army, *kind);
            (mp, 0.0, fuel)
        }
        C::BuildFieldDefense { kind, .. } => kind.cost(),
        C::BuildRetailConstruction { ebp, .. } if ebp == FORWARD_ASSEMBLY => {
            (FORWARD_ASSEMBLY_MP, 0.0, 0.0)
        }
        C::ResearchBuildingTech { tech } => tech.cost(),
        C::ResearchFactionTech { tech } => tech.cost(),
        C::ResearchUpgrade { upgrade } => upgrade.cost_for_faction(army),
        C::UpgradeSquadCommander { upgrade, .. } => upgrade.cost(),
        C::UpgradeSquad { squad_id, upgrade } => {
            let mut offers = obs.m85.arms.iter();
            munitions(
                offers
                    .find(|o| o.squad == *squad_id && o.upgrade == *upgrade)
                    .map_or(0.0, |o| o.munitions),
            )
        }
        C::UpgradeBunker { .. } => munitions(MEDICS_MUN),
        C::ThrowGrenade { squad_id, .. } => munitions(
            (obs.m85.throws.iter())
                .find(|t| t.squad == *squad_id)
                .map_or(30.0, |t| t.munitions),
        ),
        C::PopVehicleSmoke { .. } => munitions(30.0),
        C::ThrowAtGrenade { .. } => munitions(crate::ai::AI_SNARE_MUN),
        C::ThrowSmoke { .. } | C::ActivateOorah { .. } => munitions(15.0),
        _ => (0.0, 0.0, 0.0),
    }
}
