//! Machine guns and anti-tank guns set up in contact, stay at their post and fall back in time.
//!
//! * **Guns stand** ([`AiM85::gun_in_contact`], [`AiM85::on_post`], BUG-534): a machine gun
//!   or anti-tank gun in contact sets up toward the enemy and stays; three of four machine
//!   guns used to die on the march between two posts.
//! * **Home in time** ([`AiM85::breaks_off`], BUG-535): a squad breaks off while enough of
//!   it is left to get home, and comes back at full strength (BUG-539) and mended
//!   ([`AiM85::healing`], BUG-538).

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, wrap_angle, ObservedSquad, PlayerObservation, SimCommand, SquadRole};
use crate::ai_capture_discipline::own;
use crate::ai_infantry_contact::{back_from, foes_on_foot, help_against, HOME_GROUND_M};
use crate::ai_objectives::{foe_strength, strength, AiM85, SEC};
use crate::ai_snares_and_mines::{clear_orders, retreats};

/// An enemy seen this recently (ticks) is still about where he was.
const IN_SIGHT_TICKS: u64 = SEC;
/// A machine gun answers infantry this near (m), an AT gun vehicles this near.
const MG_CONTACT_M: f32 = 42.0;
const AT_CONTACT_M: f32 = 56.0;
/// A gun is not turned again for this long: packing up, turning and setting up takes most of
/// that. (At four seconds it was turned again the moment it was ready to fire.)
const TURN_AGAIN_TICKS: u64 = 10 * SEC;
/// A gun sent to a post keeps a post near it (m) for this long.
const POST_TICKS: u64 = 20 * SEC;
const POST_NEAR_M: f32 = 16.0;

pub(crate) fn bearing(from: (f32, f32), to: (f32, f32)) -> f32 {
    (to.0 - from.0).patan2(to.1 - from.1)
}

impl AiM85 {
    /// BUG-534: a standing gun `sq` with an enemy it can shoot at in reach stays where it is:
    /// `Some(None)` when it covers him, `Some(order)` to turn to him, `None` with nobody
    /// there.
    ///
    /// An idle machine gun was sent to its post, stopped a second later because an enemy was
    /// near, was idle again and sent on: it walked a step at a time and never got to fire.
    /// 181 of the 243 machine guns lost in 50 matches died like that.
    pub(crate) fn gun_in_contact(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<Option<SimCommand>> {
        let (reach, vehicles) = match sq.role {
            SquadRole::MachineGun => (MG_CONTACT_M, false),
            SquadRole::AtGun => (AT_CONTACT_M, true),
            _ => return None,
        };
        let pose = obs.m85.guns.iter().find(|g| g.squad == sq.id)?;
        let at = (sq.x, sq.z);
        let foes: Vec<(f32, f32, f32)> = obs
            .enemies
            .iter()
            .filter(|e| e.ticks_since_seen <= IN_SIGHT_TICKS && e.models > 0)
            .filter(|e| e.role.is_vehicle() == vehicles)
            .map(|e| {
                let d = dist_sq(e.x, e.z, sq.x, sq.z).sqrt();
                (d, bearing(at, (e.x, e.z)), foe_strength(e))
            })
            .filter(|f| f.0 <= reach)
            .collect();
        let nearest = foes.iter().map(|f| f.0).fold(f32::MAX, f32::min);
        if nearest > reach {
            return None;
        }
        let arc = (pose.half_arc - 0.1).max(0.2);
        let covered = |yaw: f32| {
            foes.iter()
                .filter(move |f| wrap_angle(f.1 - yaw).abs() <= arc)
                .map(|f| f.0)
                .fold(f32::MAX, f32::min)
        };
        let now = covered(pose.facing);
        if now <= nearest * 1.4 + 3.0 {
            return Some(None);
        }
        if self
            .turned
            .get(&sq.id)
            .is_some_and(|t| obs.tick.saturating_sub(*t) < TURN_AGAIN_TICKS)
        {
            return Some(None);
        }
        // The way that covers most of them, the near ones first.
        let worth = |yaw: f32| -> f32 {
            foes.iter()
                .filter(|f| wrap_angle(f.1 - yaw).abs() <= arc)
                .map(|f| f.2 / (f.0 + 8.0))
                .sum()
        };
        let yaw = foes
            .iter()
            .filter(|f| covered(f.1) <= nearest * 1.4 + 3.0)
            .max_by(|a, b| worth(a.1).total_cmp(&worth(b.1)).then(b.1.total_cmp(&a.1)))
            .map(|f| f.1)?;
        self.turned.insert(sq.id, obs.tick);
        Some(Some(SimCommand::Move {
            squad_id: sq.id,
            x: sq.x,
            z: sq.z,
            facing: Some(yaw),
        }))
    }

    /// Whether the order `cmd` would send gun `sq` to the post it stands on already, looking
    /// about the right way, or pull it off a post it just took for another one beside it.
    pub(crate) fn on_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        cmd: &SimCommand,
    ) -> bool {
        let SimCommand::Move {
            x,
            z,
            facing: Some(face),
            ..
        } = cmd
        else {
            return false;
        };
        let Some(pose) = obs.m85.guns.iter().find(|g| g.squad == sq.id) else {
            return false;
        };
        let d = dist_sq(*x, *z, sq.x, sq.z).sqrt();
        // A gun that shoots all round is never turned for its target. An infantry gun, whose
        // crew has to pack up for that, was turned three times in seven seconds.
        let looks = pose.half_arc >= std::f32::consts::PI
            || wrap_angle(face - pose.facing).abs() <= pose.half_arc * 0.7;
        let fresh = self
            .posted
            .get(&sq.id)
            .is_some_and(|t| obs.tick.saturating_sub(*t) < POST_TICKS);
        if looks && (d <= 6.0 || (fresh && d <= POST_NEAR_M)) {
            return true;
        }
        self.posted.insert(sq.id, obs.tick);
        false
    }

    /// A gun turned where it stands gets its shots off before it is turned again, whichever
    /// rule asks. Its post, the enemy beside it and the fight further off each wanted it to
    /// look another way, and between them it was never set up.
    pub(crate) fn guns_finish_turning(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
    ) {
        /// A move this short (m) only turns the gun.
        const TURNS_ON_THE_SPOT_M: f32 = crate::movement::infantry_gait::CREW_HOLDS_M;
        self.turned.retain(|id, _| own(obs, *id).is_some());
        cmds.retain(|c| {
            let SimCommand::Move {
                squad_id,
                x,
                z,
                facing: Some(_),
            } = c
            else {
                return true;
            };
            let stands = obs.m85.guns.iter().any(|g| g.squad == *squad_id)
                && own(obs, *squad_id).is_some_and(|s| {
                    s.role.is_team_weapon()
                        && dist_sq(*x, *z, s.x, s.z) <= TURNS_ON_THE_SPOT_M * TURNS_ON_THE_SPOT_M
                });
            if !stands {
                return true;
            }
            let last = self.turned.get(squad_id).copied();
            if last.is_some_and(|t| t < obs.tick && obs.tick - t < TURN_AGAIN_TICKS) {
                return false;
            }
            self.turned.insert(*squad_id, obs.tick);
            true
        });
    }

    /// BUG-535: a squad that is losing its fight goes home while it still can.
    ///
    /// Guns were left at one man, others at two or at 32% of their health: of 137 machine gun
    /// crews killed on their way home the average one set out with a quarter of its health and
    /// was dead three seconds later.
    pub(crate) fn breaks_off(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
        if sq.role.is_vehicle()
            || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 30.0 * 30.0
            || !(sq.in_combat || sq.suppression > 0.05)
        {
            return false;
        }
        let crew = sq.role.is_team_weapon();
        if crew && !obs.m85.guns.iter().any(|g| g.squad == sq.id && g.retreats) {
            return false;
        }
        let (mut foe, mut close) = (0.0f32, f32::MAX);
        for e in &obs.enemies {
            let d = dist_sq(e.x, e.z, sq.x, sq.z).sqrt();
            if e.ticks_since_seen <= 2 * SEC && d <= 40.0 {
                foe += foe_strength(e);
                if !e.role.is_vehicle() && !e.role.is_team_weapon() {
                    close = close.min(d);
                }
            }
        }
        if foe <= 0.0 {
            return false;
        }
        let ours: f32 = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && dist_sq(s.x, s.z, sq.x, sq.z) <= 24.0 * 24.0)
            .map(strength)
            .sum();
        let odds = foe / ours.max(0.1);
        if crew {
            // Half the crew gone with a fight on, or riflemen on top of the gun.
            let low = sq.hp_ratio < 0.5 || sq.models * 2 <= sq.max_models;
            (low && odds > 0.6) || (close < 10.0 && odds > 1.2)
        } else {
            // Retreats at higher health, or already at bad odds, lost more than they saved.
            let careful = self.posture.careful;
            sq.hp_ratio < 0.4 * careful && odds > 0.8 / careful
        }
    }
}

// ---------------------------------------------------------------------------- BUG-608

/// Enemy infantry this near (m) makes a mortar or an anti-tank gun leave ...
const GUN_FLEE_M: f32 = 38.0;
/// ... unless friends have this share of their strength.
const GUN_ODDS: f32 = 0.5;
/// With a vehicle this near (m) to shoot at, an anti-tank gun leaves only when they are this
/// near (m).
const GUN_DUEL_M: f32 = 45.0;
const GUN_PRESSED_M: f32 = 18.0;
/// It stays that long where it has gone back to.
const GUN_STAYS_TICKS: u64 = 20 * SEC;
/// A towed gun with less health than this walks home for new men.
const GUN_HOME_HP: f32 = 0.5;
/// The same two for artillery that cannot run ([`crate::ai_ladder::Rule::GunDepth`]).
const DEEP_GUN_FLEE_M: f32 = 52.0;
const DEEP_GUN_HOME_HP: f32 = 0.65;
/// This near (m) to the headquarters.
const GUN_HOME_M: f32 = 16.0;

impl AiM85 {
    /// BUG-608: a mortar or an anti-tank gun that enemy infantry comes up to goes back when
    /// nobody is there to hold them off, and a towed one with half its crew gone goes home.
    ///
    /// The crew of a towed gun cannot run home. Of 37 infantry guns of the Oberkommando West
    /// 33 were lost in 40 matches: they stood where they were and were shot from thirty metres
    /// for twelve seconds. Half the British anti-tank guns walked on to their post, into the
    /// riflemen who had driven its defenders off meanwhile.
    /// Milestone 86 (`deep`, [`crate::ai_ladder::Rule::GunDepth`]): an infantry gun or a pack
    /// howitzer leaves while the riflemen still have to come nearer to shoot.
    pub(crate) fn guns_step_back(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        deep: bool,
    ) {
        self.went_back.retain(|id, _| own(obs, *id).is_some());
        for sq in &obs.own_squads {
            let Some(gun) = obs.m85.guns.iter().find(|g| g.squad == sq.id) else {
                continue;
            };
            if !matches!(sq.role, SquadRole::Mortar | SquadRole::AtGun)
                || sq.models == 0
                || sq.retreating
                || sq.garrisoned
                || retreats(cmds, sq.id)
                || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= HOME_GROUND_M * HOME_GROUND_M
            {
                continue;
            }
            let since = self
                .went_back
                .get(&sq.id)
                .map(|t| obs.tick.saturating_sub(*t));
            if !sq.idle && since.is_some_and(|t| t < 5 * SEC) {
                clear_orders(cmds, sq.id);
                continue;
            }
            let duel = sq.role == SquadRole::AtGun
                && obs.enemies.iter().any(|e| {
                    e.models > 0
                        && e.role.is_vehicle()
                        && e.ticks_since_seen <= 2 * SEC
                        && dist_sq(e.x, e.z, sq.x, sq.z) <= GUN_DUEL_M * GUN_DUEL_M
                });
            let deep = deep && !gun.retreats && sq.role == SquadRole::Mortar;
            if !gun.retreats
                && !duel
                && (sq.hp_ratio < if deep { DEEP_GUN_HOME_HP } else { GUN_HOME_HP }
                    || sq.models * 2 <= sq.max_models)
            {
                let (dx, dz) = (sq.x - obs.hq.0, sq.z - obs.hq.1);
                let k = GUN_HOME_M / dx.phypot(dz);
                clear_orders(cmds, sq.id);
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x: obs.hq.0 + dx * k,
                    z: obs.hq.1 + dz * k,
                    facing: Some(dx.patan2(dz)),
                });
                self.went_back.insert(sq.id, obs.tick);
                continue;
            }
            let reach = if duel {
                GUN_PRESSED_M
            } else if deep {
                DEEP_GUN_FLEE_M
            } else {
                GUN_FLEE_M
            };
            let (foe, near) = foes_on_foot(obs, (sq.x, sq.z), reach, |_| true);
            let near = near.filter(|(_, e)| help_against(obs, sq, e) < foe * GUN_ODDS);
            if let Some((d, e)) = near {
                let (x, z) = back_from(obs, sq, e, d);
                clear_orders(cmds, sq.id);
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: Some((e.x - x).patan2(e.z - z)),
                });
                self.went_back.insert(sq.id, obs.tick);
            } else if since.is_some_and(|t| t < GUN_STAYS_TICKS) {
                // Not back at them the moment they are out of sight.
                cmds.retain(|c| {
                    c.squad_id() != Some(sq.id)
                        || !matches!(c, SimCommand::Move { .. } | SimCommand::AttackMove { .. })
                });
            }
        }
    }
}
