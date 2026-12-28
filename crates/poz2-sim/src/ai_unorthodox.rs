//! The dirty tricks of good players, on top of the rules of [`crate::ai_ladder`]: what the
//! tricks see, what they remember, and the ones engineers and guns play with the ground.
//!
//! * **Cover breach** ([`Rule::CoverBreach`]): guns and satchels take down the walls the enemy
//!   shoots from round a victory or fuel point.
//! * **Wire traps** ([`Rule::WireTraps`]): engineers wire the enemy's side of the walls round a
//!   held point, and the doors of the house that looks onto it. Whoever goes in stays in. Wire
//!   beside a mine leaves the way over the mine as the only one.
//! * **Smoke assaults** ([`Rule::SmokeAssault`]): an emplacement under smoke is not forgotten.
//!   Guns keep shooting at the spot, satchels and flamethrowers go in while it is blind.
//!
//! The mortar's tricks are in [`crate::ai_mortar_tricks`], ambushes in
//! [`crate::ai_ambush_tactics`], attacks from two sides in [`crate::ai_pincer`].
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Card, Rule, SEC, SeenWork};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near, friend_near, press, toward};
use crate::squad_kits::AbilityArchetype as A;
use crate::{
    FieldDefenseKind, GrenadePayload, ObservedPoint, ObservedSquad, PlayerId, PlayerObservation,
    PointId, PointKind, SimCommand, SimWorld, SquadId, SquadRole, dist_sq,
};

/// A place on the map.
pub(crate) type At = (f32, f32);

// ---------------------------------------------------------------------------- the view

/// What the tricks see on top of the rest of the observation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrickView {
    /// Walls and hedges of the map in sight round the victory and fuel points: the thick ones,
    /// and of the others those an enemy stands at.
    pub cover: Vec<SeenCover>,
    /// The player's own mortars and howitzers.
    pub tubes: Vec<Tube>,
    /// Satchels and smoke grenades that can be thrown now.
    pub throws: Vec<Card>,
    /// Doors of the houses near engineers that could wire them.
    pub doors: Vec<HouseDoor>,
    /// Smoke that hangs over the field where the team has somebody about.
    pub smoke: Vec<Cloud>,
    /// How far one sees from the victory points, 0 in a warren and 1 on a steppe. Only an
    /// army that is about to choose between a Panther and an Elefant asks.
    pub openness: Option<f32>,
}

/// A wall or hedge that shelters whoever stands behind it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SeenCover {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    /// Across the wall.
    pub normal: (f32, f32),
    pub heavy: bool,
}

/// One of the player's own guns that lob shells.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tube {
    pub squad: SquadId,
    /// The barrage it fires, how many shells of it left the tube, and where to.
    pub barrage: Option<A>,
    pub fired: u32,
    pub at: At,
    /// Seconds until its main barrage is ready, which reaches from `min` to `range` (m).
    pub ready_in: f32,
    pub range: f32,
    pub min: f32,
    pub munitions: f32,
    /// The shell it aimed by itself that left last and still flies: how long ago (s), where to.
    pub shell: Option<(f32, At)>,
    /// Seconds until it can aim another one by itself.
    pub reload: f32,
}

/// A door of a house, and the step before it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HouseDoor {
    pub house: u32,
    pub door: At,
    pub step: At,
    pub wired: bool,
}

/// A cloud of smoke.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cloud {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub left: f32,
}

/// Cover this far (m) round a point matters to it.
const COVER_ROUND_M: f32 = 32.0;
/// Houses this near (m) an engineer have their doors looked at.
const DOORS_NEAR_M: f32 = 35.0;
/// And this near (m) a victory or fuel point.
const DOORS_AT_POINT_M: f32 = 30.0;
/// A cloud is seen from this far (m), whatever hides in it.
const CLOUD_SEEN_M: f32 = 80.0;
/// Rays from every victory point, and the distances (m) looked at along each.
const OPEN_RAYS: u32 = 16;
const OPEN_STEPS: [f32; 3] = [25.0, 45.0, 65.0];
/// The card that brings an Elefant.
pub(crate) const ELEFANT_CARD: &str = "elefant_unlock";

/// Points worth a trick.
fn prize(kind: PointKind) -> bool {
    matches!(kind, PointKind::Victory | PointKind::Fuel)
}

impl SimWorld {
    pub(crate) fn trick_view(&self, player: PlayerId) -> TrickView {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let army = self.players.get(player as usize).map(|p| p.faction);
        let own = || {
            self.squads
                .values()
                .filter(move |s| s.owner == player && s.models > 0 && s.boarded_in.is_none())
        };
        let prizes: Vec<At> = self
            .points
            .iter()
            .filter(|p| prize(p.kind))
            .map(|p| (p.x, p.z))
            .collect();
        let near_prize =
            |x: f32, z: f32, r: f32| prizes.iter().any(|p| dist_sq(p.0, p.1, x, z) <= r * r);
        let foes: Vec<At> = (self.squads.values())
            .filter(|s| s.team != team && s.models > 0)
            .map(|s| (s.x, s.z))
            .collect();
        TrickView {
            cover: self
                .map
                .cover
                .objects
                .iter()
                .filter(|c| c.destructible && c.level > 0 && c.hp > 0.0)
                .filter(|c| near_prize(c.x, c.z, COVER_ROUND_M))
                .filter(|c| c.level >= 2 || foes.iter().any(|f| dist(*f, (c.x, c.z)) <= SHELTERS_M))
                // Last: a line of sight costs more than all of the above.
                .filter(|c| self.is_point_visible_to_team(team, c.x, c.z))
                .map(|c| SeenCover {
                    id: c.entity_id,
                    x: c.x,
                    z: c.z,
                    normal: (c.normal_x, c.normal_z),
                    heavy: c.level >= 2,
                })
                .collect(),
            tubes: own()
                .filter(|s| !s.role.is_vehicle() && s.weapon.is_mortar)
                .filter_map(|s| {
                    let spec = crate::barrage_spec(army?, s)?;
                    let run = self.m23.barrages.iter().find(|b| b.squad_id == s.id);
                    let shell = self
                        .grenades
                        .iter()
                        .filter(|g| g.source_squad == Some(s.id) && run.is_none())
                        .filter(|g| g.payload == GrenadePayload::Blast)
                        .map(|g| (g.fuse_total - g.fuse_remaining, (g.target_x, g.target_z)))
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    Some(Tube {
                        squad: s.id,
                        barrage: run.map(|b| b.archetype),
                        fired: run.map_or(0, |b| b.fired_ticks.len() as u32),
                        at: run.map_or((s.x, s.z), |b| b.target),
                        ready_in: s.barrage_cd_secs.max(0.0),
                        range: spec.range,
                        min: crate::combat::minimum_range::ai_barrage_min_range(s.role),
                        munitions: spec.cost_mun,
                        shell,
                        reload: s.shot_cooldown,
                    })
                })
                .collect(),
            throws: own()
                .filter(|s| !s.retreating && s.role.is_infantry())
                .flat_map(|s| self.trick_throws(s))
                .collect(),
            doors: self.trick_doors(player, &near_prize),
            smoke: self
                .smoke_clouds
                .iter()
                .filter(|c| c.remaining_secs > 0.0)
                .filter(|c| {
                    let near = |x: f32, z: f32| dist((x, z), (c.x, c.z)) <= CLOUD_SEEN_M;
                    (self.squads.values()).any(|s| s.team == team && s.models > 0 && near(s.x, s.z))
                })
                .map(|c| Cloud {
                    x: c.x,
                    z: c.z,
                    radius: c.radius,
                    left: c.remaining_secs,
                })
                .collect(),
            openness: self
                .active_retail_commander(player)
                .filter(|_| {
                    let seat = self.players.get(player as usize);
                    seat.is_some_and(|p| p.command_points >= crate::ai_pincer::ELEFANT_SOON_CP)
                })
                .filter(|c| c.doctrine().iter().any(|a| a.key() == ELEFANT_CARD))
                .filter(|_| !own().any(|s| s.retail_squad.contains("elefant")))
                .map(|_| self.openness()),
        }
    }

    /// Satchels and smoke grenades squad `s` can throw now.
    fn trick_throws(&self, s: &crate::Squad) -> Vec<Card> {
        let Some(kit) = self.squad_kit(s) else {
            return Vec::new();
        };
        kit.abilities
            .iter()
            .filter(|a| matches!(a.archetype, A::Satchel | A::SmokeGrenade))
            .filter(|a| s.vet_level >= a.vet_required && self.ability_lock(s, a).is_none())
            .map(|a| self.effective_ability(s, a))
            .map(|a| Card {
                squad: s.id,
                kind: a.archetype,
                aim: a.target_mode,
                reach: a.range_max,
                min: a.range_min,
                munitions: a.cost_mun,
                stem: a.stem,
                on: false,
            })
            .collect()
    }

    /// The doors of the empty houses that look onto a point and that an engineer could reach.
    fn trick_doors(
        &self,
        player: PlayerId,
        near_prize: &dyn Fn(f32, f32, f32) -> bool,
    ) -> Vec<HouseDoor> {
        let Some(seat) = self.players.get(player as usize) else {
            return Vec::new();
        };
        let wire = FieldDefenseKind::BarbedWire;
        let crews: Vec<At> = self
            .squads
            .values()
            .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
            .filter(|s| s.role == SquadRole::Pioneer && Self::squad_is_idle(s))
            .filter(|s| FieldDefenseKind::can_build(seat.faction, s.role, seat.commander, wire))
            .map(|s| (s.x, s.z))
            .collect();
        if crews.is_empty() {
            return Vec::new();
        }
        self.world_buildings
            .iter()
            .filter(|b| !b.destroyed && b.hp > 0.0 && b.num_squad_slots > 0)
            .filter(|b| near_prize(b.x, b.z, DOORS_AT_POINT_M))
            .filter(|b| crews.iter().any(|c| dist(*c, (b.x, b.z)) <= DOORS_NEAR_M))
            .flat_map(|b| {
                let wired = self.wired_doors(b);
                b.door_positions()
                    .into_iter()
                    .zip(b.door_approach_points())
                    .zip(wired)
                    .map(|((door, step), wired)| HouseDoor {
                        house: b.id,
                        door,
                        step,
                        wired,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// How far one sees from the victory points of this map: 0 not across a road, 1 as far as
    /// a tank shoots, whichever way one looks.
    pub fn openness(&self) -> f32 {
        let eyes: Vec<At> = self
            .points
            .iter()
            .filter(|p| p.kind == PointKind::Victory)
            .map(|p| (p.x, p.z))
            .collect();
        let rays = eyes.iter().flat_map(|p| {
            (0..OPEN_RAYS).map(move |k| {
                let a = k as f32 * std::f32::consts::TAU / OPEN_RAYS as f32;
                (*p, (a.psin(), a.pcos()))
            })
        });
        let free: usize = rays
            .map(|(p, way)| {
                OPEN_STEPS
                    .iter()
                    .take_while(|d| {
                        !self.terrain_blocks_sight(p.0, p.1, p.0 + way.0 * **d, p.1 + way.1 * **d)
                    })
                    .count()
            })
            .sum();
        let all = eyes.len() * OPEN_RAYS as usize * OPEN_STEPS.len();
        free as f32 / all.max(1) as f32
    }
}

impl Tube {
    pub(crate) fn ready(&self) -> bool {
        self.ready_in <= 0.0
    }
}

// ---------------------------------------------------------------------------- the state

/// What the tricks remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiTricks {
    /// Mortars whose smoke is to be followed by high explosive.
    pub(crate) swaps: BTreeMap<SquadId, Swap>,
    /// Points somebody holds from inside the smoke.
    pub(crate) jams: BTreeMap<PointId, Jam>,
    /// Emplacements seen, and still there as far as anybody knows.
    pub(crate) nests: BTreeMap<u32, SeenWork>,
    /// When and where an enemy sniper was seen last.
    pub(crate) sniper_seen: Option<(u64, At)>,
    /// Houses with wire across every door.
    pub(crate) sealed: BTreeSet<u32>,
    /// Since when the enemy has most of his army in one place, and where.
    pub(crate) massed: Option<(u64, At)>,
}

/// A mortar that blinds a gun and then shells it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Swap {
    pub at: At,
    pub since: u64,
    /// The first shell of smoke has left the tube.
    pub away: bool,
}

/// A point held from inside the smoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Jam {
    pub squad: SquadId,
    pub until: u64,
}

// ---------------------------------------------------------------------------- the numbers

/// A wall this near (m) to an enemy that stands still is the one he shelters behind.
const SHELTERS_M: f32 = 3.2;
/// Munitions left over before a satchel goes on a wall.
const SATCHEL_SPARE: f32 = 110.0;
/// A satchel carrier walks this far (m) to a wall or an emplacement.
const SATCHEL_WALK_M: f32 = 26.0;
/// Engineers walk this far (m) to a wire.
const WIRE_WALK_M: f32 = 22.0;
/// No wire before this (s): an early roll costs the engineers more ground than it holds.
const WIRE_FROM_SECS: u64 = 360;
/// A house this near (m) a held victory point is wired shut.
const SEAL_NEAR_M: f32 = 28.0;
/// One with more doors than this is not.
const SEAL_DOORS: usize = 2;
/// Wire goes this far (m) to the side of a mine.
const WIRE_BESIDE_MINE_M: f32 = 4.0;
/// Wire goes this far (m) from the middle line of a wall.
const WIRE_OFF_WALL_M: f32 = 1.4;

impl AiM86 {
    /// The tricks that come before the barrages, the pushes and the orders for idle squads.
    pub(crate) fn note_the_field(&mut self, obs: &PlayerObservation) {
        let view = &obs.m85.m86;
        let clouded = |w: &SeenWork| under_smoke(obs, (w.x, w.z));
        self.tricks
            .nests
            .retain(|id, w| view.works.iter().any(|s| s.id == *id) || clouded(w));
        for w in view
            .works
            .iter()
            .filter(|w| crate::ai_ladder_tactics::emplacement(w.kind))
        {
            self.tricks.nests.insert(w.id, *w);
        }
        let sniper =
            |e: &crate::ObservedEnemy| e.role == SquadRole::Sniper && e.ticks_since_seen == 0;
        if let Some(e) = obs.enemies.iter().find(|e| sniper(e)) {
            self.tricks.sniper_seen = Some((obs.tick, (e.x, e.z)));
        }
        for d in &view.tricks.doors {
            let open = view
                .tricks
                .doors
                .iter()
                .any(|o| o.house == d.house && !o.wired);
            if open {
                self.tricks.sealed.remove(&d.house);
            } else {
                self.tricks.sealed.insert(d.house);
            }
        }
    }

    // ------------------------------------------------------------------ cover

    /// [`Rule::CoverBreach`]: the wall an enemy stands behind first, then those he will shoot
    /// at a point from.
    pub(crate) fn breach_cover(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let walls = doomed_cover(obs);
        if walls.is_empty() {
            return;
        }
        let refs: Vec<&SeenWork> = walls.iter().collect();
        self.shoot_works(obs, Rule::CoverBreach, &refs, 6, d);
        for c in &obs.m85.m86.tricks.throws {
            let Some(sq) = own(obs, c.squad) else {
                continue;
            };
            if c.kind != A::Satchel
                || c.munitions + SATCHEL_SPARE > d.munitions
                || !sq.idle
                || sq.in_combat
                || sq.suppression > 0.1
                || !d.free(sq)
                || !self.ready(Rule::CoverBreach, sq.id, obs.tick, 30)
                || enemy_near(obs, (sq.x, sq.z), 34.0, 6)
            {
                continue;
            }
            let here = (sq.x, sq.z);
            let wall = walls
                .iter()
                .filter(|w| dist(here, (w.x, w.z)) <= SATCHEL_WALK_M)
                .filter(|w| !friend_near_but(obs, (w.x, w.z), 7.0, sq.id))
                .min_by(|a, b| {
                    dist(here, (a.x, a.z))
                        .total_cmp(&dist(here, (b.x, b.z)))
                        .then(a.id.cmp(&b.id))
                });
            if let Some(w) = wall {
                d.munitions -= c.munitions;
                d.order(sq.id, press(c, (w.x, w.z), None, None));
                self.note(Rule::CoverBreach, sq.id, obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ emplacements

    /// The emplacements in sight, and those the smoke hides.
    pub(crate) fn known_nests(&self, obs: &PlayerObservation) -> Vec<SeenWork> {
        if self.has(Rule::SmokeAssault) {
            return self.tricks.nests.values().copied().collect();
        }
        let works = &obs.m85.m86.works;
        works
            .iter()
            .filter(|w| crate::ai_ladder_tactics::emplacement(w.kind))
            .copied()
            .collect()
    }

    /// [`Rule::SmokeAssault`]: a smoke grenade where no mortar has smoke, and the satchels of
    /// whoever carries them while the crew sees nothing.
    pub(crate) fn storm_nest(
        &mut self,
        obs: &PlayerObservation,
        w: &SeenWork,
        friends: f32,
        d: &mut Desk,
    ) {
        let at = (w.x, w.z);
        let key = 30_000 + w.id;
        let blind = under_smoke(obs, at);
        let throws = &obs.m85.m86.tricks.throws;
        if !blind && friends >= 2.0 && self.ready(Rule::Breach, key, obs.tick, 22) {
            let smoke = throws.iter().find(|c| {
                c.kind == A::SmokeGrenade
                    && c.munitions + 30.0 <= d.munitions
                    && own(obs, c.squad).is_some_and(|s| {
                        d.free(s) && s.suppression < 0.5 && dist((s.x, s.z), at) <= c.reach
                    })
            });
            if let Some(c) = smoke {
                d.munitions -= c.munitions;
                d.order(c.squad, press(c, at, None, None));
                self.note(Rule::Breach, key, obs.tick);
                self.note(Rule::SmokeAssault, c.squad, obs.tick);
                self.smoked.insert(w.id, obs.tick);
            }
        }
        if !blind {
            return;
        }
        for c in throws.iter().filter(|c| c.kind == A::Satchel) {
            let Some(sq) = own(obs, c.squad) else {
                continue;
            };
            let away = dist((sq.x, sq.z), at);
            if c.munitions + 10.0 > d.munitions
                || !d.free(sq)
                || sq.hp_ratio < 0.5
                || away > SATCHEL_WALK_M
                || !self.ready(Rule::SmokeAssault, sq.id, obs.tick, 8)
            {
                continue;
            }
            // Out of reach it walks up to it by itself, and throws.
            d.munitions -= c.munitions;
            d.order(sq.id, press(c, at, None, None));
            self.note(Rule::SmokeAssault, sq.id, obs.tick);
        }
    }

    // ------------------------------------------------------------------ wire

    /// [`Rule::WireTraps`]: one job at a time, for engineers with nothing better to do.
    pub(crate) fn wire_traps(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if obs.tick < WIRE_FROM_SECS * SEC || !self.ready(Rule::WireTraps, 0, obs.tick, 40) {
            return;
        }
        let Some(foe) = enemy_base(obs) else {
            return;
        };
        let held = |p: &&ObservedPoint| {
            prize(p.kind)
                && p.owner_team == Some(obs.team)
                && !enemy_near(obs, (p.x, p.z), 60.0, 12)
        };
        let points: Vec<At> = obs.points.iter().filter(held).map(|p| (p.x, p.z)).collect();
        let jobs = self
            .door_jobs(obs, &points)
            .into_iter()
            .chain(wall_jobs(obs, &points, foe))
            .chain(mine_jobs(obs, foe));
        for job in jobs {
            if !self.ready(Rule::WireTraps, job.key, obs.tick, 90) || wire_lies(obs, job.at) {
                continue;
            }
            let builder = obs
                .own_squads
                .iter()
                .filter(|s| {
                    s.role == SquadRole::Pioneer
                        && obs.m60.wire_builders.contains(&s.id)
                        && s.idle
                        && !s.in_combat
                        && d.free(s)
                        && dist((s.x, s.z), job.at) <= WIRE_WALK_M
                        && crate::ai_construction::ai_safe_to_dig(obs, s, job.at.0, job.at.1)
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, job.at.0, job.at.1)
                        .total_cmp(&dist_sq(b.x, b.z, job.at.0, job.at.1))
                        .then(a.id.cmp(&b.id))
                });
            if let Some(s) = builder {
                d.order(
                    s.id,
                    SimCommand::BuildFieldDefense {
                        squad_id: s.id,
                        kind: FieldDefenseKind::BarbedWire,
                        x: job.at.0,
                        z: job.at.1,
                        yaw: job.yaw,
                    },
                );
                self.note(Rule::WireTraps, job.key, obs.tick);
                self.done.insert((Rule::WireTraps, 0), obs.tick);
                return;
            }
        }
    }

    /// The open doors of the house nearest to each held victory point, if nobody of ours is in
    /// it and two rolls shut it.
    fn door_jobs(&self, obs: &PlayerObservation, points: &[At]) -> Vec<WireJob> {
        let doors = &obs.m85.m86.tricks.doors;
        let mut jobs = Vec::new();
        for g in &obs.garrison_spots {
            let near = points.iter().any(|p| dist(*p, (g.x, g.z)) <= SEAL_NEAR_M);
            let mine: Vec<&HouseDoor> = doors.iter().filter(|o| o.house == g.building_id).collect();
            if !near || g.friendly || g.occupied || mine.is_empty() || mine.len() > SEAL_DOORS {
                continue;
            }
            for (i, o) in mine.iter().enumerate().filter(|(_, o)| !o.wired) {
                let (dx, dz) = (o.step.0 - o.door.0, o.step.1 - o.door.1);
                jobs.push(WireJob {
                    key: 90_000 + g.building_id * 4 + i as u32,
                    at: o.step,
                    yaw: dx.patan2(-dz),
                });
            }
        }
        jobs
    }

    /// Whether nobody comes out of house `id` again.
    pub(crate) fn sealed(&self, id: u32) -> bool {
        self.tricks.sealed.contains(&id)
    }
}

/// A roll of wire to be laid.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WireJob {
    key: u32,
    at: At,
    yaw: f32,
}

/// The enemy's side of the walls that shelter the squads on a held point.
fn wall_jobs(obs: &PlayerObservation, points: &[At], foe: At) -> Vec<WireJob> {
    let mut jobs = Vec::new();
    for p in points {
        let l = dist(*p, foe).max(1.0);
        let way = ((foe.0 - p.0) / l, (foe.1 - p.1) / l);
        for c in obs.m85.m86.tricks.cover.iter().filter(|c| c.heavy) {
            let (dx, dz) = (c.x - p.0, c.z - p.1);
            let ahead = dx * way.0 + dz * way.1;
            // It lies across the way in, on the point's far side but still on the point.
            let faces = c.normal.0 * way.0 + c.normal.1 * way.1;
            if !(1.0..=11.0).contains(&ahead) || dist(*p, (c.x, c.z)) > 12.0 || faces.abs() < 0.75 {
                continue;
            }
            let (nx, nz) = (c.normal.0 * faces.signum(), c.normal.1 * faces.signum());
            jobs.push(WireJob {
                key: 200_000 + c.id % 1_000_000,
                at: (c.x + nx * WIRE_OFF_WALL_M, c.z + nz * WIRE_OFF_WALL_M),
                yaw: nx.patan2(-nz),
            });
        }
    }
    jobs
}

/// A roll on either side of every mine of the team: cars and squads that go round the wire
/// drive over the mine.
fn mine_jobs(obs: &PlayerObservation, foe: At) -> Vec<WireJob> {
    let mut jobs = Vec::new();
    for m in &obs.m71.team_mines {
        let l = dist(*m, foe).max(1.0);
        let way = ((foe.0 - m.0) / l, (foe.1 - m.1) / l);
        for (i, side) in [1.0f32, -1.0].into_iter().enumerate() {
            let at = (
                m.0 - way.1 * side * WIRE_BESIDE_MINE_M,
                m.1 + way.0 * side * WIRE_BESIDE_MINE_M,
            );
            // Mines have no number of their own in the observation; the ground has.
            let cell = ((m.0 + 1000.0) / 4.0) as u32 * 1000 + ((m.1 + 1000.0) / 4.0) as u32;
            jobs.push(WireJob {
                key: 2_000_000 + cell * 2 + i as u32,
                at,
                yaw: way.0.patan2(-way.1),
            });
        }
    }
    jobs
}

/// The walls to be taken down, the one an enemy stands behind first.
fn doomed_cover(obs: &PlayerObservation) -> Vec<SeenWork> {
    let Some(foe) = enemy_base(obs) else {
        return Vec::new();
    };
    let taken = |c: &SeenCover| {
        obs.m68b.enemies.iter().any(|e| {
            !e.role.is_vehicle()
                && !e.retreating
                && e.speed < 0.3
                && dist((e.x, e.z), (c.x, c.z)) <= SHELTERS_M
        })
    };
    let overlooks = |c: &SeenCover| {
        c.heavy
            && obs.points.iter().filter(|p| prize(p.kind)).any(|p| {
                let at = (p.x, p.z);
                let l = dist(at, foe).max(1.0);
                let ahead = ((c.x - p.x) * (foe.0 - p.x) + (c.z - p.z) * (foe.1 - p.z)) / l;
                let contested = enemy_near(obs, at, 45.0, 30);
                contested && ahead >= 9.0 && dist(at, (c.x, c.z)) <= COVER_ROUND_M
            })
    };
    let mut out: Vec<(bool, SeenWork)> = obs
        .m85
        .m86
        .tricks
        .cover
        .iter()
        .filter_map(|c| {
            let now = taken(c);
            (now || overlooks(c)).then_some((
                !now,
                SeenWork {
                    id: c.id,
                    kind: FieldDefenseKind::Sandbags,
                    x: c.x,
                    z: c.z,
                },
            ))
        })
        .collect();
    out.sort_by_key(|(later, w)| (*later, w.id));
    // While somebody shelters behind a wall the others can wait.
    let urgent = out.iter().any(|o| !o.0);
    out.retain(|o| !urgent || !o.0);
    out.into_iter().map(|o| o.1).collect()
}

// ---------------------------------------------------------------------------- helpers

/// The nearest base of the enemy to our own.
pub(crate) fn enemy_base(obs: &PlayerObservation) -> Option<At> {
    obs.m71
        .seats
        .iter()
        .filter(|s| s.team != obs.team)
        .map(|s| (s.x, s.z))
        .min_by(|a, b| dist(*a, obs.hq).total_cmp(&dist(*b, obs.hq)))
}

/// Whether smoke hangs over `at`.
pub(crate) fn under_smoke(obs: &PlayerObservation, at: At) -> bool {
    obs.m85
        .m86
        .tricks
        .smoke
        .iter()
        .any(|c| dist((c.x, c.z), at) <= c.radius)
}

/// Whether a friend other than squad `but` stands within `r` metres of `at`.
fn friend_near_but(obs: &PlayerObservation, at: At, r: f32, but: SquadId) -> bool {
    let near = |x: f32, z: f32| dist_sq(x, z, at.0, at.1) <= r * r;
    (obs.own_squads.iter()).any(|s| s.id != but && near(s.x, s.z))
        || obs.m71.allies.iter().any(|a| near(a.x, a.z))
}

/// Whether wire lies at `at`, or is being laid there.
fn wire_lies(obs: &PlayerObservation, at: At) -> bool {
    obs.m60
        .team_wire
        .iter()
        .any(|w| dist_sq(w.0, w.1, at.0, at.1) <= 2.5 * 2.5)
        || obs
            .defense_sites
            .iter()
            .any(|w| dist_sq(w.x, w.z, at.0, at.1) <= 2.5 * 2.5)
}

/// Whether `s` is a squad that fights on foot and can be sent somewhere.
pub(crate) fn sendable(s: &ObservedSquad) -> bool {
    matches!(
        s.role,
        SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::Pioneer
    ) && !s.retreating
        && !s.garrisoned
        && s.hp_ratio > 0.45
        && s.suppression < 0.5
}

/// A step from `at` toward the player's own side.
pub(crate) fn homeward(obs: &PlayerObservation, at: At, d: f32) -> At {
    toward(at, obs.hq, d)
}

/// Whether anybody of ours is too near `at` for shells.
pub(crate) fn too_near_for_shells(obs: &PlayerObservation, at: At) -> bool {
    friend_near(obs, at, 12.0)
}
