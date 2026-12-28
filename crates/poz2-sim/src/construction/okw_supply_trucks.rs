//! OKW supply trucks sent to a site to set up.
//!
//! *  **OKW sWS trucks.** The Oberkommando West raises no base building with engineers: it
//!    calls an `sws_halftrack_squad_mp` at its HQ (70 manpower, 15 fuel, 15 s) and turns it
//!    into the Battlegroup, Mechanized Regiment or Schwerer Panzer HQ
//!    ([`SimCommand::DeploySwsTruck`]). An OKW `BuildStructure` is a standing order for the
//!    same thing: the building's price is set aside, the player's idle truck takes the job, or
//!    one is called at the HQ and paid for like any other unit; it drives to the site (it can
//!    be shot and destroyed on the way) and unpacks there, setting up over the build time.
//! *  Retail caps the trucks at one, and calls none once all three headquarters stand.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::*;
use crate::protocol::BuildingKind;

/// The sWS truck unpacks once this close to its site (m).
pub const SWS_DEPLOY_REACH_M: f32 = 3.0;
/// A truck this close (m) to a site it cannot drive onto looks for another beside it.
const SWS_RESITE_M: f32 = 14.0;
/// How it gets about.
const SWS_AGENT: NavAgent = NavAgent::LightTracked;
/// A truck stopped short this often looks for another site ...
const SWS_STOPS: u8 = 2;
/// ... and, when there is none, waits so long.
const SWS_WAIT_TICKS: u64 = 40;

/// The truck's squad blueprint.
pub const SWS_TRUCK_SBPS: &str = "sws_halftrack_squad_mp";
/// [`SwsDispatch::truck`] while the truck is still being made at the HQ.
pub const SWS_TRUCK_PENDING: SquadId = SquadId::MAX;
/// The headquarters an sWS truck turns into.
pub const SWS_HEADQUARTERS: [BuildingKind; 3] =
    [BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool];

/// What it takes to raise base building `kind` from nothing: its own price and, for a
/// headquarters of the Oberkommando West, the sWS truck that becomes it: `(manpower, fuel)`.
pub fn base_building_price(faction: Faction, kind: BuildingKind) -> (f32, f32) {
    let (mp, fuel) = building_cost_for_faction(faction, kind);
    if faction != Faction::Okw || !SWS_HEADQUARTERS.contains(&kind) {
        return (mp, fuel);
    }
    roster_unit(SWS_TRUCK_SBPS).map_or((mp, fuel), |t| (mp + t.manpower, fuel + t.fuel))
}

/// Whether engineers of `faction` put up its base buildings by hand. Wehrmacht Pioneers and
/// Soviet Combat Engineers do; the Oberkommando West sets up sWS trucks, and the US Forces
/// and the British order theirs at the headquarters.
pub fn engineers_build_base_structures(faction: Faction) -> bool {
    matches!(faction, Faction::Soviet | Faction::Wehrmacht)
}

/// Whether the Oberkommando West trains `role` only once one of its truck headquarters
/// ([`SWS_HEADQUARTERS`]) stands, any of the three: the MG34 crew
/// (`mg34_heavy_machine_gun_squad_mp`, `required_any_in_list`). It trains at the HQ, and used
/// to be there from the first second.
pub fn needs_truck_headquarters(faction: Faction, role: SquadRole) -> bool {
    faction == Faction::Okw && role == SquadRole::MachineGun
}

/// An sWS truck driving to unpack into an OKW headquarters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwsDispatch {
    /// The truck, or [`SWS_TRUCK_PENDING`] while the HQ still makes it.
    pub truck: SquadId,
    pub owner: PlayerId,
    pub kind: BuildingKind,
    pub x: f32,
    pub z: f32,
    /// The headquarters' price, paid at the order.
    pub paid: (f32, f32),
    /// How often it has stopped short of its site (M85, BUG-595) ...
    #[serde(default)]
    pub stops: u8,
    /// ... and the tick before which it is not sent on.
    #[serde(default)]
    pub waits_until: u64,
    /// The way the headquarters is to face ([`SimCommand::SendSwsTruck`]). `None`: as the truck
    /// comes in.
    #[serde(default)]
    pub yaw: Option<f32>,
}

/// A truck this near (rad) to the heading asked for sets up.
const SWS_TURNED_RAD: f32 = 0.06;

impl SimWorld {
    // ---- 3. OKW sWS trucks -------------------------------------------------------------

    /// Whether an sWS truck is on its way to set up `kind` for `player_id`.
    pub fn sws_dispatch_pending(&self, player_id: PlayerId, kind: BuildingKind) -> bool {
        self.m42
            .sws_dispatches
            .iter()
            .any(|d| d.owner == player_id && d.kind == kind)
    }

    /// sWS trucks on their way, for the HUD.
    pub fn sws_dispatches(&self) -> &[SwsDispatch] {
        &self.m42.sws_dispatches
    }

    /// `player_id`'s sWS truck with nothing to do, if there is one.
    fn idle_sws_truck(&self, player_id: PlayerId, waiting: &[SwsDispatch]) -> Option<SquadId> {
        let busy = |id: SquadId| {
            waiting.iter().chain(&self.m42.sws_dispatches).any(|d| d.truck == id)
        };
        self.squads
            .values()
            .find(|s| {
                s.owner == player_id
                    && s.is_sws_truck()
                    && s.models > 0
                    && !s.retreating
                    && s.boarded_in.is_none()
                    && !busy(s.id)
            })
            .map(|s| s.id)
    }

    /// Whether one of `player_id`'s truck headquarters stands.
    pub fn has_truck_headquarters(&self, player_id: PlayerId) -> bool {
        SWS_HEADQUARTERS
            .iter()
            .any(|&k| self.has_building(player_id, k))
    }

    /// Whether `player_id` may call another sWS truck: one at a time, and none once all
    /// three headquarters are up (or setting up).
    pub fn sws_truck_available(&self, player_id: PlayerId) -> bool {
        self.sws_trucks_in_hand(player_id) == 0
            && SWS_HEADQUARTERS
                .iter()
                .any(|&k| !self.has_structure_placed(player_id, k))
    }

    /// `player_id`'s trucks on the map and in the HQ's queue.
    fn sws_trucks_in_hand(&self, player_id: PlayerId) -> usize {
        let alive = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.is_sws_truck() && s.models > 0)
            .count();
        alive + self.sws_trucks_queued(player_id)
    }

    fn sws_trucks_queued(&self, player_id: PlayerId) -> usize {
        self.buildings
            .iter()
            .filter(|b| b.owner == player_id && b.hp > 0.0)
            .flat_map(|b| &b.production_queue)
            .filter(|i| i.retail_sbps.as_deref() == Some(SWS_TRUCK_SBPS))
            .count()
    }

    /// An OKW `BuildStructure`: set the headquarters' price aside and put the player's idle
    /// sWS truck on it, or call one at the HQ. Whether the order stands.
    pub(crate) fn dispatch_sws_truck(
        &mut self,
        player_id: PlayerId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    ) -> bool {
        self.plan_sws_dispatch(player_id, kind, x, z).is_some()
    }

    fn plan_sws_dispatch(
        &mut self,
        player_id: PlayerId,
        kind: BuildingKind,
        x: f32,
        z: f32,
    ) -> Option<()> {
        if self.has_structure_placed(player_id, kind)
            || self.sws_dispatch_pending(player_id, kind)
            || !self.building_unlocked(player_id, kind)
        {
            return None;
        }
        let team = self.players.get(player_id as usize)?.team;
        if !self.point_in_team_supply(team, x, z) {
            self.push_ticker(x, z, "MUST BE IN SUPPLIED TERRITORY", TickerKind::Bounce);
            return None;
        }
        // The truck must be able to drive onto the site to unpack there (Milestone 45: a
        // site on a prop or cliff cell left the truck parked short of it forever, holding
        // the paid-for building).
        if !self.can_place_building(x, z, kind) || self.nav.is_blocked_world_for(x, z, SWS_AGENT) {
            self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
            return None;
        }
        let (mp, fuel) = building_cost_for_faction(Faction::Okw, kind);
        let mut d = SwsDispatch {
            truck: SWS_TRUCK_PENDING,
            owner: player_id,
            kind,
            x,
            z,
            paid: (mp, fuel),
            stops: 0,
            waits_until: 0,
            yaw: None,
        };
        // Milestone 85 (BUG-595): it comes out before the headquarters and drives to a site it
        // can get to from there. It used to stand before the first building half-tracks are
        // bought in, whatever lay there: between two buildings and a wall on The Steppes, and
        // behind its base at the map's edge on Red Ball Express. In four of sixty matches a
        // truck stood there to the end.
        let hq = self
            .players
            .get(player_id as usize)
            .map(|p| (p.hq_x, p.hq_z))?;
        let out = self.m85_before_hq(player_id, hq, SWS_AGENT);
        let reach = self.nav.reach_from_for(out.0, out.1, SWS_AGENT);
        if !reach.contains(x, z) {
            let others: Vec<(f32, f32)> =
                self.m42.sws_dispatches.iter().map(|o| (o.x, o.z)).collect();
            let Some(site) = self.sws_site_near(&d, &others, &reach) else {
                self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
                return None;
            };
            (d.x, d.z) = site;
        }
        let idle = self.idle_sws_truck(player_id, &[]);
        // A truck in the queue that no other order waits for.
        let coming = self.sws_trucks_queued(player_id)
            > (self.m42.sws_dispatches.iter())
                .filter(|o| o.owner == player_id && o.truck == SWS_TRUCK_PENDING)
                .count();
        let call = idle.is_none() && !coming;
        if call && !self.sws_truck_available(player_id) {
            self.push_ticker(x, z, "sWS TRUCK STILL AT WORK", TickerKind::Bounce);
            return None;
        }
        let truck = roster_unit(SWS_TRUCK_SBPS)?;
        let price = self.roster_production_blueprint(player_id, truck);
        let (truck_mp, truck_fuel) = if call { (price.cost_mp, price.cost_fuel) } else { (0.0, 0.0) };
        if !self.afford_or_deny(player_id, mp + truck_mp, 0.0, fuel + truck_fuel, 0) {
            return None;
        }
        if call {
            self.queue_roster_unit(player_id, SWS_TRUCK_SBPS);
            if self.sws_trucks_queued(player_id) == 0 {
                // The HQ's queue is full.
                return None;
            }
        }
        {
            let r = &mut self.players[player_id as usize].resources;
            r.manpower -= mp;
            r.fuel -= fuel;
        }
        if let Some(id) = idle {
            d.truck = id;
            self.send_sws_truck(&d);
        }
        self.m42.sws_dispatches.push(d);
        let label = if idle.is_some() { "sWS TRUCK DISPATCHED" } else { "sWS TRUCK CALLED" };
        self.push_ticker(out.0, out.1, label, TickerKind::Xp);
        Some(())
    }

    /// [`SimCommand::SendSwsTruck`]: truck `squad_id` drives to `at` (`x, z, yaw`) and sets up
    /// there.
    ///
    /// The player's client used to send a plain move and give the set-up order itself once the
    /// truck stood on its site. It took the next bend of the way for the way's end, so three
    /// seconds into any drive round a corner it let the site go, and the truck parked there
    /// until it was told again from nearer by.
    pub(crate) fn send_sws_truck_to(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        kind: BuildingKind,
        at: (f32, f32, f32),
    ) {
        let (x, z, yaw) = at;
        let Some((team, from)) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.is_sws_truck() && s.models > 0 && !s.retreating)
            .map(|s| (s.team, (s.x, s.z)))
        else {
            return;
        };
        if !SWS_HEADQUARTERS.contains(&kind) || !yaw.is_finite() {
            return;
        }
        // A new site for a truck already sent: the old one is paid back first.
        self.call_off_sent_sws_truck(player_id, squad_id);
        if self.players[player_id as usize].faction != Faction::Okw
            || self.has_structure_placed(player_id, kind)
            || self.sws_dispatch_pending(player_id, kind)
            || !self.building_unlocked(player_id, kind)
        {
            return;
        }
        if !self.point_in_team_supply(team, x, z) {
            self.push_ticker(x, z, "MUST BE IN SUPPLIED TERRITORY", TickerKind::Bounce);
            return;
        }
        if !self.can_place_building(x, z, kind)
            || !self.nav.reach_from_for(from.0, from.1, SWS_AGENT).contains(x, z)
        {
            self.push_ticker(x, z, "CANNOT BUILD HERE", TickerKind::Bounce);
            return;
        }
        let paid = building_cost_for_faction(Faction::Okw, kind);
        if !self.afford_or_deny(player_id, paid.0, 0.0, paid.1, 0) {
            return;
        }
        // Whatever else it was sent for is off.
        self.release_sws_dispatch(squad_id);
        let r = &mut self.players[player_id as usize].resources;
        r.manpower -= paid.0;
        r.fuel -= paid.1;
        let d = SwsDispatch {
            truck: squad_id,
            owner: player_id,
            kind,
            x,
            z,
            paid,
            stops: 0,
            waits_until: 0,
            yaw: Some(yaw),
        };
        self.send_sws_truck(&d);
        self.m42.sws_dispatches.push(d);
        self.push_ticker(from.0, from.1, "sWS TRUCK DISPATCHED", TickerKind::Xp);
    }

    /// The player orders truck `squad_id` somewhere else: the headquarters it was sent to set
    /// up by [`SimCommand::SendSwsTruck`] is off, its price back.
    pub(crate) fn call_off_sent_sws_truck(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let sent = |d: &SwsDispatch| {
            d.truck == squad_id && d.owner == player_id && d.yaw.is_some()
        };
        if self.m42.sws_dispatches.iter().any(sent) {
            self.release_sws_dispatch(squad_id);
        }
    }

    /// Whether `d`'s truck, on its site, still has to turn to the heading asked for.
    fn sws_truck_turns(&mut self, d: &SwsDispatch) -> bool {
        let (Some(yaw), Some(sq)) = (d.yaw, self.squads.get_mut(&d.truck)) else {
            return false;
        };
        if crate::wrap_angle(yaw - sq.facing_yaw).abs() <= SWS_TURNED_RAD {
            return false;
        }
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.desired_facing = Some(yaw);
        true
    }

    /// Give `d`'s waiting order the truck the HQ just made, or give the price back when none
    /// is coming any more (the call was cancelled, the HQ fell). `None`: the order is off.
    fn man_sws_dispatch(&mut self, d: &mut SwsDispatch, others: &[SwsDispatch]) -> Option<()> {
        if d.truck != SWS_TRUCK_PENDING {
            return Some(());
        }
        if let Some(id) = self.idle_sws_truck(d.owner, others) {
            d.truck = id;
            self.send_sws_truck(d);
            return Some(());
        }
        if self.sws_trucks_queued(d.owner) > 0 {
            return Some(());
        }
        self.refund_sws_dispatch(d);
        None
    }

    fn refund_sws_dispatch(&mut self, d: &SwsDispatch) {
        if let Some(p) = self.players.get_mut(d.owner as usize) {
            p.resources.manpower += d.paid.0;
            p.resources.fuel += d.paid.1;
        }
        self.push_ticker(d.x, d.z, "HEADQUARTERS CALLED OFF", TickerKind::Bounce);
    }

    /// The player sets truck `truck` up by hand: the order it was on is off, its price back.
    pub(crate) fn release_sws_dispatch(&mut self, truck: SquadId) {
        if let Some(i) = self.m42.sws_dispatches.iter().position(|d| d.truck == truck) {
            let d = self.m42.sws_dispatches.remove(i);
            self.refund_sws_dispatch(&d);
        }
    }

    /// Send the truck of `d` to its site. Returns where its way ends.
    fn send_sws_truck(&mut self, d: &SwsDispatch) -> (f32, f32) {
        let Some(sq) = self.squads.get_mut(&d.truck) else {
            return (d.x, d.z);
        };
        let agent = sq.nav_agent();
        let mut path = self.nav.find_path_for(sq.x, sq.z, d.x, d.z, agent);
        if path.is_empty() {
            path.push((d.x, d.z));
        }
        let end = path[path.len() - 1];
        sq.order = OrderKind::None;
        sq.target_pos = path.first().copied();
        sq.waypoints = path;
        end
    }

    pub(crate) fn m42_step_sws_dispatches(&mut self) {
        let mut keep = Vec::new();
        let mut waiting: std::collections::VecDeque<_> =
            std::mem::take(&mut self.m42.sws_dispatches).into();
        while let Some(mut d) = waiting.pop_front() {
            if d.truck == SWS_TRUCK_PENDING {
                let others: Vec<SwsDispatch> = keep.iter().chain(waiting.iter()).cloned().collect();
                if self.man_sws_dispatch(&mut d, &others).is_none() {
                    continue;
                }
                if d.truck == SWS_TRUCK_PENDING {
                    keep.push(d);
                    continue;
                }
            }
            let Some((tx, tz, yaw, alive, moving)) = self
                .squads
                .get(&d.truck)
                .map(|s| (s.x, s.z, s.facing_yaw, s.models > 0, s.target_pos.is_some()))
            else {
                // Destroyed on the way: the price is lost, as in retail.
                self.push_ticker(d.x, d.z, "sWS TRUCK LOST", TickerKind::Critical);
                continue;
            };
            if !alive {
                continue;
            }
            let arrived = dist_sq(tx, tz, d.x, d.z) <= SWS_DEPLOY_REACH_M * SWS_DEPLOY_REACH_M;
            if !arrived {
                // A wreck or works on the site since the order (M70): unpack beside it.
                if dist_sq(tx, tz, d.x, d.z) < SWS_RESITE_M * SWS_RESITE_M
                    && self.sws_site_barred(&d)
                {
                    let others: Vec<(f32, f32)> = keep
                        .iter()
                        .chain(waiting.iter())
                        .map(|o: &SwsDispatch| (o.x, o.z))
                        .collect();
                    let reach = self.nav.reach_from_for(tx, tz, SWS_AGENT);
                    if let Some((x, z)) = self.sws_site_near(&d, &others, &reach) {
                        (d.x, d.z) = (x, z);
                        if let Some(sq) = self.squads.get_mut(&d.truck) {
                            sq.waypoints.clear();
                            sq.target_pos = None;
                        }
                        keep.push(d);
                        continue;
                    }
                }
                // Re-send a truck that stopped short (blocked, or the player moved it). One
                // that cannot get there, or has been stopped twice on the way, sets up
                // somewhere else (M85, BUG-595).
                if !moving && self.tick >= d.waits_until {
                    d.stops = d.stops.saturating_add(1);
                    let end = self.send_sws_truck(&d);
                    let short =
                        dist_sq(end.0, end.1, d.x, d.z) > SWS_DEPLOY_REACH_M * SWS_DEPLOY_REACH_M;
                    if short || d.stops > SWS_STOPS {
                        let others: Vec<(f32, f32)> = keep
                            .iter()
                            .chain(waiting.iter())
                            .map(|o: &SwsDispatch| (o.x, o.z))
                            .chain([(d.x, d.z)])
                            .collect();
                        let reach = self.nav.reach_from_for(tx, tz, SWS_AGENT);
                        match self.sws_site_near(&d, &others, &reach) {
                            Some(site) => {
                                (d.x, d.z) = site;
                                d.stops = 0;
                                self.send_sws_truck(&d);
                            }
                            None => d.waits_until = self.tick + SWS_WAIT_TICKS,
                        }
                    }
                }
                keep.push(d);
                continue;
            }
            if self.sws_truck_turns(&d) {
                keep.push(d);
                continue;
            }
            self.unpack_sws_truck(&d, d.yaw.unwrap_or(yaw));
        }
        keep.append(&mut self.m42.sws_dispatches);
        self.m42.sws_dispatches = keep;
    }

    /// Whether something the truck cannot drive over lies on its site.
    fn sws_site_barred(&self, d: &SwsDispatch) -> bool {
        let Some(sq) = self.squads.get(&d.truck) else {
            return false;
        };
        self.nav.is_blocked_world_for(d.x, d.z, sq.nav_agent())
            || self.vehicle_barred_at(sq, d.x, d.z)
    }

    /// The nearest spot to `d`'s site where its truck can unpack instead: within its `reach`,
    /// and clear of the sites in `others`.
    fn sws_site_near(
        &self,
        d: &SwsDispatch,
        others: &[(f32, f32)],
        reach: &NavReach,
    ) -> Option<(f32, f32)> {
        let team = self.players.get(d.owner as usize)?.team;
        let barred = |x: f32, z: f32| {
            let truck = self.squads.get(&d.truck);
            truck.is_some_and(|sq| self.vehicle_barred_at(sq, x, z))
        };
        let gap = crate::MIN_BUILDING_SPACING_M * crate::MIN_BUILDING_SPACING_M;
        (1..=5)
            .flat_map(|ring| {
                (0..12).map(move |k| (ring as f32 * 4.0, k as f32 * std::f32::consts::TAU / 12.0))
            })
            .map(|(r, a)| (d.x + a.pcos() * r, d.z + a.psin() * r))
            .find(|&(x, z)| {
                reach.contains(x, z)
                    && self.can_place_building(x, z, d.kind)
                    && self.point_in_team_supply(team, x, z)
                    && !self.nav.is_blocked_world_for(x, z, SWS_AGENT)
                    && !barred(x, z)
                    && others.iter().all(|o| dist_sq(o.0, o.1, x, z) >= gap)
            })
    }

    /// The truck reached its site: it becomes the headquarters, which sets up over its
    /// build time.
    fn unpack_sws_truck(&mut self, d: &SwsDispatch, yaw: f32) {
        if self.has_structure_placed(d.owner, d.kind) {
            return;
        }
        let Some(truck) = self.squads.remove(&d.truck) else {
            return;
        };
        if let Some(p) = self.players.get_mut(d.owner as usize) {
            p.popcap_used = p.popcap_used.saturating_sub(truck.popcap);
        }
        // Not a death: the truck turned into the building.
        self.last_recrewed_donor_ids.push(d.truck);
        let max_hp = crate::building_max_hp_for_faction(Faction::Okw, d.kind);
        let id = self.next_building_id;
        self.next_building_id += 1;
        self.buildings.push(PlacedBuilding {
            id,
            owner: d.owner,
            team: truck.team,
            kind: d.kind,
            x: d.x,
            z: d.z,
            yaw,
            hp: max_hp * 0.20,
            max_hp,
            fire_cooldown: 0.0,
            build_progress: 0.0,
            build_time_secs: building_build_secs_for_faction(Faction::Okw, d.kind),
            rally_point: None,
            production_queue: Vec::new(),
        });
        self.nav
            .set_obstacle_disc(d.x, d.z, building_obstacle_radius(d.kind), true);
        self.note_building_paid(id, (d.paid.0, 0.0, d.paid.1));
        self.sws_setups.push(id);
        self.push_ticker(d.x, d.z, "SETTING UP", TickerKind::Xp);
    }
}
