//! Milestone 86: the tactics of [`crate::ai_ladder`]. One function per rule; each looks at the
//! observation, gives its orders and takes the squads it used off the list of the rules that
//! come after it.

use poz2_map::portable_math::PortableMath;
use crate::ai_ladder::{AiM86, Card, Hold, Rule, SEC, SeenWork};
use crate::ai_snares_and_mines::{clear_orders, inner, retreats};
use crate::ai_capture_discipline::{fights_on_foot, own};
use crate::ai_objectives::{foe_strength, strength, AiM85};
use crate::ai_observed_enemies::SeenEnemy;
use crate::ai_unorthodox::under_smoke;
use crate::squad_kits::{AbilityArchetype as A, AbilityTargetMode as Aim};
use crate::{
    FieldDefenseKind, ObservedEnemy, ObservedSquad, OrderKind, PlayerObservation, PointKind,
    SimCommand, SquadId, SquadRole, dist_sq, wrap_angle,
};

/// The orders of a think so far, and which squads they leave free.
pub(crate) struct Desk<'a> {
    pub cmds: &'a mut Vec<SimCommand>,
    /// Squads that get no more orders in this think.
    pub handled: &'a mut Vec<u32>,
    /// Squads with an errand.
    pub reserved: &'a mut Vec<u32>,
    /// What the bank holds after `cmds`, less what is saved for weapons.
    pub munitions: f32,
    pub manpower: f32,
}

impl Desk<'_> {
    pub(crate) fn free(&self, sq: &ObservedSquad) -> bool {
        !sq.retreating && !self.handled.contains(&sq.id) && !self.reserved.contains(&sq.id)
    }

    /// Give `sq` the order and keep the other rules off it.
    pub(crate) fn order(&mut self, id: SquadId, cmd: SimCommand) {
        clear_orders(self.cmds, id);
        self.cmds.push(cmd);
        self.take(id);
    }

    pub(crate) fn take(&mut self, id: SquadId) {
        if !self.handled.contains(&id) {
            self.handled.push(id);
        }
    }
}

/// How far a flamethrower carried by men reaches (m).
const FLAME_REACH_M: f32 = 15.0;

/// A place on the map.
type At = (f32, f32);

pub(crate) fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    dist_sq(a.0, a.1, b.0, b.1).sqrt()
}

/// The point `d` metres from `from` on the way to `to`.
pub(crate) fn toward(from: (f32, f32), to: (f32, f32), d: f32) -> (f32, f32) {
    let l = dist(from, to).max(0.01);
    (
        from.0 + (to.0 - from.0) / l * d,
        from.1 + (to.1 - from.1) / l * d,
    )
}

pub(crate) fn bearing(from: (f32, f32), to: (f32, f32)) -> f32 {
    (to.0 - from.0).patan2(to.1 - from.1)
}

/// Press the button.
pub(crate) fn press(
    card: &Card,
    at: (f32, f32),
    target: Option<SquadId>,
    end: Option<(f32, f32)>,
) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id: card.squad,
        ability_stem: card.stem.clone(),
        target_x: at.0,
        target_z: at.1,
        target_squad: target,
        end_x: end.map(|e| e.0),
        end_z: end.map(|e| e.1),
    }
}

/// Press the button `stem` of `squad`, one that needs no target.
pub(crate) fn press_stem(squad: SquadId, stem: &str, at: (f32, f32)) -> SimCommand {
    SimCommand::ActivateSquadAbility {
        squad_id: squad,
        ability_stem: stem.to_string(),
        target_x: at.0,
        target_z: at.1,
        target_squad: None,
        end_x: None,
        end_z: None,
    }
}

/// Enemy infantry and guns in sight or seen within `secs`.
fn seen_within(obs: &PlayerObservation, secs: u64) -> impl Iterator<Item = &ObservedEnemy> {
    obs.enemies
        .iter()
        .filter(move |e| e.models > 0 && e.ticks_since_seen <= secs * SEC)
}

/// Whether an enemy was seen within `r` metres of `at` in the last `secs`.
pub(crate) fn enemy_near(obs: &PlayerObservation, at: (f32, f32), r: f32, secs: u64) -> bool {
    seen_within(obs, secs).any(|e| dist_sq(e.x, e.z, at.0, at.1) <= r * r)
}

/// Whether a friend stands within `r` metres of `at`.
pub(crate) fn friend_near(obs: &PlayerObservation, at: (f32, f32), r: f32) -> bool {
    obs.own_squads
        .iter()
        .any(|s| dist_sq(s.x, s.z, at.0, at.1) <= r * r)
        || obs
            .m71
            .allies
            .iter()
            .any(|a| dist_sq(a.x, a.z, at.0, at.1) <= r * r)
}

fn armoured(role: SquadRole) -> bool {
    role.is_vehicle() && !matches!(role, SquadRole::ScoutVehicle | SquadRole::RocketArtillery)
}

/// An emplacement: something that shoots and does not move.
pub(crate) fn emplacement(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::Bunker
            | FieldDefenseKind::MortarPit
            | FieldDefenseKind::Pak43
            | FieldDefenseKind::Bofors
            | FieldDefenseKind::SeventeenPounder
    )
}

/// Something the enemy stands behind.
fn enemy_cover(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::Sandbags
            | FieldDefenseKind::BarbedWire
            | FieldDefenseKind::TankTrap
            | FieldDefenseKind::SlitTrench
    )
}

impl AiM86 {
    /// The rules that come before the barrages, the pushes and the orders for idle squads.
    pub(crate) fn tactics(&mut self, obs: &PlayerObservation, m85: &mut AiM85, d: &mut Desk) {
        self.note_the_field(obs);
        self.watch_mass(obs);
        self.keep_shooting(obs, d);
        self.follow_smoke(obs, m85, d);
        self.hold_jams(obs, d);
        self.okw_tactics(obs, d);
        if self.has(Rule::FieldRefill) {
            self.field_refill(obs, d);
        }
        if self.has(Rule::Camo) {
            self.camouflage(obs, d);
        }
        if self.has(Rule::AmbushSteal) {
            self.infiltrate(obs, d);
        }
        if self.has(Rule::ForwardRetreat) {
            self.forward_retreat(obs, d);
        }
        if self.has(Rule::GrabWeapons) {
            self.grab_weapons(obs, d);
        }
        if self.has(Rule::LateMerge) {
            self.merge_ranks(obs, d);
        }
        let holds = [
            Rule::GunAmbush,
            Rule::Camo,
            Rule::Ambush,
            Rule::SpotterFlares,
        ];
        if holds.iter().any(|r| self.has(*r)) {
            self.hold_fire(obs, d);
        }
        if self.has(Rule::Ram) {
            self.ram(obs, d);
        }
        if self.has(Rule::BlindOverwatch) {
            self.blind_overwatch(obs, d);
        }
        if self.has(Rule::SmokeCap) {
            self.smoke_points(obs, d);
        }
        if self.has(Rule::SmokeGun) {
            self.smoke_gun(obs, d);
        }
        if self.has(Rule::SmokeCancel) {
            self.blind_guns(obs, d);
        }
        if self.has(Rule::Breach) {
            self.breach(obs, d);
        }
        if self.has(Rule::CircleShell) {
            self.shell_circles(obs, m85, d);
        }
        if self.has(Rule::SecondBarrage) {
            self.second_barrage(obs, m85, d);
        }
        if self.has(Rule::SpecialRounds) || self.has(Rule::MarkTarget) || self.has(Rule::FieldCare)
        {
            self.buttons(obs, d);
        }
        if self.has(Rule::VanishFire) {
            self.fire_after(obs, d);
        }
        if self.has(Rule::DenyWeapon) {
            self.deny_weapons(obs, d);
        }
        if self.has(Rule::CoverDenial) {
            self.shoot_up_cover(obs, d);
        }
        if self.has(Rule::CoverBreach) {
            self.breach_cover(obs, d);
        }
        if self.has(Rule::SpotterFlares) {
            self.flare_for_guns(obs, d);
        }
        if self.has(Rule::ProbeFlares) {
            self.probe(obs, m85, d);
        }
        if self.has(Rule::Flares) {
            self.flares(obs, d);
        }
        if self.has(Rule::SniperEscort) {
            self.escort_sniper(obs, d);
        }
        if self.has(Rule::Wire) {
            self.wire(obs, d);
        }
        if self.has(Rule::WireTraps) {
            self.wire_traps(obs, d);
        }
        if self.has(Rule::WireCut) {
            self.cut_wire(obs, d);
        }
    }

    fn cards<'a>(
        &self,
        obs: &'a PlayerObservation,
        kinds: &'a [A],
    ) -> impl Iterator<Item = (&'a Card, &'a ObservedSquad)> + use<'a> {
        obs.m85
            .m86
            .hand
            .iter()
            .filter(|c| kinds.contains(&c.kind))
            .filter_map(|c| own(obs, c.squad).map(|s| (c, s)))
    }

    // ------------------------------------------------------------------ ground fire

    /// Squads told to shoot at a spot shoot until they are told to stop.
    fn keep_shooting(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let mut over = Vec::new();
        for (&id, &until) in &self.ground_fire {
            let Some(sq) = own(obs, id) else {
                continue;
            };
            // It never ends by itself, so it is the squad's order that counts, not who has
            // the squad now.
            let shoots = matches!(sq.order, OrderKind::AttackGround { .. });
            let ordered = (d.cmds.iter())
                .map(crate::ai_snares_and_mines::inner)
                .any(|c| c.squad_id() == Some(id) && c.replaces_squad_order());
            if sq.retreating || !shoots {
                over.push(id);
            } else if ordered {
                // Remembered until it is seen to do that: the order can still be dropped.
            } else if obs.tick >= until || d.handled.contains(&id) {
                d.order(id, SimCommand::Stop { squad_id: id });
            } else {
                d.take(id);
            }
        }
        for id in over {
            self.ground_fire.remove(&id);
        }
    }

    fn shoot_at(
        &mut self,
        obs: &PlayerObservation,
        rule: Rule,
        id: SquadId,
        at: (f32, f32),
        secs: u64,
        d: &mut Desk,
    ) {
        d.order(
            id,
            SimCommand::AttackGround {
                squad_id: id,
                x: at.0,
                z: at.1,
            },
        );
        self.ground_fire.insert(id, obs.tick + secs * SEC);
        self.note(rule, id, obs.tick);
    }

    /// Whether own gun or tank `sq` can hit `at` from where it stands.
    fn bears_on(obs: &PlayerObservation, sq: &ObservedSquad, at: (f32, f32)) -> bool {
        let Some(reach) = obs
            .m60
            .ground_attackers
            .iter()
            .find(|g| g.0 == sq.id)
            .map(|g| g.1)
        else {
            return false;
        };
        if dist((sq.x, sq.z), at) > reach {
            return false;
        }
        if sq.role != SquadRole::AtGun {
            return true;
        }
        obs.m85.guns.iter().any(|g| {
            g.squad == sq.id
                && g.setup >= 0.95
                && wrap_angle(bearing((sq.x, sq.z), at) - g.facing).abs() <= g.half_arc
        })
    }

    /// Shoot at the spot where a hurt vehicle just drove out of sight: it cannot have got far.
    fn fire_after(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let gone: Vec<(SquadId, (f32, f32))> = self
            .tracks
            .iter()
            .filter(|(id, t)| {
                let age = obs.tick.saturating_sub(t.seen);
                age > 0 && age <= 2 * SEC && t.hp < 0.75 && obs.m68b.enemy(**id).is_none()
            })
            .map(|(id, t)| {
                let secs = obs.tick.saturating_sub(t.seen) as f32 / SEC as f32 + 0.6;
                let run = t.speed * secs;
                let at = (
                    t.at.0 + t.heading.psin() * run,
                    t.at.1 + t.heading.pcos() * run,
                );
                (*id, at)
            })
            .collect();
        for (target, at) in gone {
            if !self.ready(Rule::VanishFire, target, obs.tick, 6) || friend_near(obs, at, 6.0) {
                continue;
            }
            let shooters: Vec<SquadId> = obs
                .own_squads
                .iter()
                .filter(|s| {
                    matches!(
                        s.role,
                        SquadRole::AtGun
                            | SquadRole::TankDestroyer
                            | SquadRole::AssaultGun
                            | SquadRole::LightTank
                    )
                })
                .filter(|s| d.free(s) && Self::bears_on(obs, s, at))
                .filter(|s| {
                    // Not while there is something to be seen and shot.
                    !seen_within(obs, 0).any(|e| dist_sq(e.x, e.z, s.x, s.z) <= 45.0 * 45.0)
                })
                .map(|s| s.id)
                .collect();
            for id in shooters {
                self.shoot_at(obs, Rule::VanishFire, id, at, 3, d);
                self.note(Rule::VanishFire, target, obs.tick);
            }
        }
    }

    /// Guns with nothing better to do take the enemy's sandbags, wire and trenches away. (So
    /// do the tanks of an attack; from level 10 all others are escorting somebody.)
    fn shoot_up_cover(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let covers: Vec<&SeenWork> = obs
            .m85
            .m86
            .works
            .iter()
            .filter(|w| enemy_cover(w.kind))
            .collect();
        self.shoot_works(obs, Rule::CoverDenial, &covers, 8, d);
    }

    pub(crate) fn shoot_works(
        &mut self,
        obs: &PlayerObservation,
        rule: Rule,
        works: &[&SeenWork],
        secs: u64,
        d: &mut Desk,
    ) {
        for sq in &obs.own_squads {
            let heavy = matches!(
                sq.role,
                SquadRole::AtGun
                    | SquadRole::AssaultGun
                    | SquadRole::LightTank
                    | SquadRole::TankDestroyer
            );
            if !heavy || sq.in_combat || !d.free(sq) || !self.ready(rule, sq.id, obs.tick, 12) {
                continue;
            }
            if enemy_near(obs, (sq.x, sq.z), 50.0, 2) {
                continue;
            }
            let near = works
                .iter()
                .filter(|w| Self::bears_on(obs, sq, (w.x, w.z)))
                .filter(|w| !friend_near(obs, (w.x, w.z), 7.0))
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, sq.x, sq.z)
                        .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                        .then(a.id.cmp(&b.id))
                });
            if let Some(w) = near {
                let at = (w.x, w.z);
                self.shoot_at(obs, rule, sq.id, at, secs, d);
                if rule == Rule::Breach && self.has(Rule::SmokeAssault) && under_smoke(obs, at) {
                    self.count(Rule::SmokeAssault);
                }
            }
        }
    }

    // ------------------------------------------------------------------ replacements

    /// A squad that is short of men takes them wherever it can get them: beside a half-track,
    /// a truck, a field headquarters or the ambulance. It used to walk home for every man.
    /// Alone against one enemy it still does: there the men cost the next squad, and the army
    /// lost a point and a half of the rubric by them (four against four it gained a little).
    fn field_refill(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if obs.m85.m86.roster.len() <= 2 {
            return;
        }
        for man in &obs.m85.refills {
            let Some(sq) = own(obs, man.squad) else {
                continue;
            };
            let here = (sq.x, sq.z);
            if sq.retreating
                || sq.in_combat
                || retreats(d.cmds, sq.id)
                || dist(here, obs.hq) <= 24.0
                || d.manpower < man.price
                || !self.ready(Rule::FieldRefill, sq.id, obs.tick, 1)
                || enemy_near(obs, here, 32.0, 3)
            {
                continue;
            }
            let ordered = |c: &SimCommand| matches!(c, SimCommand::Reinforce { squad_id } if *squad_id == sq.id);
            if d.cmds.iter().any(ordered) {
                continue;
            }
            d.cmds.push(SimCommand::Reinforce { squad_id: sq.id });
            d.manpower -= man.price;
            self.note(Rule::FieldRefill, sq.id, obs.tick);
            // It waits for him.
            if sq.idle && sq.models * 4 <= sq.max_models * 3 {
                d.take(sq.id);
            }
        }
    }

    // ------------------------------------------------------------------ ambushes

    /// Nets over the guns. A second press takes them off.
    fn camouflage(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let nets: Vec<Card> = self
            .cards(obs, &[A::Camouflage])
            .filter(|(c, s)| {
                !s.role.is_vehicle()
                    && !s.in_combat
                    && !c.on
                    && self.may_hide(obs, s)
                    && self.ready(Rule::Camo, c.squad, obs.tick, 10)
                    && c.aim == Aim::Toggle
                    && c.munitions <= (d.munitions - 40.0).max(0.0)
            })
            .map(|(c, _)| c.clone())
            .collect();
        for c in nets {
            d.cmds.push(press(&c, (0.0, 0.0), None, None));
            d.munitions -= c.munitions;
            self.note(Rule::Camo, c.squad, obs.tick);
        }
    }

    /// Anti-tank guns let a tank come: at the edge of their range it takes one shell and is
    /// gone, deep inside it takes four before it is out again. A second gun that is still
    /// being laid gets the time for it, and both open up together. Hidden machine guns wait for
    /// the second squad. An army that belongs to a person holds nothing back: he would find a
    /// silent gun when he takes it over again.
    fn hold_fire(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let holding = |id: SquadId| {
            obs.m85
                .m86
                .postures
                .iter()
                .any(|p| p.squad == id && p.holds_fire)
        };
        let mut fire: Vec<(SquadId, SquadId)> = Vec::new();
        let mut wait: Vec<(SquadId, SquadId)> = Vec::new();
        for sq in &obs.own_squads {
            if self.raiding(sq.id) {
                continue;
            }
            if let Some(over) = self.holds.get(&sq.id).and_then(|h| h.over) {
                if holding(sq.id) {
                    d.cmds.push(SimCommand::ToggleHoldFire { squad_id: sq.id });
                } else if obs.tick.saturating_sub(over) >= 3 * SEC {
                    self.holds.remove(&sq.id);
                    continue;
                }
                // It lays its barrel on the tank now; told to face it, it would pack up.
                d.take(sq.id);
                continue;
            }
            let mut for_mate = false;
            // A hidden machine gun waits by the rule for camouflage, a tank gun by its own.
            let mut by = Rule::GunAmbush;
            let target = if obs.m80.ai_takeover {
                None
            } else if self.has(Rule::GunAmbush) && sq.role == SquadRole::AtGun {
                self.lets_tank_come(obs, sq).map(|(tank, mate)| {
                    for_mate = mate;
                    tank
                })
            } else if self.has(Rule::Camo) && sq.role == SquadRole::MachineGun {
                by = Rule::Camo;
                self.lets_men_come(obs, sq)
            } else if self.has(Rule::Ambush) || self.has(Rule::SpotterFlares) {
                // Whoever has just been told to go somewhere goes; an order to shoot waits, and
                // so do the few steps a sniper takes before every shot.
                let sniper = sq.role == SquadRole::Sniper;
                let sent = d.cmds.iter().map(inner).any(|c| {
                    c.squad_id() == Some(sq.id)
                        && c.replaces_squad_order()
                        && !matches!(c, SimCommand::AttackSquad { .. })
                        && !(sniper && matches!(c, SimCommand::Move { .. }))
                });
                self.lets_prey_come(obs, sq)
                    .filter(|_| !sent)
                    .map(|(prey, rule)| {
                        by = rule;
                        prey
                    })
            } else {
                None
            };
            let held = self.holds.get(&sq.id).copied();
            // Counted once for every tank that is let in for the second gun.
            let volley = for_mate || held.is_some_and(|h| h.volley);
            if for_mate && !held.is_some_and(|h| h.volley) {
                self.count(Rule::GunVolley);
            }
            match (target, held) {
                // Snipers are never free, but they can keep quiet where they lie.
                (Some(target), None)
                    if d.free(sq)
                        || sq.idle && matches!(by, Rule::Ambush | Rule::SpotterFlares) =>
                {
                    let hold = Hold {
                        since: obs.tick,
                        target,
                        over: None,
                        volley,
                        by,
                    };
                    self.holds.insert(sq.id, hold);
                    wait.push((sq.id, target));
                }
                (Some(target), Some(h)) if obs.tick.saturating_sub(h.since) < 9 * SEC => {
                    let hold = Hold {
                        target,
                        volley,
                        ..h
                    };
                    self.holds.insert(sq.id, hold);
                    wait.push((sq.id, target));
                }
                (_, Some(h)) => fire.push((sq.id, h.target)),
                _ => {}
            }
        }
        // One opens up: all do.
        let sprung: Vec<SquadId> = fire
            .iter()
            .filter(|f| obs.m68b.enemy(f.1).is_some())
            .map(|f| f.1)
            .collect();
        wait.retain(|w| {
            let now = sprung.contains(&w.1);
            if now {
                fire.push(*w);
            }
            !now
        });
        for (id, _) in wait {
            let by = self.holds.get(&id).map_or(Rule::GunAmbush, |h| h.by);
            if matches!(by, Rule::Ambush | Rule::SpotterFlares) {
                clear_orders(d.cmds, id);
            }
            if !holding(id) {
                d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
                self.count(by);
            }
            d.take(id);
        }
        // They shoot at will again, tanks first. No attack order: a gun that has one packs up
        // and walks after a tank that backs out of its reach.
        for (id, _) in fire {
            if let Some(h) = self.holds.get_mut(&id) {
                h.over = Some(obs.tick);
                // The next ambush of the same squad is ready by the same clock.
                let clock = match h.by {
                    Rule::SpotterFlares => Rule::Ambush,
                    by => by,
                };
                self.note(clock, id, obs.tick);
            }
            d.take(id);
            if holding(id) {
                d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
            }
        }
    }

    /// The tank gun `sq` lets come nearer, and whether it does so only for the second gun.
    fn lets_tank_come(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<(SquadId, bool)> {
        let pose = obs.m85.guns.iter().find(|g| g.squad == sq.id)?;
        if pose.setup < 0.95
            || sq.retreating
            || sq.hp_ratio < 0.7
            || (sq.in_combat && !self.holds.contains_key(&sq.id))
            || !self.ready(Rule::GunAmbush, sq.id, obs.tick, 15)
        {
            return None;
        }
        let here = (sq.x, sq.z);
        let reach = obs.m68b.kit(sq.id).map_or(60.0, |k| k.range).max(40.0);
        let covers = |e: &SeenEnemy| {
            wrap_angle(bearing(here, (e.x, e.z)) - pose.facing).abs() <= pose.half_arc
        };
        let tank = obs
            .m68b
            .enemies
            .iter()
            .filter(|e| e.role.is_vehicle() && !e.retreating && covers(e))
            .filter(|e| dist(here, (e.x, e.z)) <= reach + 14.0)
            .min_by(|a, b| {
                dist_sq(sq.x, sq.z, a.x, a.z)
                    .total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
                    .then(a.squad_id.cmp(&b.squad_id))
            })?;
        let away = dist(here, (tank.x, tank.z));
        // The second gun is still being laid.
        let mate = obs.own_squads.iter().any(|o| {
            o.id != sq.id
                && o.role == SquadRole::AtGun
                && !o.retreating
                && dist((o.x, o.z), (tank.x, tank.z)) <= reach + 10.0
                && obs
                    .m85
                    .guns
                    .iter()
                    .any(|g| g.squad == o.id && g.setup < 0.95)
        });
        let deep = reach * if mate { 0.5 } else { 0.66 };
        let coming = tank.speed > 0.8 && {
            let to_gun = bearing((tank.x, tank.z), here);
            wrap_angle(tank.heading - to_gun).abs() <= 1.05
        };
        // It is shooting at somebody: no waiting then.
        let mauls = obs.own_squads.iter().any(|o| {
            o.in_combat && !o.retreating && dist_sq(o.x, o.z, tank.x, tank.z) <= 38.0 * 38.0
        });
        if mauls || tank.hp_ratio <= 0.35 {
            return None;
        }
        if coming && away > deep {
            return Some((tank.squad_id, false));
        }
        self.waits_for_volley(obs, sq, tank, coming)
            .then_some((tank.squad_id, true))
    }

    /// The squad a hidden machine gun lets come nearer.
    fn lets_men_come(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> Option<SquadId> {
        let hidden = obs
            .m85
            .m86
            .postures
            .iter()
            .any(|p| p.squad == sq.id && p.hidden);
        if !hidden
            || sq.in_combat
            || sq.retreating
            || !self.holds.contains_key(&sq.id) && !self.ready(Rule::Camo, sq.id, obs.tick, 15)
        {
            return None;
        }
        let pose = obs.m85.guns.iter().find(|g| g.squad == sq.id)?;
        let here = (sq.x, sq.z);
        let mut men: Vec<(f32, SquadId)> = obs
            .m68b
            .enemies
            .iter()
            .filter(|e| e.role.is_infantry() && !e.retreating)
            .filter(|e| wrap_angle(bearing(here, (e.x, e.z)) - pose.facing).abs() <= pose.half_arc)
            .map(|e| (dist(here, (e.x, e.z)), e.squad_id))
            .filter(|m| m.0 <= 48.0)
            .collect();
        men.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let first = men.first()?;
        let fight = obs
            .own_squads
            .iter()
            .any(|o| o.in_combat && dist_sq(o.x, o.z, sq.x, sq.z) <= 35.0 * 35.0);
        let sprung = first.0 <= 22.0 || men.iter().filter(|m| m.0 <= 30.0).count() >= 2;
        (!sprung && !fight).then_some(first.1)
    }

    // ------------------------------------------------------------------ vehicles

    /// A T-34 that will not live rams the tank the guns behind it shoot at. A healthy one does
    /// not: the ram costs it its gun and its tracks.
    fn ram(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let rams: Vec<(Card, ObservedSquad)> = self
            .cards(obs, &[A::Ram])
            .map(|(c, s)| (c.clone(), s.clone()))
            .collect();
        for (c, sq) in rams {
            if sq.retreating || !self.ready(Rule::Ram, sq.id, obs.tick, 10) {
                continue;
            }
            let here = (sq.x, sq.z);
            let target = obs
                .m68b
                .enemies
                .iter()
                .filter(|e| {
                    matches!(
                        e.role,
                        SquadRole::LightTank | SquadRole::TankDestroyer | SquadRole::AssaultGun
                    ) && !e.retreating
                })
                .filter(|e| (6.0..=c.reach.min(34.0)).contains(&dist(here, (e.x, e.z))))
                .filter(|e| {
                    let guns = obs
                        .own_squads
                        .iter()
                        .filter(|o| {
                            o.id != sq.id
                                && !o.retreating
                                && obs.m66.anti_tank.contains(&o.id)
                                && dist((o.x, o.z), (e.x, e.z)) <= 50.0
                        })
                        .count();
                    match guns {
                        0 => false,
                        1 => sq.hp_ratio < 0.35,
                        _ => sq.hp_ratio < 0.5,
                    }
                })
                .min_by_key(|e| (e.role != SquadRole::TankDestroyer, e.squad_id));
            if let Some(e) = target {
                d.handled.retain(|h| *h != sq.id);
                d.order(sq.id, press(&c, (e.x, e.z), Some(e.squad_id), None));
                self.rams.insert(sq.id, (obs.tick, e.squad_id));
                self.note(Rule::Ram, sq.id, obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ mortars

    /// The guns that hold a friend down: where each stands, and he. The worst first.
    fn pinning(obs: &PlayerObservation) -> Vec<(At, At)> {
        let mut out: Vec<(At, At, f32)> = Vec::new();
        for sq in obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && s.suppression >= 0.35 && s.role.is_infantry())
        {
            let gun = seen_within(obs, 4)
                .filter(|e| e.role == SquadRole::MachineGun || e.garrisoned)
                .filter(|e| dist_sq(e.x, e.z, sq.x, sq.z) <= 45.0 * 45.0)
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, sq.x, sq.z)
                        .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                        .then(a.squad_id.cmp(&b.squad_id))
                });
            if let Some(e) = gun
                && !out.iter().any(|o| o.0 == (e.x, e.z))
            {
                out.push(((e.x, e.z), (sq.x, sq.z), sq.suppression));
            }
        }
        out.sort_by(|a, b| b.2.total_cmp(&a.2));
        out.into_iter().map(|o| (o.0, o.1)).collect()
    }

    /// Guns with nothing in the air: another shell would cost them the rest of a barrage.
    pub(crate) fn launchers(&self, obs: &PlayerObservation, kinds: &[A], d: &Desk) -> Vec<Card> {
        obs.m85
            .m86
            .hand
            .iter()
            .filter(|c| kinds.contains(&c.kind))
            .filter(|c| matches!(c.aim, Aim::GroundPoint | Aim::BuildingOrGround))
            .filter(|c| c.munitions <= 0.0 || c.munitions + 30.0 <= d.munitions)
            .filter(|c| own(obs, c.squad).is_some_and(|s| s.idle && d.free(s)))
            .cloned()
            .collect()
    }

    /// The same for a card that a gun on the move may play too: it stops for it.
    pub(crate) fn at_hand(&self, obs: &PlayerObservation, kinds: &[A], d: &Desk) -> Vec<Card> {
        (obs.m85.m86.hand.iter())
            .filter(|c| kinds.contains(&c.kind))
            .filter(|c| matches!(c.aim, Aim::GroundPoint | Aim::BuildingOrGround))
            .filter(|c| own(obs, c.squad).is_some_and(|s| d.free(s) && Self::could_stop(obs, s)))
            .cloned()
            .collect()
    }

    /// A gun that stands or walks, and is not at a barrage.
    fn could_stop(obs: &PlayerObservation, s: &ObservedSquad) -> bool {
        !s.retreating && !s.garrisoned && !obs.m85.m86.craft.barraging.contains(&s.id)
    }

    pub(crate) fn reaches(obs: &PlayerObservation, c: &Card, at: (f32, f32)) -> bool {
        own(obs, c.squad).is_some_and(|s| {
            let away = dist((s.x, s.z), at);
            away <= c.reach && away >= c.min
        })
    }

    /// Smoke on the machine gun that holds a squad down. The mortars' smoke is free.
    fn smoke_gun(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        for (gun, friend) in Self::pinning(obs) {
            let key = (gun.0 as i32 * 1000 + gun.1 as i32) as u32;
            if !self.ready(Rule::SmokeGun, key, obs.tick, 14) {
                continue;
            }
            let at = toward(gun, friend, 4.0);
            let mut cards = self.launchers(obs, &[A::BarrageSmoke], d);
            cards.retain(|c| Self::reaches(obs, c, at));
            if self.has(Rule::SmokeCancel) {
                // One that has its explosives ready first.
                cards.sort_by_key(|c| !Self::can_swap(obs, c, gun));
            }
            if let Some(c) = cards.first() {
                d.munitions -= c.munitions;
                d.order(c.squad, press(c, at, None, None));
                self.note(Rule::SmokeGun, key, obs.tick);
                self.plan_swap(obs, c, gun);
            }
        }
    }

    /// The flag moves and nobody is to be seen: he is in the circle, all of him, for the next
    /// ten seconds. No other target in the fog is that sure.
    fn shell_circles(&mut self, obs: &PlayerObservation, m85: &mut AiM85, d: &mut Desk) {
        let circles: Vec<(u32, (f32, f32))> = obs
            .points
            .iter()
            .filter(|p| {
                self.circles
                    .get(&p.id)
                    .is_some_and(|t| obs.tick.saturating_sub(*t) >= SEC / 2)
            })
            .map(|p| (p.id, (p.x, p.z)))
            .collect();
        for (id, at) in circles {
            if !self.ready(Rule::CircleShell, 20_000 + id, obs.tick, 15)
                || friend_near(obs, at, 16.0)
            {
                continue;
            }
            let battery = obs.m85.batteries.iter().find(|b| {
                let Some(s) = own(obs, b.squad) else {
                    return false;
                };
                let away = dist((s.x, s.z), at);
                d.free(s)
                    && away <= b.range
                    && away >= b.min.max(12.0)
                    && (b.munitions <= 0.0 || b.munitions + 60.0 <= d.munitions)
            });
            if let Some(b) = battery {
                d.munitions -= b.munitions;
                d.order(
                    b.squad,
                    SimCommand::Barrage {
                        squad_id: b.squad,
                        x: at.0,
                        z: at.1,
                    },
                );
                m85.note_shelled(obs.tick, at.0, at.1);
                self.note(Rule::CircleShell, 20_000 + id, obs.tick);
            }
        }
    }

    /// The Priest's creeping barrage, phosphorus, incendiary and delayed shells have a
    /// recharge of their own: they come while the main barrage waits for its.
    fn second_barrage(&mut self, obs: &PlayerObservation, m85: &mut AiM85, d: &mut Desk) {
        const KINDS: [A; 6] = [
            A::BarrageCreeping,
            A::BarrageHe,
            A::BarrageIncendiary,
            A::BarrageWhitePhosphorus,
            A::BarrageDelayedFuse,
            A::Airburst,
        ];
        // BUG-719: one in a hundred matches saw a second barrage. The gun that had just fired
        // was on its way to its next post before anything was worth the higher bars.
        let chain = self.has(Rule::ChainBarrage);
        let wait = if chain { 1.0 } else { 5.0 };
        let cards: Vec<Card> = self
            .cards(obs, &KINDS)
            .filter(|(c, s)| {
                d.free(s)
                    && (s.idle || chain && Self::could_stop(obs, s))
                    && c.aim.replaces_order()
                    && obs.m68b.kit(s.id).is_some_and(|k| k.barrage_cd > wait)
            })
            .map(|(c, _)| c.clone())
            .collect();
        for c in cards {
            let Some(sq) = own(obs, c.squad).filter(|s| d.free(s)) else {
                continue;
            };
            let spare = if chain { 20.0 } else { 40.0 };
            if c.munitions > 0.0 && c.munitions + spare > d.munitions {
                continue;
            }
            let reach = |x: f32, z: f32| {
                let away = dist((sq.x, sq.z), (x, z));
                away <= c.reach && away >= c.min.max(12.0)
            };
            let Some((x, z, worth)) = m85.shell_target(obs, &reach, 10.0, None) else {
                continue;
            };
            let bar = match c.munitions {
                m if m <= 0.0 => 1.0,
                m if m <= 25.0 => 1.4,
                _ => 1.9,
            };
            if worth < if chain { bar * 0.75 } else { bar } {
                continue;
            }
            if chain {
                self.count(Rule::ChainBarrage);
            }
            let (start, end) = if c.kind == A::BarrageCreeping {
                let here = (sq.x, sq.z);
                let far = dist(here, (x, z));
                (
                    toward(here, (x, z), far - 6.0),
                    Some(toward(here, (x, z), far + 18.0)),
                )
            } else {
                ((x, z), None)
            };
            d.munitions -= c.munitions;
            d.order(sq.id, press(&c, start, None, end));
            m85.note_shelled(obs.tick, x, z);
            self.note(Rule::SecondBarrage, sq.id, obs.tick);
        }
    }

    /// An emplacement is blinded with smoke, then guns, howitzers and flamethrowers work on
    /// it.
    fn breach(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let nests = self.known_nests(obs);
        let nests: Vec<&SeenWork> = nests.iter().collect();
        for w in &nests {
            let at = (w.x, w.z);
            let friends: f32 = obs
                .own_squads
                .iter()
                .filter(|s| !s.retreating && dist((s.x, s.z), at) <= 65.0)
                .map(strength)
                .sum();
            // Smoke only for those who are about to go in.
            let key = 30_000 + w.id;
            if friends >= 2.0 && self.ready(Rule::Breach, key, obs.tick, 22) {
                let smoke = self
                    .launchers(obs, &[A::BarrageSmoke], d)
                    .into_iter()
                    .find(|c| Self::reaches(obs, c, at));
                if let Some(c) = smoke {
                    d.munitions -= c.munitions;
                    d.order(c.squad, press(&c, at, None, None));
                    self.note(Rule::Breach, key, obs.tick);
                    self.smoked.insert(w.id, obs.tick);
                }
            }
            if self.has(Rule::SmokeAssault) {
                self.storm_nest(obs, w, friends, d);
            }
            for b in &obs.m85.batteries {
                let Some(s) = own(obs, b.squad) else {
                    continue;
                };
                let away = dist((s.x, s.z), at);
                if d.free(s)
                    && away <= b.range
                    && away >= b.min.max(12.0)
                    && (b.munitions <= 0.0 || b.munitions + 60.0 <= d.munitions)
                    && !friend_near(obs, at, 15.0)
                {
                    d.munitions -= b.munitions;
                    d.order(
                        b.squad,
                        SimCommand::Barrage {
                            squad_id: b.squad,
                            x: at.0,
                            z: at.1,
                        },
                    );
                    self.note(Rule::Breach, b.squad, obs.tick);
                }
            }
            // While it is blind: flamethrowers go in.
            let blind = self
                .smoked
                .get(&w.id)
                .is_some_and(|t| (4 * SEC..14 * SEC).contains(&obs.tick.saturating_sub(*t)));
            if blind {
                for id in &obs.m85.flamers {
                    let Some(s) = own(obs, *id).filter(|s| d.free(s) && s.hp_ratio > 0.6) else {
                        continue;
                    };
                    let away = dist((s.x, s.z), at);
                    let on_its_way = 60_000 + s.id;
                    if away <= FLAME_REACH_M {
                        if self.ready(Rule::Breach, s.id, obs.tick, 6) {
                            self.shoot_at(obs, Rule::Breach, s.id, at, 9, d);
                        }
                    } else if away <= 45.0 {
                        // In time to shoot before the smoke is gone, at a walk of 3 m/s.
                        let smoke = self.smoked.get(&w.id).copied().unwrap_or(0);
                        let left = (smoke + 14 * SEC).saturating_sub(obs.tick) as f32 / SEC as f32;
                        if (away - FLAME_REACH_M + 2.0) / 3.0 > left {
                            continue;
                        }
                        if self.ready(Rule::Breach, on_its_way, obs.tick, 6) {
                            let (x, z) = toward((s.x, s.z), at, away - FLAME_REACH_M + 2.0);
                            d.order(
                                s.id,
                                SimCommand::Move {
                                    squad_id: s.id,
                                    x,
                                    z,
                                    facing: None,
                                },
                            );
                            self.note(Rule::Breach, on_its_way, obs.tick);
                        } else {
                            d.take(s.id);
                        }
                    }
                }
            }
        }
        self.smoked
            .retain(|_, t| obs.tick.saturating_sub(*t) < 30 * SEC);
        self.shoot_works(obs, Rule::Breach, &nests, 10, d);
    }

    /// Flares over the spot where enemies were seen last, for artillery that is ready and has
    /// nothing to shoot at.
    fn flares(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if !self.ready(Rule::Flares, 0, obs.tick, 40) || d.munitions < 90.0 {
            return;
        }
        let guns: Vec<&ObservedSquad> = obs
            .m85
            .batteries
            .iter()
            .filter_map(|b| own(obs, b.squad))
            .filter(|s| d.free(s))
            .collect();
        if guns.is_empty() {
            return;
        }
        let lost: Vec<&ObservedEnemy> = obs
            .enemies
            .iter()
            .filter(|e| (3 * SEC..25 * SEC).contains(&e.ticks_since_seen))
            .collect();
        let spot =
            lost.iter()
                .map(|e| {
                    let n: f32 = lost
                        .iter()
                        .filter(|o| dist_sq(o.x, o.z, e.x, e.z) <= 18.0 * 18.0)
                        .map(|o| foe_strength(o))
                        .sum();
                    (n, (e.x, e.z))
                })
                .filter(|s| s.0 >= 1.8)
                .filter(|s| {
                    obs.m85.batteries.iter().any(|b| {
                        own(obs, b.squad).is_some_and(|g| dist((g.x, g.z), s.1) <= b.range)
                    })
                })
                .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.0.total_cmp(&a.1.0)));
        let Some((_, at)) = spot else {
            return;
        };
        let card = self
            .launchers(obs, &[A::BarrageFlare], d)
            .into_iter()
            .find(|c| Self::reaches(obs, c, at));
        if let Some(c) = card {
            d.munitions -= c.munitions;
            d.order(c.squad, press(&c, at, None, None));
            self.note(Rule::Flares, 0, obs.tick);
        }
    }

    // ------------------------------------------------------------------ buttons

    /// The buttons that make a squad in a fight a better one.
    fn buttons(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        for c in d.cmds.iter() {
            if let SimCommand::PopVehicleSmoke { squad_id } = c {
                self.done
                    .insert((Rule::FieldCare, 70_000 + squad_id), obs.tick);
            }
        }
        let hand: Vec<(Card, ObservedSquad)> = obs
            .m85
            .m86
            .hand
            .iter()
            .filter_map(|c| own(obs, c.squad).map(|s| (c.clone(), s.clone())))
            .collect();
        for (c, sq) in hand {
            let rule = match c.kind {
                A::SpecialRoundsAntiInfantry | A::FireMode => Rule::SpecialRounds,
                A::SpecialRoundsAntiTank if c.aim == Aim::Instant => Rule::SpecialRounds,
                A::SpecialRoundsAntiTank | A::SpottingMarkTarget => Rule::MarkTarget,
                _ => Rule::FieldCare,
            };
            // Rounds are for munitions nobody misses: racks and grenades come first.
            let spare = if rule == Rule::SpecialRounds {
                80.0
            } else {
                25.0
            };
            // The shot that stops what a light gun hunts comes before a rack.
            let stops = c.kind == A::SpecialRoundsAntiTank
                && self.armor.is_hunting(sq.id)
                && c.munitions <= obs.resources.munitions;
            if !self.has(rule)
                || sq.retreating
                || retreats(d.cmds, sq.id)
                // A full reload in the middle of a fight silences the gun: ten a match cost
                // level 20 two points of the rubric.
                || c.stem.starts_with("force_reload")
                || c.munitions + spare > d.munitions && c.munitions > 0.0 && !stops
                || !self.ready(rule, sq.id, obs.tick, 6)
            {
                continue;
            }
            let here = (sq.x, sq.z);
            let near = |r: f32, vehicle: bool| {
                obs.m68b
                    .enemies
                    .iter()
                    .filter(|e| !e.retreating && e.role.is_vehicle() == vehicle)
                    .filter(|e| dist(here, (e.x, e.z)) <= r)
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, sq.x, sq.z)
                            .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                            .then(a.squad_id.cmp(&b.squad_id))
                    })
            };
            let men = |r: f32| {
                obs.m68b
                    .enemies
                    .iter()
                    .filter(|e| {
                        !e.retreating && e.role.is_infantry() && dist(here, (e.x, e.z)) <= r
                    })
                    .count()
            };
            let instant = matches!(c.aim, Aim::Instant);
            let gun = matches!(sq.role, SquadRole::MachineGun);
            let cmd = match c.kind {
                A::SpecialRoundsAntiInfantry | A::FireMode
                    if instant && sq.in_combat && gun && men(38.0) >= 2 =>
                {
                    Some(press(&c, here, None, None))
                }
                A::SpecialRoundsAntiInfantry
                    if c.aim == Aim::EnemyUnit && sq.in_combat && d.free(&sq) =>
                {
                    near(c.reach.min(35.0), false)
                        .filter(|e| e.models >= 3)
                        .map(|e| press(&c, (e.x, e.z), Some(e.squad_id), None))
                }
                A::SpecialRoundsAntiTank if instant => near(50.0, true)
                    .filter(|e| armoured(e.role) && sq.in_combat)
                    .map(|_| press(&c, here, None, None)),
                A::SpecialRoundsAntiTank | A::SpottingMarkTarget
                    if matches!(c.aim, Aim::EnemyVehicle | Aim::EnemyUnit) =>
                {
                    let guns = |e: &SeenEnemy| {
                        obs.own_squads
                            .iter()
                            .filter(|o| {
                                obs.m66.anti_tank.contains(&o.id)
                                    && dist((o.x, o.z), (e.x, e.z)) <= 55.0
                            })
                            .count()
                    };
                    // A light gun shoots the tracks of what it hunts, guns behind it or not.
                    let hunts = |e: &SeenEnemy| {
                        c.kind == A::SpecialRoundsAntiTank && self.armor.hunts(sq.id, e.squad_id)
                    };
                    near(c.reach, true)
                        .filter(|e| {
                            armoured(e.role)
                                && guns(e)
                                    >= if c.kind == A::SpottingMarkTarget {
                                        2
                                    } else {
                                        1
                                    }
                                || hunts(e)
                        })
                        .map(|e| press(&c, (e.x, e.z), Some(e.squad_id), None))
                }
                A::VehicleSmoke if instant && sq.in_combat && sq.hp_ratio < 0.5 => {
                    // Panzer Tactician's smoke is free and comes first: not two clouds in one.
                    let cloud = 70_000 + sq.id;
                    self.ready(rule, cloud, obs.tick, 15)
                        .then(|| press(&c, here, None, None))
                }
                A::VehicleSelfRepair if instant && !sq.in_combat && sq.hp_ratio < 0.8 => {
                    Some(press(&c, here, None, None))
                }
                A::SpeedBurst
                    if instant && sq.role.is_vehicle() && sq.in_combat && sq.hp_ratio < 0.5 =>
                {
                    Some(press(&c, here, None, None))
                }
                A::OfficerAura | A::Propaganda
                    if instant
                        && obs
                            .own_squads
                            .iter()
                            .filter(|o| {
                                o.in_combat
                                    && !o.retreating
                                    && dist_sq(o.x, o.z, sq.x, sq.z) <= 25.0 * 25.0
                            })
                            .count()
                            >= 2 =>
                {
                    Some(press(&c, here, None, None))
                }
                A::Heal if !sq.in_combat && instant && sq.hp_ratio < 0.65 => {
                    Some(press(&c, here, None, None))
                }
                A::Heal if !sq.in_combat && c.aim == Aim::FriendlyUnit && d.free(&sq) => obs
                    .own_squads
                    .iter()
                    .filter(|o| {
                        !o.role.is_vehicle()
                            && !o.in_combat
                            && !o.retreating
                            && o.hp_ratio < 0.65
                            && dist_sq(o.x, o.z, sq.x, sq.z) <= 18.0 * 18.0
                            && dist((o.x, o.z), obs.hq) > 40.0
                    })
                    .min_by(|a, b| a.hp_ratio.total_cmp(&b.hp_ratio).then(a.id.cmp(&b.id)))
                    .map(|o| press(&c, (o.x, o.z), Some(o.id), None)),
                _ => None,
            };
            if let Some(cmd) = cmd {
                d.munitions -= c.munitions;
                if c.aim.replaces_order() {
                    d.order(sq.id, cmd);
                } else {
                    d.cmds.push(cmd);
                }
                self.note(rule, sq.id, obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ small jobs

    /// A gun left behind that the enemy is nearer to than we are is shot to pieces.
    fn deny_weapons(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        for drop in &obs.abandoned_weapons {
            let at = (drop.x, drop.z);
            let key = 40_000 + drop.id;
            if !self.ready(Rule::DenyWeapon, key, obs.tick, 12) {
                continue;
            }
            let nearest = |ds: &mut dyn Iterator<Item = f32>| ds.fold(f32::MAX, f32::min);
            let theirs = nearest(
                &mut seen_within(obs, 4)
                    .filter(|e| !e.role.is_vehicle())
                    .map(|e| dist((e.x, e.z), at)),
            );
            let ours = nearest(
                &mut obs
                    .own_squads
                    .iter()
                    .filter(|s| fights_on_foot(s) && !s.retreating && s.suppression < 0.3)
                    .map(|s| dist((s.x, s.z), at)),
            );
            if theirs > 22.0 || ours < theirs + 4.0 {
                continue;
            }
            let shooter = obs
                .own_squads
                .iter()
                .filter(|s| {
                    // A squad in a fight has better things to shoot at.
                    d.free(s)
                        && s.idle
                        && !s.in_combat
                        && !s.ambulance
                        // A machine gun covers its arc: it is no tool for breaking a gun that
                        // nobody mans (PT-20: a .50 cal kept firing at a dropped MG42). Nor is
                        // an anti-tank gun, whose shells are for the tanks that come next.
                        && !matches!(
                            s.role,
                            SquadRole::MachineGun
                                | SquadRole::Mortar
                                | SquadRole::Sniper
                                | SquadRole::AtGun
                        )
                        && s.suppression < 0.3
                        && dist((s.x, s.z), at) <= obs.m68b.kit(s.id).map_or(30.0, |k| k.range)
                })
                .min_by(|a, b| {
                    let away = |s: &ObservedSquad| dist((s.x, s.z), at);
                    (!a.role.is_vehicle())
                        .cmp(&!b.role.is_vehicle())
                        .then(away(a).total_cmp(&away(b)))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| s.id);
            if let Some(id) = shooter {
                d.order(
                    id,
                    SimCommand::AttackAbandonedWeapon {
                        squad_id: id,
                        weapon_id: drop.id,
                    },
                );
                self.note(Rule::DenyWeapon, key, obs.tick);
            }
        }
    }

    /// One squad with a Panzerfaust or an anti-tank grenade stays by the sniper: scout cars
    /// and carriers hunt him.
    fn escort_sniper(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let hunters = self.tracks.values().any(|t| obs.tick < t.seen + 10 * SEC);
        if !hunters {
            return;
        }
        for s in obs.own_squads.iter().filter(|s| {
            s.role == SquadRole::Sniper && !s.retreating && dist((s.x, s.z), obs.hq) > 45.0
        }) {
            let at = (s.x, s.z);
            let guard = obs.own_squads.iter().any(|o| {
                o.can_snare && !o.retreating && dist_sq(o.x, o.z, s.x, s.z) <= 14.0 * 14.0
            });
            if guard {
                continue;
            }
            let pick = obs
                .own_squads
                .iter()
                .filter(|o| {
                    o.can_snare
                        && o.idle
                        && !o.in_combat
                        && d.free(o)
                        && o.hp_ratio > 0.6
                        && dist((o.x, o.z), at) <= 50.0
                        && !obs.m80.capturing.iter().any(|c| c.squad == o.id)
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, s.x, s.z)
                        .total_cmp(&dist_sq(b.x, b.z, s.x, s.z))
                        .then(a.id.cmp(&b.id))
                });
            if let Some(o) = pick {
                let ahead = toward(obs.hq, at, dist(obs.hq, at) + 6.0);
                d.order(
                    o.id,
                    SimCommand::Move {
                        squad_id: o.id,
                        x: ahead.0,
                        z: ahead.1,
                        facing: None,
                    },
                );
                self.note(Rule::SniperEscort, o.id, obs.tick);
            }
        }
    }

    /// Wire across the way the enemy comes to a victory point we hold.
    fn wire(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        // An early roll of wire costs the engineers more ground than it holds.
        if obs.tick < 360 * SEC || !self.ready(Rule::Wire, 0, obs.tick, 60) {
            return;
        }
        let foe_base = obs
            .m71
            .seats
            .iter()
            .filter(|s| s.team != obs.team)
            .map(|s| (s.x, s.z));
        let bases: Vec<(f32, f32)> = foe_base.collect();
        let mut points: Vec<_> = obs
            .points
            .iter()
            .filter(|p| p.kind == PointKind::Victory && p.owner_team == Some(obs.team))
            .filter(|p| !enemy_near(obs, (p.x, p.z), 45.0, 10))
            .collect();
        points.sort_by_key(|p| p.id);
        for p in points {
            let at = (p.x, p.z);
            let Some(base) = bases
                .iter()
                .min_by(|a, b| dist(**a, at).total_cmp(&dist(**b, at)))
            else {
                return;
            };
            let ahead = toward(at, *base, 13.0);
            let laid = obs
                .m60
                .team_wire
                .iter()
                .any(|w| dist_sq(w.0, w.1, ahead.0, ahead.1) <= 7.0 * 7.0)
                || obs
                    .defense_sites
                    .iter()
                    .any(|w| dist_sq(w.x, w.z, ahead.0, ahead.1) <= 7.0 * 7.0);
            if laid || !self.ready(Rule::Wire, 50_000 + p.id, obs.tick, 60) {
                continue;
            }
            let builder = obs
                .own_squads
                .iter()
                .filter(|s| {
                    obs.m60.wire_builders.contains(&s.id)
                        && s.role == SquadRole::Pioneer
                        && s.idle
                        && d.free(s)
                        && !s.in_combat
                        && dist((s.x, s.z), at) <= 45.0
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, at.0, at.1)
                        .total_cmp(&dist_sq(b.x, b.z, at.0, at.1))
                        .then(a.id.cmp(&b.id))
                });
            if let Some(s) = builder {
                let (ax, az) = (base.0 - at.0, base.1 - at.1);
                d.order(
                    s.id,
                    SimCommand::BuildFieldDefense {
                        squad_id: s.id,
                        kind: FieldDefenseKind::BarbedWire,
                        x: ahead.0,
                        z: ahead.1,
                        yaw: ax.patan2(-az),
                    },
                );
                self.note(Rule::Wire, 50_000 + p.id, obs.tick);
                self.note(Rule::Wire, 0, obs.tick);
                return;
            }
        }
    }
}
