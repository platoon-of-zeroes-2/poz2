//! How the AI fights with armor (v0.88.0). The tactical lab ([`crate::tactical_lab`]) showed
//! where tanks were lost, and every rule here was kept because its lab figures improved.
//!
//! * **Tank destroyers wait** ([`Rule::TankReserve`]): behind the infantry, at the reach of
//!   their long gun, and back out of the reach of a tank they outrange. They used to drive to
//!   27 m from the nearest enemy like every other vehicle, in front of their own squads. The
//!   Panther is one of them.
//! * **They shell from there** ([`Rule::ReserveShells`]): an SU-76 with no tank about lobs its
//!   barrage at machine guns, anti-tank guns and crowds that stand still.
//! * **Armor first** ([`Rule::ArmorFirst`]): a gun that goes through armor shoots at vehicles
//!   while one is near ("Prioritize Vehicles"), and at anything when none is.
//! * **Light guns hunt light armor** ([`Rule::LightHunt`]): an AEC, a Puma or a Stuart drives
//!   at the light vehicle it beats, and round anti-tank guns.
//! * **Repairs come first**: a tank that got away is mended behind the line and not in the
//!   yard ([`Rule::ForwardRepair`]), engineers leave their errands for it, two squads to a tank
//!   ([`Rule::MendFirst`]), and one that is a weld short of standing another anti-tank round
//!   gets that weld at the front ([`Rule::TouchRepair`]).
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai::TacticalAiController;
use crate::ai_ladder::{Rule, SEC};
use crate::ai_tactics::kite_point;
use crate::ai_observed_enemies::RetreatPointKind;
use crate::squad_kits::AbilityArchetype;
use crate::{
    ObservedEnemy, ObservedSquad, OrderKind, PlayerId, PlayerObservation, SimCommand, SimWorld,
    Squad, SquadId, SquadRole, dist_sq,
};

pub(crate) type At = (f32, f32);

pub(crate) fn gap(a: At, b: At) -> f32 {
    dist_sq(a.0, a.1, b.0, b.1).sqrt()
}

/// The point `far` metres from `from` on the way to `to`.
pub(crate) fn along(from: At, to: At, far: f32) -> At {
    let d = gap(from, to).max(0.1);
    (
        from.0 + (to.0 - from.0) / d * far,
        from.1 + (to.1 - from.1) / d * far,
    )
}

// ---------------------------------------------------------------------------- the view

/// What a hull is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HullClass {
    /// A tank destroyer: a long gun that is wasted on infantry.
    Hunter,
    /// A tank that fights everything.
    Tank,
    /// A light vehicle whose gun goes through other light vehicles.
    LightGun,
    /// Any other light vehicle.
    Light,
    /// Gives an aura to those round it.
    Command,
    /// Rockets and howitzers.
    Battery,
    /// An anti-tank gun, for the enemy's side of the view.
    Gun,
}

/// Lighter hulls than this (hit points) are light vehicles.
const LIGHT_HULL_HP: f32 = 450.0;
/// The tank destroyers, by unit type.
const HUNTERS: [&str; 10] = [
    "m10_tank_destroyer",
    "m36_tank_destroyer",
    "firefly",
    "su-76m",
    "su-85",
    "stug_iii_squad",
    "jagdpanzer",
    "elefant",
    "jagdtiger",
    // Two in three shots of its gun at men miss, and it dies to snares like any other.
    "panther",
];
const COMMANDERS: [&str; 2] = ["panzer_iv_command", "panther_commander"];
/// A gun that goes through this much armor (at its near range) is for vehicles.
const LIGHT_GUN_PEN: f32 = 35.0;

/// A tank with a gun like this (its penetration near) saves it for armor as well.
const TANK_GUN_PEN: f32 = 180.0;

/// Duels are reckoned at this distance (m).
const DUEL_M: f32 = 32.0;

impl HullClass {
    fn of(s: &Squad) -> Self {
        let has = |names: &[&str]| names.iter().any(|n| s.retail_squad.contains(n));
        if s.role == SquadRole::AtGun {
            Self::Gun
        } else if s.role == SquadRole::RocketArtillery {
            Self::Battery
        } else if has(&COMMANDERS) {
            Self::Command
        } else if has(&HUNTERS) {
            Self::Hunter
        } else if s.max_hp() >= LIGHT_HULL_HP {
            Self::Tank
        } else if s.weapon.pen_near >= LIGHT_GUN_PEN {
            Self::LightGun
        } else {
            Self::Light
        }
    }
}

/// A vehicle as a player who knows the unit sees it: its health bar and what it can do.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hull {
    pub squad: SquadId,
    pub class: HullClass,
    pub hp: f32,
    pub max_hp: f32,
    pub front: f32,
    /// How easy it is to hit (retail target size).
    pub size: f32,
    /// Its main gun: reach (m), damage and penetration of a round, its accuracy against size
    /// 1, and rounds a second.
    pub range: f32,
    pub damage: f32,
    pub pen: f32,
    pub accuracy: f32,
    pub rounds: f32,
    /// How far (rad) to either side of the nose the gun lays, for one without a turret.
    pub half_arc: Option<f32>,
    /// "Prioritize Vehicles" is on; `None` for a unit without that button.
    pub vehicles_only: Option<bool>,
}

impl Hull {
    fn of(s: &Squad) -> Self {
        let w = &s.weapon;
        let accuracy = w.interp_accuracy(DUEL_M);
        let per_hit = (w.damage * accuracy).max(1e-4);
        Self {
            squad: s.id,
            class: HullClass::of(s),
            hp: s.total_hp(),
            max_hp: s.max_hp(),
            front: s.armor_front,
            size: s.target_size,
            range: w.range_far,
            damage: w.damage,
            pen: (w.pen_near + w.pen_far) * 0.5,
            accuracy,
            rounds: crate::combat::weapon_cycle::fielded_cyclic_dps(w, DUEL_M) / per_hit,
            half_arc: crate::vehicle_arcs::main_gun_half_arc_deg(s).map(f32::to_radians),
            vehicles_only: None,
        }
    }

    /// Seconds this gun takes to destroy `foe` from the front.
    pub fn kills_in(&self, foe: &Self) -> f32 {
        let through = (self.pen / foe.front.max(1.0)).clamp(0.01, 1.0);
        let hits = (self.accuracy * foe.size).min(1.0) * self.rounds;
        let needs = (foe.hp / self.damage.max(0.1)).ceil().max(1.0);
        needs / (hits * through).max(1e-4)
    }
}

/// Armor in sight.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ArmorView {
    /// The player's vehicles.
    pub own: Vec<Hull>,
    /// Enemy vehicles and anti-tank guns the player sees now.
    pub foes: Vec<Hull>,
}

impl ArmorView {
    pub(crate) fn mine(&self, id: SquadId) -> Option<&Hull> {
        self.own.iter().find(|h| h.squad == id)
    }

    pub(crate) fn foe(&self, id: SquadId) -> Option<&Hull> {
        self.foes.iter().find(|h| h.squad == id)
    }
}

impl SimWorld {
    pub(crate) fn armor_view(&self, player: PlayerId) -> ArmorView {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let alive = |s: &&Squad| s.models > 0 && s.boarded_in.is_none();
        let switch = |s: &Squad| {
            let has = s.supports_prioritize_vehicles()
                && self
                    .squad_kit(s)
                    .is_some_and(|k| k.has_archetype(AbilityArchetype::Prioritize));
            has.then_some(s.prioritize_vehicles)
        };
        ArmorView {
            own: self
                .squads
                .values()
                .filter(alive)
                .filter(|s| s.owner == player && s.role.is_vehicle())
                .map(|s| Hull {
                    vehicles_only: switch(s),
                    ..Hull::of(s)
                })
                .collect(),
            foes: self
                .squads
                .values()
                .filter(alive)
                .filter(|s| s.team != team && !s.abandoned_vehicle)
                .filter(|s| s.role.is_vehicle() || s.role == SquadRole::AtGun)
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(Hull::of)
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------- the state

/// What the armor rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiArmor {
    /// When "Prioritize Vehicles" was last pressed for a vehicle.
    switched: BTreeMap<SquadId, u64>,
    /// The enemy vehicle one of ours is after.
    prey: BTreeMap<SquadId, SquadId>,
    /// The light vehicle a light gun hunts.
    hunting: BTreeMap<SquadId, SquadId>,
    /// Until when a tank destroyer stands still for its barrage.
    shelling: BTreeMap<SquadId, u64>,
}

impl AiArmor {
    /// Whether light gun `id` is after enemy vehicle `foe`.
    pub(crate) fn hunts(&self, id: SquadId, foe: SquadId) -> bool {
        self.hunting.get(&id) == Some(&foe)
    }

    pub(crate) fn is_hunting(&self, id: SquadId) -> bool {
        self.hunting.contains_key(&id)
    }
}

/// Where a rule wants a vehicle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Post {
    /// Right here.
    Stand,
    /// Whatever it is doing.
    Hold,
    /// Right here, into the ground or out of it ([`crate::ai_late_game`]).
    DigIn,
    /// Right here, with a barrage on that spot.
    Shell(At),
    /// There, backwards if `back`; else it ends up facing `face`.
    Drive {
        to: At,
        back: bool,
        face: Option<At>,
    },
}

/// Seconds an enemy vehicle that drove out of sight is still about where it was.
const FRESH_SECS: u64 = 5;
/// An anti-tank gun stays where it was seen for longer.
const GUN_SECS: u64 = 25;
/// Reach (m) of an anti-tank gun and of most tanks.
const GUN_REACH_M: f32 = 60.0;
const TANK_REACH_M: f32 = 42.0;

/// What a hurt vehicle does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Withdraws {
    /// It waits here for the engineers: nobody is about.
    Waits,
    /// It drives on.
    On,
}

/// What a vehicle finds round it.
struct Field<'a> {
    here: At,
    /// Unit vector to the enemy's headquarters.
    front: At,
    /// Enemy vehicles.
    armor: Vec<&'a ObservedEnemy>,
    /// Enemy infantry that fights.
    foot: Vec<&'a ObservedEnemy>,
    guns: Vec<&'a ObservedEnemy>,
    /// Own infantry that holds the ground.
    screen: Vec<&'a ObservedSquad>,
}

fn place(e: &ObservedEnemy) -> At {
    (e.x, e.z)
}

impl<'a> Field<'a> {
    fn new(obs: &'a PlayerObservation, sq: &ObservedSquad) -> Self {
        let here = (sq.x, sq.z);
        let foe_hq = obs
            .m68b
            .retreat_points
            .iter()
            .filter(|p| p.kind == RetreatPointKind::Hq)
            .map(|p| (p.x, p.z))
            .min_by(|a, b| gap(*a, here).total_cmp(&gap(*b, here)))
            .unwrap_or((-obs.hq.0, -obs.hq.1));
        let d = gap(obs.hq, foe_hq).max(1.0);
        let front = ((foe_hq.0 - obs.hq.0) / d, (foe_hq.1 - obs.hq.1) / d);
        let seen = |secs: u64| {
            obs.enemies
                .iter()
                .filter(move |e| e.models > 0 && e.ticks_since_seen <= secs * SEC)
        };
        Self {
            here,
            front,
            armor: seen(FRESH_SECS).filter(|e| e.role.is_vehicle()).collect(),
            foot: seen(3)
                .filter(|e| !e.role.is_vehicle() && !e.role.is_team_weapon())
                .filter(|e| !obs.m85.fleeing.contains(&e.squad_id))
                .collect(),
            guns: seen(GUN_SECS)
                .filter(|e| e.role == SquadRole::AtGun)
                .collect(),
            screen: obs
                .own_squads
                .iter()
                .filter(|s| s.models > 0 && !s.retreating)
                .filter(|s| {
                    matches!(
                        s.role,
                        SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
                    )
                })
                .filter(|s| gap((s.x, s.z), obs.hq) > 34.0)
                .collect(),
        }
    }

    /// How far forward `at` lies.
    fn depth(&self, at: At) -> f32 {
        at.0 * self.front.0 + at.1 * self.front.1
    }

    /// Whether own infantry near `at` stands further forward.
    fn screened(&self, at: At) -> bool {
        self.screen
            .iter()
            .map(|s| (s.x, s.z))
            .any(|s| gap(s, at) <= SCREEN_M && self.depth(s) >= self.depth(at) + 2.0)
    }

    /// Whether an anti-tank gun reaches `at`.
    fn gunned(&self, at: At) -> bool {
        self.guns.iter().any(|g| gap(place(g), at) <= GUN_REACH_M)
    }

    fn nearest_foot(&self, at: At) -> Option<(f32, &ObservedEnemy)> {
        self.foot
            .iter()
            .map(|e| (gap(place(e), at), *e))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)))
    }
}

// ---------------------------------------------------------------------------- the rules

/// Own infantry this near (m) covers a tank destroyer.
const SCREEN_M: f32 = 42.0;
/// A tank destroyer backs away from infantry nearer than this (m), to the second.
const HUNTER_SHY_M: f32 = 28.0;
const HUNTER_CLEAR_M: f32 = 40.0;
/// It waits this far (m) behind the squad it follows.
const RESERVE_M: f32 = 18.0;
/// It shells what is worth this much ([`crate::ai_objectives::AiM85::shell_target`]: a machine gun
/// that has settled is 1.6), and stands still this long for it.
const RESERVE_SHELLS_WORTH: f32 = 1.5;
const RESERVE_SHELLS_SECS: u64 = 10;
/// It looks for prey this far (m) round it.
const HUNTER_LOOKS_M: f32 = 95.0;
/// A hurt vehicle is mended where no enemy was within this (m) lately, this much more to stop
/// there, and own infantry stands this far (m) in front.
const REFUGE_M: f32 = 68.0;
const REFUGE_SLACK_M: f32 = 8.0;
const REFUGE_BEHIND_M: f32 = 15.0;
/// "Prioritize Vehicles" is pressed at most this often.
const SWITCH_SECS: u64 = 3;
/// It is on while an enemy vehicle is this much (m) outside the gun's reach, or nearer.
const SWITCH_MARGIN_M: f32 = 22.0;
/// A shot that goes through this share of the time is worth holding fire on infantry for.
const WORTH_A_SHOT: f32 = 0.35;
/// A light gun drives at light armor this near (m) ...
const HUNT_M: f32 = 85.0;
/// ... that it destroys this much sooner than that destroys it.
const HUNT_ODDS: f32 = 1.2;
/// It goes no nearer to an anti-tank gun than this (m), a little nearer for a kill: one hit
/// does not destroy it.
const GUN_DARE_M: f32 = 54.0;
/// It drives nowhere with infantry nearer than this (m), and breaks off when some comes this
/// near: snares fly 15 m.
const HUNT_CLEAR_M: f32 = 32.0;
const HUNT_SHY_M: f32 = 28.0;
/// Ways round (rad) to its prey, the straight one first.
const HUNT_SIDES: [f32; 7] = [0.0, 0.4, -0.4, 0.8, -0.8, 1.2, -1.2];

impl TacticalAiController {
    /// What the armor rules have for vehicle `sq`, if anything.
    pub(crate) fn armor_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<Post> {
        let me = *obs.m85.m86.armor.mine(sq.id)?;
        match me.class {
            HullClass::Hunter if self.m86.has(Rule::TankReserve) => {
                let post = self.reserve(obs, sq, &me);
                if let Some(shells) = self.reserve_shells(obs, sq, &me, post) {
                    self.m86.count(Rule::ReserveShells);
                    return Some(shells);
                }
                if post.is_some() {
                    self.m86.count(Rule::TankReserve);
                }
                post
            }
            HullClass::LightGun if self.m86.has(Rule::LightHunt) => {
                let post = self.hunt(obs, sq, &me);
                if post.is_some() {
                    self.m86.count(Rule::LightHunt);
                }
                post
            }
            _ => None,
        }
    }

    /// [`Rule::ForwardRepair`]: whether hurt vehicle `sq` is far enough back to be mended where
    /// it is. The way to the yard and back is two minutes on a large map.
    pub(crate) fn withdraws(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> Withdraws {
        if !self.m86.has(Rule::ForwardRepair) {
            return Withdraws::On;
        }
        let field = Field::new(obs, sq);
        let here = field.here;
        let clear = if sq.idle {
            REFUGE_M
        } else {
            REFUGE_M + REFUGE_SLACK_M
        };
        let quiet = obs
            .enemies
            .iter()
            .filter(|e| e.models > 0 && e.ticks_since_seen <= 15 * SEC)
            .filter(|e| !obs.m85.fleeing.contains(&e.squad_id))
            .all(|e| gap(place(e), here) > clear);
        let behind = field
            .screen
            .iter()
            .filter(|s| s.role != SquadRole::Pioneer)
            .any(|s| field.depth((s.x, s.z)) >= field.depth(here) + REFUGE_BEHIND_M);
        let mended = obs
            .own_squads
            .iter()
            .any(|s| s.role == SquadRole::Pioneer && s.models > 0 && !s.retreating);
        if quiet && behind && mended && sq.suppression < 0.1 && !sq.in_combat {
            Withdraws::Waits
        } else {
            Withdraws::On
        }
    }

    /// [`Rule::ArmorFirst`]: "Prioritize Vehicles" on while a vehicle worth a shot is about.
    pub(crate) fn armor_first(&mut self, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
        if !self.m86.has(Rule::ArmorFirst) {
            return;
        }
        let tick = obs.tick;
        let view = &obs.m85.m86.armor;
        for h in &view.own {
            let Some(on) = h.vehicles_only else { continue };
            let Some(sq) = obs.own_squads.iter().find(|s| s.id == h.squad) else {
                continue;
            };
            let worth = obs
                .enemies
                .iter()
                .filter(|e| e.role.is_vehicle() && e.models > 0 && e.ticks_since_seen <= 2 * SEC)
                .filter(|e| gap(place(e), (sq.x, sq.z)) <= h.range + SWITCH_MARGIN_M)
                .any(|e| {
                    view.foe(e.squad_id)
                        .is_none_or(|f| h.pen >= WORTH_A_SHOT * f.front)
                });
            // The switch silences the machine guns as well: a medium tank does better with
            // them, and needs them on the way out.
            let worth = worth
                && match h.class {
                    HullClass::Hunter | HullClass::LightGun => true,
                    HullClass::Tank | HullClass::Command => {
                        h.pen >= TANK_GUN_PEN && !self.m85.mends(sq.id)
                    }
                    _ => false,
                };
            let rested = self
                .m86
                .armor
                .switched
                .get(&h.squad)
                .is_none_or(|t| tick.saturating_sub(*t) >= SWITCH_SECS * SEC);
            if worth != on && rested {
                self.m86.armor.switched.insert(h.squad, tick);
                self.m86.count(Rule::ArmorFirst);
                cmds.push(SimCommand::TogglePrioritizeVehicles { squad_id: h.squad });
            }
        }
    }

    /// [`Rule::TankReserve`]: behind the infantry, at the reach of the gun.
    fn reserve(&mut self, obs: &PlayerObservation, sq: &ObservedSquad, me: &Hull) -> Option<Post> {
        let field = Field::new(obs, sq);
        let here = field.here;
        let view = &obs.m85.m86.armor;
        let back_off = |from: At, step: f32| Post::Drive {
            to: kite_point(
                here.0,
                here.1,
                from.0,
                from.1,
                Some(obs.hq),
                step.clamp(8.0, 20.0),
                0.6,
            ),
            back: true,
            face: None,
        };
        if let Some((d, e)) = field.nearest_foot(here)
            && d < HUNTER_SHY_M
        {
            return Some(back_off(place(e), HUNTER_CLEAR_M - d));
        }
        // The prey: the nearest, and the one it is after unless another is much nearer.
        let kept = self.m86.armor.prey.get(&sq.id).copied();
        let prey = field
            .armor
            .iter()
            .map(|e| (gap(place(e), here), *e))
            .filter(|(d, _)| *d <= HUNTER_LOOKS_M)
            .min_by(|a, b| {
                let key = |(d, e): &(f32, &ObservedEnemy)| {
                    d - if kept == Some(e.squad_id) { 10.0 } else { 0.0 }
                };
                key(a)
                    .total_cmp(&key(b))
                    .then(a.1.squad_id.cmp(&b.1.squad_id))
            });
        let reach = me.range - 2.0;
        if let Some((d, e)) = prey {
            self.m86.armor.prey.insert(sq.id, e.squad_id);
            let foe = view.foe(e.squad_id);
            let its = foe.map_or(TANK_REACH_M, |f| f.range);
            let bites = foe.is_none_or(|f| f.pen >= 0.3 * me.front);
            if d <= reach + 1.0 {
                // It outranges him: out of his reach, and he stays in its own.
                if bites && reach > its + 4.0 && d < its + 2.0 {
                    let want = (its + 8.0).min(reach - 1.0);
                    return Some(back_off(place(e), want - d));
                }
                return Some(Post::Stand);
            }
            let spot = along(place(e), here, reach - 1.0);
            let clear = field
                .nearest_foot(spot)
                .is_none_or(|f| f.0 > HUNTER_CLEAR_M);
            if clear && field.screened(spot) && !field.gunned(spot) {
                return Some(Post::Drive {
                    to: spot,
                    back: false,
                    face: Some(place(e)),
                });
            }
        } else {
            self.m86.armor.prey.remove(&sq.id);
        }
        // Behind the squad that is furthest forward and not too far away.
        let ahead = field
            .screen
            .iter()
            .filter(|s| s.role != SquadRole::Pioneer)
            .map(|s| (s.x, s.z))
            .filter(|s| gap(*s, here) <= 110.0)
            .max_by(|a, b| {
                let key = |s: &At| field.depth(*s) - 0.7 * gap(*s, here);
                key(a).total_cmp(&key(b))
            })?;
        let mut spot = along(ahead, obs.hq, RESERVE_M.min(gap(ahead, obs.hq)));
        for (from, clear) in field
            .foot
            .iter()
            .map(|e| (place(e), HUNTER_CLEAR_M))
            .chain(field.guns.iter().map(|g| (place(g), GUN_REACH_M + 2.0)))
        {
            let d = gap(from, spot);
            if d < clear {
                spot = along(spot, obs.hq, (clear - d).min(gap(spot, obs.hq)));
            }
        }
        if gap(here, spot) <= 10.0 {
            return Some(Post::Stand);
        }
        let face = prey
            .map(|p| place(p.1))
            .unwrap_or((spot.0 + field.front.0 * 40.0, spot.1 + field.front.1 * 40.0));
        Some(Post::Drive {
            to: spot,
            back: field.depth(spot) < field.depth(here) - 4.0,
            face: Some(face),
        })
    }

    /// [`Rule::ReserveShells`]: while no vehicle is about, an SU-76M in reserve shells the
    /// machine guns and anti-tank guns that stand still, from the far end of its reach.
    fn reserve_shells(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        me: &Hull,
        post: Option<Post>,
    ) -> Option<Post> {
        let tick = obs.tick;
        if !self.m86.has(Rule::ReserveShells)
            || matches!(post, Some(Post::Drive { back: true, .. }))
        {
            return None;
        }
        let here = (sq.x, sq.z);
        let armor = obs.enemies.iter().any(|e| {
            e.role.is_vehicle()
                && e.models > 0
                && e.ticks_since_seen <= 5 * SEC
                && gap(place(e), here) <= me.range + SWITCH_MARGIN_M
        });
        if armor {
            return None;
        }
        if self
            .m86
            .armor
            .shelling
            .get(&sq.id)
            .is_some_and(|t| tick < *t)
        {
            return Some(Post::Hold);
        }
        let b = obs.m85.batteries.iter().find(|b| b.squad == sq.id)?;
        if obs.resources.munitions < b.munitions + 0.5 * self.m85.saving()
            || !self.ability_ready(sq.id, crate::ai::ABILITY_BARRAGE, tick)
        {
            return None;
        }
        let reach = |x: f32, z: f32| {
            let d = gap(here, (x, z));
            d <= b.range - 1.0 && d >= b.min.max(HUNTER_SHY_M)
        };
        let pinned = crate::ai::pinning_mg(obs).map(|p| (p.mx, p.mz));
        let (x, z, worth) = self.m85.shell_target(obs, &reach, 7.0, pinned)?;
        if worth < RESERVE_SHELLS_WORTH {
            return None;
        }
        self.mark_ability(sq.id, crate::ai::ABILITY_BARRAGE, tick);
        self.m85.note_shelled(tick, x, z);
        self.m86
            .armor
            .shelling
            .insert(sq.id, tick + RESERVE_SHELLS_SECS * SEC);
        Some(Post::Shell((x, z)))
    }

    /// [`Rule::LightHunt`]: at the light vehicle it beats.
    fn hunt(&mut self, obs: &PlayerObservation, sq: &ObservedSquad, me: &Hull) -> Option<Post> {
        let field = Field::new(obs, sq);
        let here = field.here;
        let view = &obs.m85.m86.armor;
        if field.nearest_foot(here).is_some_and(|f| f.0 < HUNT_SHY_M) {
            return None;
        }
        let kept = self.m86.armor.hunting.get(&sq.id).copied();
        let prey = field
            .armor
            .iter()
            .filter_map(|e| {
                let foe = view.foe(e.squad_id)?;
                let light = matches!(foe.class, HullClass::Light | HullClass::LightGun);
                let odds = foe.kills_in(me) / me.kills_in(foe);
                (light && odds >= HUNT_ODDS).then_some((gap(place(e), here), *e, foe))
            })
            .filter(|p| p.0 <= HUNT_M)
            .min_by(|a, b| {
                let key = |p: &(f32, &ObservedEnemy, &Hull)| {
                    p.0 - if kept == Some(p.1.squad_id) {
                        10.0
                    } else {
                        0.0
                    }
                };
                key(a)
                    .total_cmp(&key(b))
                    .then(a.1.squad_id.cmp(&b.1.squad_id))
            });
        let Some((d, e, foe)) = prey else {
            self.m86.armor.hunting.remove(&sq.id);
            return None;
        };
        self.m86.armor.hunting.insert(sq.id, e.squad_id);
        let dare = if foe.hp <= 2.0 * me.damage {
            GUN_DARE_M - 8.0
        } else {
            GUN_DARE_M
        };
        // Tanks, guns and snares that would have it for that.
        let covered = |at: At| {
            field.guns.iter().any(|g| gap(place(g), at) <= dare)
                || field.armor.iter().any(|t| {
                    view.foe(t.squad_id).is_some_and(|h| {
                        matches!(h.class, HullClass::Hunter | HullClass::Tank)
                            && gap(place(t), at) <= h.range + 2.0
                    })
                })
                || field.nearest_foot(at).is_some_and(|f| f.0 < HUNT_CLEAR_M)
        };
        let want = if me.range > foe.range + 4.0 {
            me.range - 3.0
        } else {
            me.range - 8.0
        };
        if d <= want + 4.0 && !covered(here) {
            return Some(Post::Stand);
        }
        // Where he will be when it gets there; from the side if the straight way is covered.
        let his = obs.m68b.enemy(e.squad_id).map_or(place(e), |s| {
            let run = (s.speed * 1.5).min(12.0);
            (s.x + s.heading.psin() * run, s.z + s.heading.pcos() * run)
        });
        let way = (here.0 - his.0).patan2(here.1 - his.1);
        let spot = HUNT_SIDES
            .iter()
            .map(|turn| {
                let to = way + turn;
                (his.0 + to.psin() * want, his.1 + to.pcos() * want)
            })
            .find(|at| !covered(*at));
        match spot {
            Some(to) => Some(Post::Drive {
                to,
                back: false,
                face: Some(place(e)),
            }),
            // It has nothing to fear from him: it stays with its squads.
            None => (!covered(here)).then_some(Post::Stand),
        }
    }
}

// ---------------------------------------------------------------------------- repairs

/// What a tank or an anti-tank gun takes off with a hit.
const HEAVY_HIT: f32 = 160.0;
/// Hit points an engineer beside the tank puts on in a few seconds.
const TOUCH_HP: f32 = 25.0;
/// He comes from no further than this (m), and only where no enemy is this near (m).
const TOUCH_WALK_M: f32 = 45.0;
const TOUCH_CLEAR_M: f32 = 38.0;

/// Whether [`TOUCH_HP`] more let `hull` stand one hit more: at 480 hit points three hits
/// destroy a tank, at 490 it takes four.
fn touch_saves(hull: &Hull) -> bool {
    let hits = |hp: f32| (hp / HEAVY_HIT).ceil();
    hull.hp < hull.max_hp - 1.0 && hits((hull.hp + TOUCH_HP).min(hull.max_hp)) > hits(hull.hp)
}

impl TacticalAiController {
    /// [`Rule::TouchRepair`]: the engineers in `pool` near a tank that a few hit points save.
    pub(crate) fn touch_repair(
        &self,
        obs: &PlayerObservation,
        pool: &mut Vec<usize>,
        tanks: &[usize],
        cmds: &mut Vec<SimCommand>,
        reserved: &mut Vec<u32>,
    ) {
        for &t in tanks {
            let tank = &obs.own_squads[t];
            let at = (tank.x, tank.z);
            let saves = obs.m85.m86.armor.mine(tank.id).is_some_and(touch_saves);
            let quiet = obs
                .enemies
                .iter()
                .filter(|e| e.models > 0 && e.ticks_since_seen <= 5 * SEC)
                .all(|e| gap(place(e), at) > TOUCH_CLEAR_M);
            if !saves || !quiet || !tank.idle || welders(obs, cmds, tank.id) > 0 {
                continue;
            }
            let near = pool
                .iter()
                .enumerate()
                .map(|(i, &e)| (gap((obs.own_squads[e].x, obs.own_squads[e].z), at), i))
                .filter(|(d, _)| *d <= TOUCH_WALK_M)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if let Some((_, i)) = near {
                weld(obs, pool.remove(i), tank.id, cmds, reserved);
            }
        }
    }
}

/// Engineers at work on vehicle `id`, or sent to it in this think.
fn welders(obs: &PlayerObservation, cmds: &[SimCommand], id: SquadId) -> usize {
    let at_it = obs
        .own_squads
        .iter()
        .filter(|s| s.order == OrderKind::RepairVehicle(id) && !s.retreating)
        .count();
    let sent = cmds
        .iter()
        .filter(|c| {
            matches!(c, SimCommand::RepairVehicle { target_squad_id, .. } if *target_squad_id == id)
        })
        .count();
    at_it + sent
}

fn weld(
    obs: &PlayerObservation,
    engineer: usize,
    tank: SquadId,
    cmds: &mut Vec<SimCommand>,
    reserved: &mut Vec<u32>,
) {
    let id = obs.own_squads[engineer].id;
    reserved.push(id);
    cmds.push(SimCommand::RepairVehicle {
        squad_id: id,
        target_squad_id: tank,
    });
}

/// [`Rule::MendFirst`]: engineers with nothing to do help with the vehicles `tanks` that are
/// out of the fight, two squads to one.
pub(crate) fn second_welder(
    obs: &PlayerObservation,
    engineers: &mut Vec<usize>,
    tanks: &[usize],
    cmds: &mut Vec<SimCommand>,
    reserved: &mut Vec<u32>,
) {
    for &t in tanks {
        let tank = &obs.own_squads[t];
        if welders(obs, cmds, tank.id) >= 2 {
            continue;
        }
        let near = engineers
            .iter()
            .enumerate()
            .map(|(i, &e)| {
                let s = &obs.own_squads[e];
                (gap((s.x, s.z), (tank.x, tank.z)), i)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, i)) = near {
            weld(obs, engineers.remove(i), tank.id, cmds, reserved);
        }
    }
}
