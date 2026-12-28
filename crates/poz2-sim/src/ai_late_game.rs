//! What the AI does with the units and cards of the late game, and with the ground nobody
//! looks after (v0.88.0).
//!
//! * **Command vehicles** ([`Rule::CommandEscort`]) stay behind the tanks their aura helps.
//! * **Hull down** ([`Rule::HullDown`]): a tank that waits for tanks digs in, and digs itself
//!   out when infantry, shells or a flank come.
//! * **Overwatch strikes**: Anti-Tank Overwatch goes on vehicles that cannot get away, and a
//!   squad keeps looking at them ([`Rule::AtOverwatch`]); out of an enemy's circle everybody
//!   drives at once ([`Rule::LeaveOverwatch`]).
//! * **Batteries** ([`Rule::BatteryGuard`]) drive off before somebody is on top of them.
//! * **Points**: idle crews take the empty ones behind the front ([`Rule::IdleRecap`]), and
//!   the last three seconds of a capture are stood through ([`Rule::FinishDecap`]).
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai::TacticalAiController;
use crate::ai_armor::{At, Hull, HullClass, Post, along, gap};
use crate::ai_ladder::{Rule, SEC};
use crate::overwatch_zones::{RETAIL_OVERWATCH, WATCH_VEHICLES, WatchedGround};
use crate::{
    ObservedEnemy, ObservedPoint, ObservedSquad, OrderKind, PlayerId, PlayerObservation, PointKind,
    SimCommand, SimWorld, SquadId, SquadRole,
};

// ---------------------------------------------------------------------------- the view

/// Guns that watch a circle ([`crate::overwatch_zones`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeenZone {
    pub ours: bool,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// They shoot at vehicles and nothing else.
    pub vehicles_only: bool,
    /// Seconds they still watch.
    pub left: f32,
}

/// A vehicle of the player's that can go hull down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Digger {
    pub squad: SquadId,
    pub stem: String,
    pub on: bool,
    /// Which way its hull points (rad).
    pub heading: f32,
}

/// What the late-game rules see on top of the rest of the observation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LateView {
    /// The team's own zones, and those of the enemy whose flares it can see.
    pub zones: Vec<SeenZone>,
    pub diggers: Vec<Digger>,
    /// Enemy vehicles in sight with a damaged engine, or none that runs.
    pub lame: Vec<SquadId>,
    /// Commissars, whose men fight better round them.
    pub commissars: Vec<SquadId>,
}

/// The cards that dig a tank in from its own seat.
const HULL_DOWN: [&str; 2] = ["german_hulldown_tanks_mp", "kv1_hulldown_mp"];

impl SimWorld {
    pub(crate) fn late_view(&self, player: PlayerId) -> LateView {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let own = || {
            self.squads
                .values()
                .filter(move |s| s.owner == player && s.models > 0 && s.boarded_in.is_none())
        };
        let in_sight = |x: f32, z: f32, r: f32| {
            self.is_point_visible_to_team(team, x, z)
                || self
                    .squads
                    .values()
                    .any(|s| s.team == team && s.models > 0 && gap((s.x, s.z), (x, z)) <= r)
        };
        LateView {
            zones: self
                .overwatch_zones
                .iter()
                .filter_map(|z| {
                    let WatchedGround::Circle(radius) = z.ground else {
                        return None;
                    };
                    let ours = z.team == team;
                    (ours || in_sight(z.x, z.z, radius)).then(|| SeenZone {
                        ours,
                        x: z.x,
                        z: z.z,
                        radius,
                        vehicles_only: RETAIL_OVERWATCH
                            .iter()
                            .any(|r| r.ground == z.ground && r.targets == WATCH_VEHICLES),
                        left: z.ready_in + z.left,
                    })
                })
                .collect(),
            diggers: own()
                .filter(|s| s.role.is_vehicle() && !s.retreating)
                .filter_map(|s| {
                    let a = self.squad_kit(s)?.abilities.iter().find(|a| {
                        HULL_DOWN.contains(&a.stem.as_str())
                            && s.vet_level >= a.vet_required
                            && self.ability_lock(s, a).is_none()
                    })?;
                    Some(Digger {
                        squad: s.id,
                        stem: a.stem.clone(),
                        on: self.ability_is_on(s, a),
                        heading: s.facing_yaw,
                    })
                })
                .collect(),
            lame: self
                .squads
                .values()
                .filter(|s| s.team != team && s.models > 0 && s.role.is_vehicle())
                .filter(|s| s.engine_damaged || s.engine_destroyed || s.engine_damaged_ticks > 0)
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect(),
            commissars: own()
                .filter(|s| s.retail_squad.contains("commissar"))
                .map(|s| s.id)
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------- the state

/// What the late-game rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiLate {
    /// The vehicle a command tank stays behind.
    escorts: BTreeMap<SquadId, SquadId>,
    /// Since when a tank stands where it could dig in.
    stands: BTreeMap<SquadId, u64>,
    /// Hull down: when last something was there to wait for, and its health when it was last
    /// hit by something it can see.
    dug: BTreeMap<SquadId, Dug>,
    /// The squad that watches an overwatch circle, and until when.
    eyes: BTreeMap<SquadId, u64>,
}

#[derive(Debug, Clone, Copy)]
struct Dug {
    since: u64,
    wanted: u64,
    hp: f32,
}

// ---------------------------------------------------------------------------- the numbers

/// A command tank stays this far (m) behind the vehicle it helps, and moves up when that is
/// further away than this.
const ESCORT_BEHIND_M: f32 = 22.0;
const ESCORT_SLACK_M: f32 = 9.0;
/// It lets no infantry come nearer than this (m).
const ESCORT_SHY_M: f32 = 30.0;
/// A commissar stays this near (m) behind his men.
const COMMISSAR_BEHIND_M: f32 = 8.0;

/// A tank with this much front armor digs in: a thinner one that cannot move dies.
const DIG_ARMOR: f32 = 200.0;
/// It does when it stood this long (s), with nobody on foot this near (m) and a
/// vehicle or a gun seen this near (m).
const DIG_AFTER_SECS: u64 = 2;
const DIG_CLEAR_M: f32 = 42.0;
const DIG_PREY_M: f32 = 105.0;
/// It leaves with infantry this near (m), after this many seconds with nothing about, or with
/// this share of its health lost to somebody it cannot shoot back at.
const DUG_SHY_M: f32 = 28.0;
const DUG_BORED_SECS: u64 = 30;
const DUG_SHELLED: f32 = 0.09;
/// Digging in takes ten seconds: nothing is decided before.
const DUG_SETTLE_SECS: u64 = 11;

/// Anti-Tank Overwatch: enemies this near (m) one another count together, and are worth it
/// from here on (one Panzer IV with a sound engine is 1).
const WATCH_M: f32 = 40.0;
const WATCH_WORTH: f32 = 1.9;
/// Who watches the circle stands this far (m) from its middle, on his own side.
const EYES_M: f32 = 26.0;

/// Vehicles leave a circle by this much (m), in their own smoke when the way out is longer
/// than this (m).
const OUT_BY_M: f32 = 6.0;
const SMOKED_WAY_M: f32 = 14.0;

/// A battery drives off when somebody comes this near (m), this far (m).
const BATTERY_SHY_M: f32 = 40.0;
const BATTERY_RUN_M: f32 = 34.0;

/// Crews walk this far (m) to an empty point with nobody hostile seen this near (m) to it.
const RECAP_WALK_M: f32 = 32.0;
const RECAP_CLEAR_M: f32 = 62.0;
/// Not while a squad fights this near (m) the crew, nor where an idle squad of riflemen is
/// this near (m) the point.
const RECAP_FIGHT_M: f32 = 55.0;
const RECAP_HELP_M: f32 = 60.0;

/// The last seconds of a capture are stood through.
const FINISH_SECS: f32 = 3.0;

fn place(e: &ObservedEnemy) -> At {
    (e.x, e.z)
}

fn seen_foes(obs: &PlayerObservation, secs: u64) -> impl Iterator<Item = &ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(move |e| e.models > 0 && e.ticks_since_seen <= secs * SEC)
        .filter(|e| !obs.m85.fleeing.contains(&e.squad_id))
}

/// Seconds one squad still needs on `p` until its owner changes.
fn secs_left(p: &ObservedPoint, team: crate::TeamId) -> Option<f32> {
    let (take, clear) = match p.kind {
        PointKind::Victory => (20.0, 13.0),
        PointKind::Strategic => (15.0, 10.0),
        PointKind::Fuel | PointKind::Munition => (30.0, 20.0),
    };
    match p.owner_team {
        Some(t) if t == team => None,
        Some(_) => Some(p.capture_progress * clear),
        None => Some((1.0 - p.capture_progress) * take),
    }
}

// ---------------------------------------------------------------------------- vehicles

impl TacticalAiController {
    /// What the late-game rules have for vehicle `sq`, if anything. Comes before the rules of
    /// [`crate::ai_armor`].
    pub(crate) fn late_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<Post> {
        let me = *obs.m85.m86.armor.mine(sq.id)?;
        if self.m86.has(Rule::HullDown)
            && let Some(post) = self.hull_down(obs, sq, &me)
        {
            self.m86.count(Rule::HullDown);
            return Some(post);
        }
        if me.class == HullClass::Command && self.m86.has(Rule::CommandEscort) {
            let post = self.escort(obs, sq);
            if post.is_some() {
                self.m86.count(Rule::CommandEscort);
            }
            return post;
        }
        None
    }

    /// [`Rule::CommandEscort`]: behind the strongest vehicle near it, so that the aura reaches
    /// the tanks that fight and the enemy's guns do not reach the command tank.
    fn escort(&mut self, obs: &PlayerObservation, sq: &ObservedSquad) -> Option<Post> {
        let here = (sq.x, sq.z);
        let front = front_of(obs, here);
        let depth = |p: At| p.0 * front.0 + p.1 * front.1;
        let nearest_foot = seen_foes(obs, 3)
            .filter(|e| !e.role.is_vehicle() && !e.role.is_team_weapon())
            .map(|e| (gap(place(e), here), place(e)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((d, from)) = nearest_foot
            && d < ESCORT_SHY_M
        {
            return Some(Post::Drive {
                to: along(
                    here,
                    obs.hq,
                    (ESCORT_SHY_M + 12.0 - d).min(gap(here, obs.hq)),
                ),
                back: true,
                face: Some(from),
            });
        }
        let kept = self.m86.late.escorts.get(&sq.id).copied();
        let lead = obs
            .m85
            .m86
            .armor
            .own
            .iter()
            .filter(|h| matches!(h.class, HullClass::Tank | HullClass::Hunter))
            .filter(|h| !self.m85.mends(h.squad))
            .filter_map(|h| {
                let s = obs.own_squads.iter().find(|s| s.id == h.squad)?;
                let at = (s.x, s.z);
                let worth =
                    h.max_hp / 6.0 - gap(at, here) + if kept == Some(h.squad) { 25.0 } else { 0.0 };
                (gap(at, here) <= 140.0).then_some((worth, h.squad, at))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        let Some((_, id, at)) = lead else {
            self.m86.late.escorts.remove(&sq.id);
            return None;
        };
        self.m86.late.escorts.insert(sq.id, id);
        let spot = (
            at.0 - front.0 * ESCORT_BEHIND_M,
            at.1 - front.1 * ESCORT_BEHIND_M,
        );
        let off = gap(here, spot);
        if off <= ESCORT_SLACK_M
            || gap(here, at) <= ESCORT_BEHIND_M + 6.0 && depth(here) < depth(at) - 12.0
        {
            return Some(Post::Stand);
        }
        Some(Post::Drive {
            to: spot,
            back: depth(spot) < depth(here) - 4.0 && off < 45.0,
            face: Some((spot.0 + front.0 * 40.0, spot.1 + front.1 * 40.0)),
        })
    }

    /// [`Rule::HullDown`]: in for a duel with vehicles and guns, out for everything else.
    fn hull_down(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        me: &Hull,
    ) -> Option<Post> {
        let tick = obs.tick;
        let digger = obs.m85.m86.late.diggers.iter().find(|d| d.squad == sq.id)?;
        if !digger.on && me.front < DIG_ARMOR {
            return None;
        }
        let here = (sq.x, sq.z);
        let reach = me.range * 1.25;
        let foot = seen_foes(obs, 3)
            .filter(|e| !e.role.is_vehicle() && !e.role.is_team_weapon())
            .map(|e| gap(place(e), here))
            .fold(f32::MAX, f32::min);
        let turned = |at: At| {
            let to = (at.0 - here.0).patan2(at.1 - here.1);
            crate::wrap_angle(to - digger.heading).abs()
        };
        let flank = seen_foes(obs, 2)
            .filter(|e| e.role.is_vehicle())
            .any(|e| gap(place(e), here) <= 45.0 && turned(place(e)) > 1.75);
        let prey = seen_foes(obs, 10)
            .filter(|e| e.role.is_vehicle() || e.role == SquadRole::AtGun)
            .any(|e| gap(place(e), here) <= DIG_PREY_M);
        if digger.on {
            let dug = self.m86.late.dug.entry(sq.id).or_insert(Dug {
                since: tick,
                wanted: tick,
                hp: sq.hp_ratio,
            });
            if prey {
                dug.wanted = tick;
            }
            // Hits from what it sees are what it is dug in for.
            let answers = seen_foes(obs, 2)
                .filter(|e| e.role.is_vehicle() || e.role == SquadRole::AtGun)
                .any(|e| gap(place(e), here) <= reach);
            if answers || sq.hp_ratio > dug.hp {
                dug.hp = sq.hp_ratio;
            }
            let shelled = dug.hp - sq.hp_ratio >= DUG_SHELLED;
            let bored = tick.saturating_sub(dug.wanted) > DUG_BORED_SECS * SEC;
            let settled = tick.saturating_sub(dug.since) >= DUG_SETTLE_SECS * SEC;
            if foot < DUG_SHY_M || flank || shelled || bored && settled {
                self.m86.late.dug.remove(&sq.id);
                self.m86.late.stands.remove(&sq.id);
                self.m86.note(Rule::HullDown, sq.id, tick);
                return Some(Post::DigIn);
            }
            return Some(Post::Hold);
        }
        self.m86.late.dug.remove(&sq.id);
        let still = sq.idle && me.class != HullClass::Command;
        if !still {
            self.m86.late.stands.remove(&sq.id);
            return None;
        }
        let since = *self.m86.late.stands.entry(sq.id).or_insert(tick);
        // Something to shoot at that it would otherwise have to drive up to, or be shot by.
        let covered = obs
            .own_squads
            .iter()
            .filter(|s| !s.role.is_vehicle() && !s.retreating && s.models > 0)
            .any(|s| gap((s.x, s.z), here) <= 45.0);
        let ready = tick.saturating_sub(since) >= DIG_AFTER_SECS * SEC
            && self.m86.ready(Rule::HullDown, sq.id, tick, 15);
        if ready && prey && covered && !flank && foot > DIG_CLEAR_M && sq.hp_ratio > 0.55 {
            self.m86.note(Rule::HullDown, sq.id, tick);
            self.m86.late.dug.insert(
                sq.id,
                Dug {
                    since: tick,
                    wanted: tick,
                    hp: sq.hp_ratio,
                },
            );
            return Some(Post::DigIn);
        }
        None
    }
}

/// The way from the player's headquarters to the enemy's, seen from `here`.
fn front_of(obs: &PlayerObservation, here: At) -> At {
    let foe = obs
        .m68b
        .retreat_points
        .iter()
        .filter(|p| p.kind == crate::ai_observed_enemies::RetreatPointKind::Hq)
        .map(|p| (p.x, p.z))
        .min_by(|a, b| gap(*a, here).total_cmp(&gap(*b, here)))
        .unwrap_or((-obs.hq.0, -obs.hq.1));
    let d = gap(obs.hq, foe).max(1.0);
    ((foe.0 - obs.hq.0) / d, (foe.1 - obs.hq.1) / d)
}

// ---------------------------------------------------------------------------- overwatch

impl TacticalAiController {
    /// [`Rule::LeaveOverwatch`]: out of the circles the enemy's guns watch, by the shortest
    /// way that does not lead to him. The orders come before every other rule's.
    pub(crate) fn leave_overwatch(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        if !self.m86.has(Rule::LeaveOverwatch) {
            return;
        }
        let zones: Vec<SeenZone> = hostile(obs).collect();
        if zones.is_empty() {
            return;
        }
        for sq in &obs.own_squads {
            if sq.models == 0 || sq.retreating || sq.garrisoned || handled.contains(&sq.id) {
                continue;
            }
            let here = (sq.x, sq.z);
            let Some(z) = zones.iter().find(|z| caught(z, sq, here)) else {
                continue;
            };
            let out = z.radius + OUT_BY_M;
            let exit = (0..16)
                .map(|k| k as f32 * std::f32::consts::TAU / 16.0)
                .map(|a| (z.x + a.psin() * out, z.z + a.pcos() * out))
                .filter(|p| {
                    let (hx, hz) = obs.map_half_extent;
                    hx < 10.0 || p.0.abs() < hx - 6.0 && p.1.abs() < hz - 6.0
                })
                .map(|p| {
                    let foes = seen_foes(obs, 5)
                        .filter(|e| gap(place(e), p) <= 38.0)
                        .count();
                    let way = gap(here, p) + 0.25 * gap(p, obs.hq) + 25.0 * foes as f32;
                    (way, p)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, to)) = exit else { continue };
            handled.push(sq.id);
            self.m86.count(Rule::LeaveOverwatch);
            if sq.role.is_vehicle() {
                // The guns fire at what somebody sees.
                if gap(here, to) > SMOKED_WAY_M
                    && self.ability_ready(sq.id, crate::ai::ABILITY_VEHICLE_SMOKE, obs.tick)
                {
                    cmds.push(SimCommand::PopVehicleSmoke { squad_id: sq.id });
                    self.mark_ability(sq.id, crate::ai::ABILITY_VEHICLE_SMOKE, obs.tick);
                }
                let hull = obs.m85.hulls.iter().find(|h| h.squad == sq.id);
                let back = hull.is_some_and(|h| {
                    let way = (to.0 - here.0).patan2(to.1 - here.1);
                    crate::wrap_angle(way - h.nose).abs() > 1.7
                });
                let post = Post::Drive {
                    to,
                    back,
                    face: None,
                };
                self.drive_to_post(obs, sq, hull, post, cmds);
            } else if sq.idle || !matches!(sq.order, OrderKind::None) || sq.in_combat {
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x: to.0,
                    z: to.1,
                    facing: None,
                });
            }
        }
    }

    /// Nobody drives into such a circle either.
    pub(crate) fn keep_out_of_overwatch(
        &self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
    ) {
        if !self.m86.has(Rule::LeaveOverwatch) {
            return;
        }
        let zones: Vec<SeenZone> = hostile(obs).collect();
        if zones.is_empty() {
            return;
        }
        cmds.retain(|c| {
            let (id, to) = match *c {
                SimCommand::Move { squad_id, x, z, .. }
                | SimCommand::AttackMove { squad_id, x, z, .. }
                | SimCommand::ReverseMove { squad_id, x, z, .. } => (squad_id, (x, z)),
                _ => return true,
            };
            obs.own_squads
                .iter()
                .find(|s| s.id == id)
                .is_none_or(|s| !zones.iter().any(|z| caught(z, s, to)))
        });
    }

    /// [`Rule::AtOverwatch`]: where Anti-Tank Overwatch does the most harm: round vehicles in
    /// sight that are big, slow or lame. The guns take no spot nobody can see, so it goes on
    /// one of them and not on their way home.
    pub(crate) fn overwatch_spot(&self, obs: &PlayerObservation) -> Option<At> {
        let view = &obs.m85.m86;
        let worth = |e: &ObservedEnemy| -> f32 {
            let Some(h) = view.armor.foe(e.squad_id) else {
                return 0.0;
            };
            if !e.role.is_vehicle() {
                return 0.0;
            }
            let size = (h.max_hp / 640.0).clamp(0.3, 1.8);
            let lame = view.late.lame.contains(&e.squad_id);
            let heavy = h.max_hp >= 900.0;
            size * if lame {
                2.0
            } else if heavy {
                1.3
            } else {
                1.0
            }
        };
        let foes: Vec<(&ObservedEnemy, f32)> = seen_foes(obs, 1)
            .map(|e| (e, worth(e)))
            .filter(|(_, w)| *w > 0.0)
            .collect();
        foes.iter()
            .map(|(e, _)| {
                let sum: f32 = foes
                    .iter()
                    .filter(|(o, _)| gap(place(o), place(e)) <= WATCH_M)
                    .map(|o| o.1)
                    .sum();
                (sum, e.squad_id, place(e))
            })
            .filter(|(sum, _, _)| *sum >= WATCH_WORTH)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|(_, _, at)| at)
    }

    /// The circle of the team's own that a reconnaissance plane helps most.
    pub(crate) fn overwatch_recon(&self, obs: &PlayerObservation) -> Option<At> {
        if !self.m86.has(Rule::AtOverwatch) {
            return None;
        }
        obs.m85
            .m86
            .late
            .zones
            .iter()
            .find(|z| z.ours && z.left >= 6.0)
            .map(|z| (z.x, z.z))
    }

    /// The guns fire at what the team sees: a squad stays where it can look into the circle.
    pub(crate) fn overwatch_eyes(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &[u32],
        reserved: &mut Vec<u32>,
    ) {
        let tick = obs.tick;
        self.m86.late.eyes.retain(|_, until| tick < *until);
        if !self.m86.has(Rule::AtOverwatch) {
            return;
        }
        let zones: Vec<SeenZone> = obs
            .m85
            .m86
            .late
            .zones
            .iter()
            .filter(|z| z.ours && z.vehicles_only && z.left >= 5.0)
            .copied()
            .collect();
        for z in zones {
            let middle = (z.x, z.z);
            let front = front_of(obs, middle);
            let spot = (middle.0 - front.0 * EYES_M, middle.1 - front.1 * EYES_M);
            let watched =
                seen_foes(obs, 1).any(|e| e.role.is_vehicle() && gap(place(e), middle) <= z.radius);
            if watched || !self.m86.late.eyes.is_empty() {
                continue;
            }
            let scout = obs
                .own_squads
                .iter()
                .filter(|s| {
                    matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                        && !s.retreating
                        && !s.garrisoned
                        && s.hp_ratio > 0.5
                        && s.suppression < 0.3
                })
                .filter(|s| !handled.contains(&s.id) && !reserved.contains(&s.id))
                .map(|s| (gap((s.x, s.z), spot), s.id))
                .filter(|(d, _)| *d <= 80.0)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((_, id)) = scout else { continue };
            let (x, y, _) = self
                .best_cover(spot.0, spot.1, 14.0, Some(middle), None, &[])
                .unwrap_or((spot.0, spot.1, 0));
            cmds.push(SimCommand::Move {
                squad_id: id,
                x,
                z: y,
                facing: Some((middle.0 - x).patan2(middle.1 - y)),
            });
            reserved.push(id);
            self.m86
                .late
                .eyes
                .insert(id, tick + (z.left.min(20.0) as u64) * SEC);
            self.m86.count(Rule::AtOverwatch);
        }
        reserved.extend(self.m86.late.eyes.keys().copied());
    }
}

/// Circles of the enemy's that still count.
fn hostile(obs: &PlayerObservation) -> impl Iterator<Item = SeenZone> + '_ {
    let zones = &obs.m85.m86.late.zones;
    zones.iter().filter(|z| !z.ours && z.left > 0.5).copied()
}

/// Whether the guns over `z` would shoot at `sq` at `at`.
fn caught(z: &SeenZone, sq: &ObservedSquad, at: At) -> bool {
    (sq.role.is_vehicle() || !z.vehicles_only) && gap((z.x, z.z), at) < z.radius + 1.5
}

// ---------------------------------------------------------------------------- batteries

impl TacticalAiController {
    /// [`Rule::BatteryGuard`]: rocket trucks and self-propelled guns drive off before
    /// somebody is on top of them. They used to wait for their next barrage.
    pub(crate) fn guard_batteries(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        if !self.m86.has(Rule::BatteryGuard) {
            return;
        }
        for h in &obs.m85.m86.armor.own {
            if h.class != HullClass::Battery || handled.contains(&h.squad) {
                continue;
            }
            let Some(sq) = obs.own_squads.iter().find(|s| s.id == h.squad) else {
                continue;
            };
            let here = (sq.x, sq.z);
            if sq.retreating || gap(here, obs.hq) <= 26.0 {
                continue;
            }
            let near = seen_foes(obs, 3)
                .filter(|e| !e.role.is_team_weapon())
                .map(|e| (gap(place(e), here), e.squad_id, place(e)))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((d, _, from)) = near else { continue };
            if d > BATTERY_SHY_M {
                continue;
            }
            handled.push(sq.id);
            let to = crate::ai_tactics::kite_point(
                here.0,
                here.1,
                from.0,
                from.1,
                Some(obs.hq),
                BATTERY_RUN_M.min(gap(here, obs.hq)),
                0.7,
            );
            let hull = obs.m85.hulls.iter().find(|p| p.squad == sq.id);
            let back = hull.is_some_and(|p| {
                let way = (to.0 - here.0).patan2(to.1 - here.1);
                crate::wrap_angle(way - p.nose).abs() > 2.0
            });
            self.m86.count(Rule::BatteryGuard);
            let post = Post::Drive {
                to,
                back,
                face: None,
            };
            self.drive_to_post(obs, sq, hull, post, cmds);
        }
    }
}

// ---------------------------------------------------------------------------- points

impl TacticalAiController {
    /// [`Rule::IdleRecap`]: the empty point behind the front that an idle crew takes. Its gun
    /// stands about there just as well.
    pub(crate) fn idle_recap(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        claimed: &mut Vec<u32>,
    ) -> Option<SimCommand> {
        let crew = matches!(
            sq.role,
            SquadRole::MachineGun | SquadRole::Mortar | SquadRole::AtGun
        );
        if !self.m86.has(Rule::IdleRecap)
            || !crew
            || sq.in_combat
            || sq.garrisoned
            || sq.suppression > 0.05
        {
            return None;
        }
        let here = (sq.x, sq.z);
        // A gun that has somebody to shoot at stays on it, and one whose squads fight beside it
        // is not idle.
        let fight = obs
            .own_squads
            .iter()
            .any(|s| s.in_combat && !s.retreating && gap((s.x, s.z), here) <= RECAP_FIGHT_M);
        if fight || seen_foes(obs, 15).any(|e| gap(place(e), here) <= RECAP_CLEAR_M) {
            return None;
        }
        let taken = |p: &ObservedPoint| {
            claimed.contains(&p.id)
                || obs
                    .m80
                    .capturing
                    .iter()
                    .any(|c| c.point == p.id && c.squad != sq.id)
        };
        let riflemen = |p: &ObservedPoint| {
            obs.own_squads.iter().any(|s| {
                matches!(
                    s.role,
                    SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
                ) && s.idle
                    && !s.retreating
                    && !s.in_combat
                    && gap((s.x, s.z), (p.x, p.z)) <= RECAP_HELP_M
            })
        };
        let foe_hq = {
            let f = front_of(obs, here);
            let far = obs
                .m68b
                .retreat_points
                .iter()
                .map(|p| gap((p.x, p.z), obs.hq))
                .fold(0.0f32, f32::max)
                .max(100.0);
            (obs.hq.0 + f.0 * far, obs.hq.1 + f.1 * far)
        };
        let point = obs
            .points
            .iter()
            // Nobody's, or going to be: riflemen take the enemy's in half the time.
            .filter(|p| match p.owner_team {
                None => true,
                Some(t) => t == obs.team && p.capture_progress < 0.999,
            })
            .filter(|p| !taken(p) && !riflemen(p))
            .map(|p| (gap(here, (p.x, p.z)), p))
            .filter(|(d, _)| *d <= RECAP_WALK_M)
            .filter(|(_, p)| gap((p.x, p.z), obs.hq) + 15.0 < gap((p.x, p.z), foe_hq))
            .filter(|(_, p)| {
                !seen_foes(obs, 20).any(|e| gap(place(e), (p.x, p.z)) <= RECAP_CLEAR_M)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))?
            .1;
        claimed.push(point.id);
        self.m86.count(Rule::IdleRecap);
        Some(SimCommand::Capture {
            squad_id: sq.id,
            point_id: point.id,
        })
    }
}

/// [`Rule::FinishDecap`]: a squad that needs three more seconds to clear or take a point
/// stays for them, unless the seconds cost it. Returns who stays; the orders that would take
/// them away are dropped.
pub(crate) fn finish_decaps(
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
) -> Vec<(SquadId, u32)> {
    if !ai.m86.has(Rule::FinishDecap) {
        return Vec::new();
    }
    let mut out: Vec<(SquadId, u32)> = Vec::new();
    for c in &obs.m80.capturing {
        let (Some(sq), Some(p)) = (
            obs.own_squads.iter().find(|s| s.id == c.squad),
            obs.points.iter().find(|p| p.id == c.point),
        ) else {
            continue;
        };
        let near = secs_left(p, obs.team).is_some_and(|s| s <= FINISH_SECS);
        if !near || out.iter().any(|o| o.1 == p.id) || sq.retreating || wiped_soon(obs, sq) {
            continue;
        }
        out.push((sq.id, p.id));
        cmds.retain(|c| c.squad_id() != Some(sq.id) || !matches!(c, SimCommand::Retreat { .. }));
    }
    out
}

/// Whether three more seconds here may cost the whole squad: few men left, no health, or
/// something about to land on it.
fn wiped_soon(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    let lands = obs
        .incoming_hazards
        .iter()
        .any(|h| gap((h.x, h.z), (sq.x, sq.z)) <= h.radius + 4.0);
    let rushed = seen_foes(obs, 1)
        .filter(|e| !e.role.is_team_weapon())
        .filter(|e| gap(place(e), (sq.x, sq.z)) <= 12.0)
        .count();
    let few = sq.models <= 2 && sq.max_models > 2;
    lands || few || sq.hp_ratio < 0.3 || sq.suppression >= 0.65 || rushed >= 2
}

/// [`Rule::CommandEscort`] for the commissar: behind the squad that is in the thick of it.
pub(crate) fn commissar_post(
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    sq: &ObservedSquad,
) -> Option<At> {
    if !ai.m86.has(Rule::CommandEscort) || !obs.m85.m86.late.commissars.contains(&sq.id) {
        return None;
    }
    let here = (sq.x, sq.z);
    let front = front_of(obs, here);
    obs.own_squads
        .iter()
        .filter(|s| s.id != sq.id && s.models > 0 && !s.retreating && s.in_combat)
        .filter(|s| matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry))
        .map(|s| {
            let at = (s.x, s.z);
            let company = obs
                .own_squads
                .iter()
                .filter(|o| !o.role.is_vehicle() && !o.retreating)
                .filter(|o| gap((o.x, o.z), at) <= 25.0)
                .count();
            (company as f32 * 20.0 - gap(at, here), s.id, at)
        })
        .filter(|(_, _, at)| gap(*at, here) <= 90.0)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, _, at)| {
            (
                at.0 - front.0 * COMMISSAR_BEHIND_M,
                at.1 - front.1 * COMMISSAR_BEHIND_M,
            )
        })
        .filter(|spot| gap(*spot, here) > 7.0)
}
