//! How the AI plays what only the Oberkommando West has: headquarters on trucks that go out to
//! the front, a Kubelwagen that finds hidden infantry, and an anti-tank gun that can run home,
//! sit in a house and hide under a net. Rules of [`crate::ai_ladder`]; where trucks go is
//! measured from 1,397 Oberkommando West players in replays.

use poz2_map::portable_math::PortableMath;
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near, press_stem, toward};
use crate::ai_snares_and_mines::retreats;
use crate::ai_capture_discipline::{fights_on_foot, own};
use crate::ai_meta::Size;
use crate::ai_observed_enemies::RetreatPointKind;
use crate::combat::captured_weapons::is_raketenwerfer;
use crate::okw_scouting::{KUBELWAGEN_DETECTION_VET, MinimapContact, RAK_NET_STEM};
use crate::{
    BuildingKind, Faction, NavAgent, ObservedSquad, PlayerId, PlayerObservation, SimCommand,
    SimWorld, SquadId, SquadRole, building_obstacle_radius, dist_sq,
    placement_is_clear, wrap_angle,
};

type At = (f32, f32);

/// The headquarters whose trucks go out into the field.
const TRUCKS: [BuildingKind; 2] = [BuildingKind::SupportDepot, BuildingKind::MotorPool];

// ---------------------------------------------------------------------------- the view

/// What an Oberkommando West player reads off the screen and nobody else has.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OkwView {
    /// Enemy infantry on the minimaps of the team, each with whose minimap it is on.
    pub dots: Vec<MinimapContact>,
    /// Ground a truck can set up on now, while there is money for one.
    pub truck_ground: Vec<(f32, f32)>,
    /// The player's Kubelwagens.
    pub cars: Vec<ScoutCar>,
    /// The Raketenwerfers that have a net, and whether it is on.
    pub nets: Vec<(SquadId, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScoutCar {
    pub squad: SquadId,
    /// It has the rank for Detection Mode.
    pub able: bool,
    /// Detection Mode is on.
    pub looks: bool,
}

/// How far (m) from the headquarters a truck is sent at most, and how close the spots are that
/// are looked at.
const TRUCK_FAR_M: f32 = 150.0;
const TRUCK_GRID_M: f32 = 10.0;

impl SimWorld {
    pub(crate) fn okw_view(&self, player: PlayerId) -> OkwView {
        let Some(me) = self.players.get(player as usize) else {
            return OkwView::default();
        };
        let mut view = OkwView {
            dots: self
                .players
                .iter()
                .filter(|p| p.team == me.team && p.faction == Faction::Okw)
                .flat_map(|p| self.minimap_contacts(p.id))
                .collect(),
            ..OkwView::default()
        };
        for s in self.squads.values() {
            if s.owner != player || s.models == 0 {
                continue;
            }
            if s.is_kubelwagen() {
                view.cars.push(ScoutCar {
                    squad: s.id,
                    able: s.vet_level >= KUBELWAGEN_DETECTION_VET,
                    looks: self.detects(s),
                });
            } else if is_raketenwerfer(s) && s.vet_level >= 1 {
                view.nets.push((s.id, self.rak_net_on(s)));
            }
        }
        if me.faction == Faction::Okw {
            view.truck_ground = self.truck_ground(player);
        }
        view
    }

    /// Supplied ground of the own team where a truck can drive to and set up, while the player
    /// can pay for one that is not out yet.
    fn truck_ground(&self, player: PlayerId) -> Vec<(f32, f32)> {
        let me = &self.players[player as usize];
        let pays = |kind: BuildingKind| {
            let (mp, fuel) =
                crate::construction::okw_supply_trucks::base_building_price(Faction::Okw, kind);
            me.resources.manpower >= mp && me.resources.fuel >= fuel
        };
        // One truck at a time.
        if self.sws_dispatches().iter().any(|d| d.owner == player) {
            return Vec::new();
        }
        let kind = TRUCKS.into_iter().find(|k| {
            pays(*k)
                && !self.has_structure_placed(player, *k)
        });
        let Some(kind) = kind else {
            return Vec::new();
        };
        let half = (self.playable_width * 0.5, self.playable_height * 0.5);
        let radius = building_obstacle_radius(kind);
        let blocked = self.placement_obstacles();
        let steps = (TRUCK_FAR_M / TRUCK_GRID_M) as i32;
        let mut out = Vec::new();
        for i in -steps..=steps {
            for k in -steps..=steps {
                let (dx, dz) = (i as f32 * TRUCK_GRID_M, k as f32 * TRUCK_GRID_M);
                if dx * dx + dz * dz > TRUCK_FAR_M * TRUCK_FAR_M {
                    continue;
                }
                let (x, z) = (me.hq_x + dx, me.hq_z + dz);
                if placement_is_clear(x, z, radius, half, &blocked)
                    && self.point_in_team_supply(me.team, x, z)
                    && !self.nav.is_blocked_world_for(x, z, NavAgent::LightTracked)
                    && self.build_site_ground_clear(x, z, kind)
                    && !self.build_site_obstructed(x, z, kind)
                {
                    out.push((x, z));
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------- the memory

/// What the rules of this module remember between two thinks.
#[derive(Debug, Clone, Default)]
pub(crate) struct AiOkw {
    /// Dots on the minimap that stay where they are: place, since when, seen last.
    still: Vec<Dot>,
}

/// One dot. They carry no names: one that is near where another was is taken for the same.
#[derive(Debug, Clone, Copy)]
struct Dot {
    at: At,
    since: u64,
    seen: u64,
}

/// A dot that moved less than this (m) between two thinks stands.
const DOT_STANDS_M: f32 = 2.5;
/// It has stood long enough to be shelled after so many seconds.
const DOT_SETTLED_SECS: u64 = 3;
/// From this level on the AI tells its team mates what its Kubelwagen sees, and hears them.
/// The game shows the dots only to the owner; players tell each other over voice chat.
pub(crate) const SHARES_DOTS_LEVEL: u8 = 15;

impl AiM86 {
    /// Look at the minimap at the start of a think.
    pub(crate) fn watch_dots(&mut self, obs: &PlayerObservation) {
        if !self.has(Rule::MapContacts) {
            return;
        }
        let tick = obs.tick;
        let was = std::mem::take(&mut self.okw.still);
        let shared = self.level >= SHARES_DOTS_LEVEL;
        for d in &obs.m85.m86.okw.dots {
            let at = (d.x, d.z);
            // One in plain sight is an enemy like any other, and two cars show a man twice.
            let known =
                obs.enemies.iter().any(|e| {
                    e.ticks_since_seen <= SEC && dist_sq(e.x, e.z, at.0, at.1) <= 3.0 * 3.0
                }) || self.okw.still.iter().any(|o| dist(o.at, at) < 0.1);
            if (d.owner != obs.player_id && !shared) || known {
                continue;
            }
            let since = was
                .iter()
                .filter(|o| dist(o.at, at) <= DOT_STANDS_M)
                .map(|o| o.since)
                .min()
                .unwrap_or(tick);
            self.okw.still.push(Dot {
                at,
                since,
                seen: tick,
            });
        }
        // A dot that is gone from the map was there a moment ago.
        for o in was {
            if tick.saturating_sub(o.seen) <= 2 * SEC
                && !self.okw.still.iter().any(|n| dist(n.at, o.at) <= 8.0)
            {
                self.okw.still.push(o);
            }
        }
    }

    /// Where infantry nobody sees has settled down: worth a shell.
    pub(crate) fn settled_dots(&self) -> Vec<At> {
        self.okw
            .still
            .iter()
            .filter(|d| d.seen.saturating_sub(d.since) >= DOT_SETTLED_SECS * SEC)
            .map(|d| d.at)
            .collect()
    }

    /// A single dot close to the front that the squads there do not see is a sniper, a squad in
    /// ambush or somebody on his way round: the nearest squads go and look.
    fn hunt_dots(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let dots: Vec<At> = self.okw.still.iter().map(|o| o.at).collect();
        for (n, &at) in dots.iter().enumerate() {
            let key = 30_000 + ((at.0 / 12.0) as i32 * 97 + (at.1 / 12.0) as i32) as u32 % 9_000;
            let alone = dots
                .iter()
                .enumerate()
                .all(|(m, o)| m == n || dist(*o, at) > 16.0)
                && !enemy_near(obs, at, 25.0, 3);
            if !alone || !self.ready(Rule::MapContacts, key, obs.tick, 12) {
                continue;
            }
            let mut squads: Vec<(f32, &ObservedSquad)> = obs
                .own_squads
                .iter()
                .filter(|s| {
                    matches!(s.role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
                        && s.idle
                        && !s.garrisoned
                        && !s.in_combat
                        && s.hp_ratio > 0.65
                        && d.free(s)
                })
                .map(|s| (dist((s.x, s.z), at), s))
                .filter(|s| s.0 <= 45.0)
                .collect();
            squads.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
            // Two go, not one into the arms of a squad in cover.
            if squads.len() < 2 {
                continue;
            }
            for (_, s) in squads.iter().take(2) {
                d.order(
                    s.id,
                    SimCommand::AttackMove {
                        squad_id: s.id,
                        x: at.0,
                        z: at.1,
                    },
                );
            }
            self.note(Rule::MapContacts, key, obs.tick);
        }
    }

    /// The tactics of this module, before the barrages, the pushes and idle squads.
    pub(crate) fn okw_tactics(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if self.has(Rule::KubelScout) {
            self.scout_cars(obs, d);
        }
        if self.has(Rule::MapContacts) {
            self.hunt_dots(obs, d);
        }
    }
}

// ---------------------------------------------------------------------------- the trucks

/// How far from the own headquarters (m) replays have the later trucks, by game size: the
/// medians of two against two, three against three and four against four. (One against one hardly
/// occurs in them; it is played like two against two.)
///
/// The Battlegroup headquarters with the medics stays in the base. Players have it 87 and 110 m
/// out in the big games and pay 250 manpower for a retreat point there; the AI, whose wounded
/// then ran home to nobody or walked back out to the truck, won 18% of its matches four against
/// four that way, 16% with the truck 60 m out, and 34% with it in the base.
fn truck_reach(kind: BuildingKind, size: Size) -> Option<f32> {
    let by_size: [f32; 4] = match kind {
        BuildingKind::SupportDepot => [59.0, 59.0, 91.0, 100.0],
        BuildingKind::MotorPool => [63.0, 63.0, 98.0, 109.0],
        _ => return None,
    };
    Some(by_size[size as usize])
}

/// Nine in ten trucks stand on the own side of this share of the way to the enemy.
const TRUCK_SHARE: f32 = 0.36;
/// Not this near (m) to an enemy seen in the last half minute, a dot on the minimap, or a
/// point the enemy holds.
const TRUCK_FOE_M: f32 = 60.0;
const TRUCK_FRONT_M: f32 = 45.0;
/// Out here (m) it is a field headquarters and no longer part of the base.
const FIELD_HQ_M: f32 = 34.0;
impl AiM86 {
    /// Where the truck for `kind` sets up, or `None`: in the base, like everybody's buildings.
    pub(crate) fn truck_site(
        &self,
        obs: &PlayerObservation,
        kind: BuildingKind,
        avoid: &[At],
    ) -> Option<At> {
        if !self.has(Rule::ForwardTrucks) || obs.faction != Some(Faction::Okw) {
            return None;
        }
        let reach = truck_reach(kind, Size::of(&obs.m85.m86.roster))?;
        let foe = obs
            .m68b
            .retreat_points
            .iter()
            .filter(|p| p.kind == RetreatPointKind::Hq)
            .map(|p| (p.x, p.z))
            .min_by(|a, b| dist(obs.hq, *a).total_cmp(&dist(obs.hq, *b)))?;
        let safe = |at: At| {
            dist(obs.hq, at) <= TRUCK_SHARE * (dist(obs.hq, at) + dist(foe, at))
                && !enemy_near(obs, at, TRUCK_FOE_M, 30)
                && !self.okw.still.iter().any(|o| dist(o.at, at) < TRUCK_FOE_M)
                && !obs.points.iter().any(|p| {
                    p.owner_team.is_some_and(|t| t != obs.team)
                        && dist((p.x, p.z), at) < TRUCK_FRONT_M
                })
                && !avoid.iter().any(|a| dist(*a, at) < 6.0)
        };
        // Near the men it is there for.
        let men: Vec<At> = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && dist((s.x, s.z), obs.hq) > FIELD_HQ_M)
            .map(|s| (s.x, s.z))
            .collect();
        let score = |at: At| {
            let far = (dist(obs.hq, at) - reach).abs();
            let men: f32 = men.iter().map(|m| dist(*m, at)).sum::<f32>() / men.len().max(1) as f32;
            far + 0.35 * men
        };
        obs.m85
            .m86
            .okw
            .truck_ground
            .iter()
            .copied()
            .filter(|at| dist(obs.hq, *at) > FIELD_HQ_M && safe(*at))
            .min_by(|a, b| score(*a).total_cmp(&score(*b)))
    }
}

// ---------------------------------------------------------------------------- the Kubelwagen

/// The car stands this far (m) behind the squad it looks ahead for: it sees 80 m.
const CAR_BEHIND_M: f32 = 26.0;
/// It moves on when its place is this far off (m); with Detection Mode on it is half as fast.
const CAR_STAYS_M: f32 = 18.0;
/// An enemy this near (m) and it backs away; tanks and tank guns count from further off.
const CAR_SCARED_M: f32 = 34.0;
const CAR_TANK_M: f32 = 48.0;

impl AiM86 {
    /// Whether `id` is a Kubelwagen that is to live until it has its rank.
    pub(crate) fn nurses_car(&self, obs: &PlayerObservation, id: SquadId) -> bool {
        self.has(Rule::KubelScout) && obs.m85.m86.okw.cars.iter().any(|c| c.squad == id)
    }

    /// Whether `id` is a Kubelwagen that scouts ([`Self::scout_cars`]).
    pub(crate) fn scouts(&self, obs: &PlayerObservation, id: SquadId) -> bool {
        self.has(Rule::KubelScout) && obs.m85.m86.okw.cars.iter().any(|c| c.squad == id && c.able)
    }

    /// From the first rank on the Kubelwagen is a scout and no longer a gun: it stands behind
    /// the squads in front and looks for what comes, hidden or not.
    fn scout_cars(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let mut taken: Vec<At> = Vec::new();
        for car in obs.m85.m86.okw.cars.iter().filter(|c| c.able) {
            let Some(sq) = own(obs, car.squad).filter(|s| d.free(s)) else {
                continue;
            };
            let here = (sq.x, sq.z);
            let toggle = SimCommand::ToggleVehicleDetection { squad_id: sq.id };
            let threat = obs
                .enemies
                .iter()
                .filter(|e| e.models > 0 && e.ticks_since_seen <= 3 * SEC)
                .filter(|e| {
                    let far = e.role.is_vehicle() || e.role == SquadRole::AtGun;
                    dist((e.x, e.z), here) <= if far { CAR_TANK_M } else { CAR_SCARED_M }
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, sq.x, sq.z)
                        .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                        .then(a.squad_id.cmp(&b.squad_id))
                });
            if threat.is_some() && dist(here, obs.hq) > FIELD_HQ_M {
                let (x, z) = toward(here, obs.hq, 24.0);
                d.order(
                    sq.id,
                    SimCommand::ReverseMove {
                        squad_id: sq.id,
                        x,
                        z,
                    },
                );
                if car.looks {
                    d.cmds.push(toggle);
                }
                self.note(Rule::KubelScout, sq.id, obs.tick);
                continue;
            }
            let Some(post) = self.car_post(obs, &taken) else {
                // Nobody is out there to stand behind.
                continue;
            };
            taken.push(post);
            d.take(sq.id);
            let off = dist(here, post);
            if off > CAR_STAYS_M {
                if car.looks && off > 2.0 * CAR_STAYS_M {
                    d.cmds.push(toggle);
                }
                if sq.idle || self.ready(Rule::KubelScout, sq.id, obs.tick, 6) {
                    d.cmds.push(SimCommand::Move {
                        squad_id: sq.id,
                        x: post.0,
                        z: post.1,
                        facing: None,
                    });
                    self.note(Rule::KubelScout, sq.id, obs.tick);
                }
            } else if !car.looks {
                d.cmds.push(toggle);
                self.count(Rule::KubelScout);
            }
        }
    }

    /// Behind the squad that stands nearest to the enemy, its own or a team mate's; the second
    /// car somewhere else.
    fn car_post(&self, obs: &PlayerObservation, taken: &[At]) -> Option<At> {
        let foe = obs
            .m68b
            .retreat_points
            .iter()
            .filter(|p| p.kind == RetreatPointKind::Hq)
            .map(|p| (p.x, p.z))
            .min_by(|a, b| dist(obs.hq, *a).total_cmp(&dist(obs.hq, *b)))?;
        let squads: Vec<At> = obs
            .own_squads
            .iter()
            .filter(|s| fights_on_foot(s) && !s.retreating && s.hp_ratio > 0.4)
            .filter(|s| s.role != SquadRole::Pioneer)
            .map(|s| (s.x, s.z))
            .filter(|s| dist(*s, obs.hq) > 45.0)
            .collect();
        // Where most of them are, not where one ran ahead.
        let company = |at: At| {
            squads
                .iter()
                .filter(|o| dist(**o, at) <= 35.0)
                .count()
                .min(3)
        };
        squads
            .iter()
            .map(|s| (company(*s), dist(*s, foe), toward(*s, obs.hq, CAR_BEHIND_M)))
            .filter(|s| taken.iter().all(|t| dist(*t, s.2) > 60.0))
            .max_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)))
            .map(|s| s.2)
    }
}

// ---------------------------------------------------------------------------- infantry guns

impl AiM86 {
    /// How far behind the point it covers the gun `sq` stands, and how far from every enemy
    /// seen lately (m), when it is artillery that cannot run home.
    ///
    /// Thirty metres behind, like a mortar, an infantry gun was in the reach of whoever took
    /// the point: three quarters of all the damage they took came from riflemen 20 to 38 m
    /// away, half of it with no friend near, and every second match cost one.
    pub(crate) fn gun_depth(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<(f32, f32)> {
        let towed = obs.m85.guns.iter().any(|g| g.squad == sq.id && !g.retreats);
        if !self.has(Rule::GunDepth) || !towed || sq.role != SquadRole::Mortar {
            return None;
        }
        let range = obs.m85.batteries.iter().find(|b| b.squad == sq.id)?.range;
        Some((
            (0.55 * range).clamp(30.0, 55.0),
            (0.7 * range).clamp(45.0, 65.0),
        ))
    }
}

// ---------------------------------------------------------------------------- the Raketenwerfer

/// It stands so much (m) nearer to the squads in front than a gun that cannot run.
const RAK_CLOSER_M: f32 = 13.0;
/// A house so near (m) to its post is the better post.
const RAK_HOUSE_M: f32 = 18.0;
/// A hidden gun does not take its net off to move less than this (m).
const RAK_SHIFT_M: f32 = 14.0;

impl AiM86 {
    /// Another order for the Raketenwerfer `sq` than `cmd`, the post of any tank gun: right
    /// behind the squads in front, in a house when one stands there. `Some(None)`: it stays.
    pub(crate) fn rak_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        cmd: &SimCommand,
    ) -> Option<Option<SimCommand>> {
        let runs = obs.m85.guns.iter().any(|g| g.squad == sq.id && g.retreats);
        let SimCommand::Move {
            x,
            z,
            facing: Some(face),
            ..
        } = *cmd
        else {
            return None;
        };
        if !self.has(Rule::RakRaids) || !runs || sq.role != SquadRole::AtGun {
            return None;
        }
        let closer = (x + face.psin() * RAK_CLOSER_M, z + face.pcos() * RAK_CLOSER_M);
        // Not ahead of everybody, and not into the arms of riflemen.
        let screened = obs.own_squads.iter().any(|s| {
            s.id != sq.id
                && !s.retreating
                && fights_on_foot(s)
                && !s.role.is_team_weapon()
                && dist((s.x, s.z), closer) <= 24.0
        });
        let close = obs.enemies.iter().any(|e| {
            e.models > 0
                && e.ticks_since_seen <= 5 * SEC
                && !e.role.is_vehicle()
                && dist((e.x, e.z), closer) <= 30.0
        });
        let post = if screened && !close { closer } else { (x, z) };
        if sq.garrisoned {
            return (dist((sq.x, sq.z), post) <= 2.0 * RAK_HOUSE_M).then_some(None);
        }
        let house = obs
            .garrison_spots
            .iter()
            .filter(|g| !g.occupied && g.squad_slots > 0 && dist((g.x, g.z), post) <= RAK_HOUSE_M)
            .min_by(|a, b| {
                dist((a.x, a.z), post)
                    .total_cmp(&dist((b.x, b.z), post))
                    .then(a.building_id.cmp(&b.building_id))
            });
        if let Some(h) = house
            && dist((sq.x, sq.z), (h.x, h.z)) <= 60.0
            && dist((h.x, h.z), obs.hq) > 45.0
            && self.ready(Rule::RakRaids, sq.id, obs.tick, 20)
        {
            self.note(Rule::RakRaids, sq.id, obs.tick);
            return Some(Some(SimCommand::Garrison {
                squad_id: sq.id,
                building_id: h.building_id,
            }));
        }
        if post != closer {
            return None;
        }
        Some(Some(SimCommand::Move {
            squad_id: sq.id,
            x: post.0,
            z: post.1,
            facing: Some(face),
        }))
    }

    /// Whether the net may go over gun `sq` now. That of a Raketenwerfer pins it where it is:
    /// it goes on when the gun has taken its post, out in the field.
    pub(crate) fn may_hide(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
        let rak = obs.m85.m86.okw.nets.iter().any(|n| n.0 == sq.id);
        !rak || (sq.idle && !sq.garrisoned && dist((sq.x, sq.z), obs.hq) > 40.0)
    }

    /// The last word on Raketenwerfers under a net: it comes off before the gun goes anywhere,
    /// and stays on when it was only to be shifted a little.
    pub(crate) fn nets_off(&mut self, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
        for (id, _) in obs.m85.m86.okw.nets.iter().filter(|n| n.1) {
            let Some(sq) = own(obs, *id) else { continue };
            if sq.retreating || retreats(cmds, *id) {
                continue;
            }
            let here = (sq.x, sq.z);
            let hidden = (obs.m85.m86.postures)
                .iter()
                .any(|p| p.squad == *id && p.hidden);
            let foot = enemy_near(obs, here, 28.0, 2);
            if hidden && !foot {
                cmds.retain(|c| {
                    !matches!(crate::ai_snares_and_mines::inner(c),
                        SimCommand::Move { squad_id, x, z, facing }
                            if *squad_id == *id
                                && dist((*x, *z), here) < RAK_SHIFT_M
                                && facing.is_none_or(|f| self.covers(obs, *id, f)))
                });
            }
            let sent = cmds.iter().map(crate::ai_snares_and_mines::inner).any(|c| {
                c.squad_id() == Some(*id)
                    && c.replaces_squad_order()
                    && !matches!(c, SimCommand::Stop { .. } | SimCommand::AttackGround { .. })
            });
            if sent || !sq.idle {
                // First of all: the order after it finds the gun free to go.
                cmds.insert(0, press_stem(*id, RAK_NET_STEM, here));
            }
        }
    }

    /// Whether gun `id` looks toward `yaw` already.
    fn covers(&self, obs: &PlayerObservation, id: SquadId, yaw: f32) -> bool {
        obs.m85
            .guns
            .iter()
            .any(|g| g.squad == id && wrap_angle(yaw - g.facing).abs() <= g.half_arc * 0.7)
    }
}
