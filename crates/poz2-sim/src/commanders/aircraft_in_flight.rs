//! Every plane over the battlefield, whatever it flies for, as one list.
//!
//! Recon and smoke planes, loitering hunters, directional strikes and paradrop transports are
//! each kept by the mission that sent them. Anti-aircraft guns do not care which it is:
//! [`SimWorld::aircraft_in_flight`] gives them (and the client) every plane with one id, and
//! [`SimWorld::shoot_down_aircraft`] ends any of them and what it still had to do:
//!
//! * a recon or smoke plane sees and drops no more;
//! * a loitering plane leaves its circle, and the strike ends with its last plane;
//! * a strike aircraft's bombs, rockets and bursts that had not left it are gone
//!   ([`SimWorld::call_off_unreleased_rounds`]); those on their way still land;
//! * a transport shot down before the drop takes its cargo or its paratroopers with it. What
//!   already hangs under a parachute comes down as before.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::commanders::directional_air_strikes::{AircraftKind, KMH_PER_MPS, directional_air_strike};
use crate::*;

/// Marks the id of a loitering plane: `LOITER_PLANE_ID | loiter id << 4 | plane index`. Every
/// other plane has the id its mission was given (`SimWorld::next_fx_id`).
pub const LOITER_PLANE_ID: u32 = 0x8000_0000;
/// Metres a paradrop transport flies from appearing to leaving: half of it either side of the
/// drop point, as the client draws it.
pub const TRANSPORT_HALF_PATH_M: f32 = 160.0;
/// Seconds a strike aircraft's bomb or burst is on its way down: a round nearer its impact than
/// this has left the plane.
pub const STRIKE_ROUND_FLIGHT_SECS: f32 = 0.5;

/// What a plane is over the battlefield for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlightMission {
    /// [`SimWorld::active_aircraft`]: reconnaissance and smoke runs.
    ReconOrSmoke,
    /// A plane of [`SimWorld::active_loiter_strikes`].
    Loiter,
    /// [`SimWorld::active_directional_strikes`].
    Strike,
    /// The transport of a [`SimWorld::paradrop_weapons`] entry.
    WeaponDrop,
    /// [`SimWorld::troop_planes`].
    TroopDrop,
}

/// One plane in the air this tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AircraftInFlight {
    /// The id anti-aircraft fire, hit points and crashes go by.
    pub id: u32,
    pub mission: FlightMission,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    /// Heading (`atan2(dx, dz)`).
    pub yaw: f32,
    pub speed_mps: f32,
    /// What the ticker calls it.
    pub name: String,
}

/// A transport on its way with a squad of paratroopers. They jump at
/// [`PARADROP_RELEASE_PROGRESS`] and are no squad before that; their population is taken up
/// from the call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TroopPlane {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    /// The drop point.
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// 0 as it appears, 1 as it leaves ([`PARADROP_PLANE_SECS`] later).
    pub plane_progress: f32,
    /// The squad aboard; `None` once it has jumped.
    pub aboard: Option<UnitBlueprintStats>,
    /// Population held for it.
    pub popcap: u32,
}

impl AircraftKind {
    /// The airframe's name.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Il2 => "Il-2 Sturmovik",
            Self::Stuka => "Ju 87 Stuka",
            Self::P47 => "P-47 Thunderbolt",
            Self::Typhoon => "Hawker Typhoon",
            Self::Heinkel => "He 111",
        }
    }
}

/// The transport an army drops from.
fn transport_name(army: Faction) -> &'static str {
    match army {
        Faction::Wehrmacht | Faction::Okw => "Ju 52",
        Faction::Soviet => "Li-2",
        Faction::UsForces | Faction::British => "C-47 Skytrain",
    }
}

/// Where a transport is on its way over `(x, z)`.
fn transport_at(x: f32, z: f32, yaw: f32, progress: f32) -> (f32, f32) {
    let along = TRANSPORT_HALF_PATH_M * (2.0 * progress.clamp(0.0, 1.0) - 1.0);
    (x + yaw.psin() * along, z + yaw.pcos() * along)
}

/// A transport's speed (m/s).
fn transport_speed() -> f32 {
    2.0 * TRANSPORT_HALF_PATH_M / PARADROP_PLANE_SECS
}

fn loiter_plane_id(loiter: u32, plane: usize) -> u32 {
    LOITER_PLANE_ID | (loiter & 0x07ff_ffff) << 4 | (plane as u32 & 0xf)
}

impl SimWorld {
    /// Every plane in the air now, by id.
    pub fn aircraft_in_flight(&self) -> Vec<AircraftInFlight> {
        let mut out: Vec<AircraftInFlight> = self
            .active_aircraft
            .iter()
            .map(|a| AircraftInFlight {
                id: a.id,
                mission: FlightMission::ReconOrSmoke,
                owner: a.owner,
                team: a.team,
                x: a.x,
                z: a.z,
                yaw: a.yaw,
                speed_mps: a.speed_mps,
                name: a.name.clone(),
            })
            .collect();
        for s in &self.m55.strikes {
            let speed_mps = (s.speed / KMH_PER_MPS).max(1.0);
            // The run starts `approach_distance` before the target, once the call's delay is up.
            let (delay, approach) = directional_air_strike(&s.ability)
                .map_or((s.first_impact_secs, s.lead_in_m), |spec| {
                    (spec.delay_secs, spec.approach_distance_m)
                });
            let along = speed_mps * (s.elapsed_secs - delay) - approach;
            out.push(AircraftInFlight {
                id: s.id,
                mission: FlightMission::Strike,
                owner: s.owner,
                team: s.team,
                x: s.x + s.heading_rad.psin() * along,
                z: s.z + s.heading_rad.pcos() * along,
                yaw: s.heading_rad,
                speed_mps,
                name: s.aircraft_kind.display_name().to_string(),
            });
        }
        for l in &self.m57.loiters {
            let Some((radius, kind, speed_mps)) = crate::commanders::loiter_strikes::circle_of(&l.ability)
            else {
                continue;
            };
            for (i, p) in l.planes.iter().enumerate().filter(|(_, p)| p.over_target(l.elapsed_secs)) {
                let (x, z, yaw) = p.position((l.x, l.z), radius);
                out.push(AircraftInFlight {
                    id: loiter_plane_id(l.id, i),
                    mission: FlightMission::Loiter,
                    owner: l.owner,
                    team: l.team,
                    x,
                    z,
                    yaw,
                    speed_mps,
                    name: kind.display_name().to_string(),
                });
            }
        }
        let army = |p: PlayerId| self.players.get(p as usize).map(|p| (p.team, p.faction));
        for pw in self.paradrop_weapons.iter().filter(|p| p.plane_progress < 1.0) {
            let (x, z) = transport_at(pw.x, pw.z, pw.plane_yaw, pw.plane_progress);
            out.push(AircraftInFlight {
                id: pw.id,
                mission: FlightMission::WeaponDrop,
                owner: pw.owner,
                team: army(pw.owner).map_or(0, |a| a.0),
                x,
                z,
                yaw: pw.plane_yaw,
                speed_mps: transport_speed(),
                name: transport_name(pw.faction).to_string(),
            });
        }
        for t in &self.m57.troop_planes {
            let (x, z) = transport_at(t.x, t.z, t.yaw, t.plane_progress);
            out.push(AircraftInFlight {
                id: t.id,
                mission: FlightMission::TroopDrop,
                owner: t.owner,
                team: t.team,
                x,
                z,
                yaw: t.yaw,
                speed_mps: transport_speed(),
                name: army(t.owner).map_or("Transport", |a| transport_name(a.1)).to_string(),
            });
        }
        out.sort_by_key(|a| a.id);
        out
    }

    /// Transports with paratroopers, on their way in or flying off after the jump.
    pub fn troop_planes(&self) -> &[TroopPlane] {
        &self.m57.troop_planes
    }

    /// Take plane `id` out of the air, with whatever it had not dropped yet.
    pub(crate) fn end_flight(&mut self, plane: &AircraftInFlight) {
        let id = plane.id;
        match plane.mission {
            FlightMission::ReconOrSmoke => self.active_aircraft.retain(|a| a.id != id),
            FlightMission::Strike => {
                self.m55.strikes.retain(|s| s.id != id);
                self.call_off_unreleased_rounds(id);
            }
            FlightMission::Loiter => {
                for l in &mut self.m57.loiters {
                    let now = l.elapsed_secs;
                    for (i, p) in l.planes.iter_mut().enumerate() {
                        if loiter_plane_id(l.id, i) == id {
                            p.leave_secs = now;
                            p.attacks_left = 0;
                        }
                    }
                }
                self.m57
                    .loiters
                    .retain(|l| l.planes.iter().any(|p| l.elapsed_secs < p.leave_secs));
                self.call_off_unreleased_rounds(id);
            }
            FlightMission::WeaponDrop => {
                let lost = |p: &ParadropWeapon| p.id == id && !p.released();
                if let Some(p) = self.paradrop_weapons.iter().find(|p| lost(p)) {
                    let (x, z, name) = (p.x, p.z, p.display_name.to_uppercase());
                    self.push_ticker(x, z, format!("{name} LOST!"), TickerKind::Critical);
                }
                self.paradrop_weapons.retain(|p| !lost(p));
                // The gun under its parachute comes down without the plane.
                for p in self.paradrop_weapons.iter_mut().filter(|p| p.id == id) {
                    p.plane_progress = 1.0;
                }
            }
            FlightMission::TroopDrop => {
                let Some(at) = self.m57.troop_planes.iter().position(|t| t.id == id) else {
                    return;
                };
                let t = self.m57.troop_planes.remove(at);
                if let Some(bp) = t.aboard {
                    if let Some(p) = self.players.get_mut(t.owner as usize) {
                        p.popcap_used = p.popcap_used.saturating_sub(t.popcap);
                    }
                    let name = bp.display_name.to_uppercase();
                    self.push_ticker(t.x, t.z, format!("{name} LOST!"), TickerKind::Critical);
                }
            }
        }
    }

    /// Note which rounds since `first` (an index into the rounds in the air) plane `plane`
    /// carries; each leaves it `flight_secs` before it lands.
    pub(crate) fn load_plane_rounds(&mut self, plane: u32, first: usize, flight_secs: f32) {
        for g in &self.grenades[first..] {
            self.m55.plane_rounds.insert(g.id, (plane, flight_secs));
        }
    }

    /// [`Self::load_plane_rounds`] for plane `pi` of the loiter strike at `li`.
    pub(crate) fn load_loiter_rounds(&mut self, li: usize, pi: usize, first: usize, flight_secs: f32) {
        let plane = loiter_plane_id(self.m57.loiters[li].id, pi);
        self.load_plane_rounds(plane, first, flight_secs);
    }

    /// The rounds plane `plane` had not released are gone with it.
    fn call_off_unreleased_rounds(&mut self, plane: u32) {
        let aboard = &self.m55.plane_rounds;
        let gone: Vec<u32> = self
            .grenades
            .iter()
            .filter(|g| aboard.get(&g.id).is_some_and(|(p, flight)| *p == plane && g.fuse_remaining > *flight))
            .map(|g| g.id)
            .collect();
        self.grenades.retain(|g| !gone.contains(&g.id));
        for id in gone {
            self.m49.shell_suppression.remove(&id);
            self.m55.grenade_classes.remove(&id);
            self.m55.grenade_ff.remove(&id);
            self.m55.plane_rounds.remove(&id);
            self.m57.loiter_rockets.remove(&id);
            self.m72.shell_pen.remove(&id);
        }
    }

    /// Send a transport with squad `bp` over `(x, z)`. Returns the plane's id; `None` when the
    /// army has no room for the squad.
    pub(crate) fn launch_troop_plane(
        &mut self,
        player_id: PlayerId,
        bp: UnitBlueprintStats,
        x: f32,
        z: f32,
    ) -> Option<u32> {
        let p = self.players.get_mut(player_id as usize)?;
        if p.popcap_used + bp.popcap > p.popcap_max {
            return None;
        }
        p.popcap_used += bp.popcap;
        let (team, hx, hz) = (p.team, p.hq_x, p.hq_z);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.m57.troop_planes.push(TroopPlane {
            id,
            owner: player_id,
            team,
            x,
            z,
            // It flies in from the owner's side.
            yaw: (x - hx).patan2(z - hz),
            plane_progress: 0.0,
            popcap: bp.popcap,
            aboard: Some(bp),
        });
        Some(id)
    }

    /// Per tick: troop transports fly on and their squads jump.
    pub(crate) fn step_troop_planes(&mut self) {
        let mut jumps = Vec::new();
        for t in &mut self.m57.troop_planes {
            t.plane_progress = (t.plane_progress + SIM_DT / PARADROP_PLANE_SECS).min(1.0);
            if t.plane_progress >= PARADROP_RELEASE_PROGRESS
                && let Some(bp) = t.aboard.take()
            {
                jumps.push((t.owner, bp, t.popcap, t.x, t.z));
            }
        }
        self.m57.troop_planes.retain(|t| t.plane_progress < 1.0);
        for (owner, bp, popcap, x, z) in jumps {
            if let Some(p) = self.players.get_mut(owner as usize) {
                p.popcap_used = p.popcap_used.saturating_sub(popcap);
            }
            self.land_paratroopers(owner, bp, x, z);
        }
    }

    /// Hash of the planes that only their mission's state knows.
    pub(crate) fn flight_hash_words(&self) -> Vec<u64> {
        let pair = |a: f32, b: f32| u64::from(a.to_bits()) | u64::from(b.to_bits()) << 32;
        let mut out = Vec::new();
        for t in &self.m57.troop_planes {
            out.extend([
                u64::from(t.id) | u64::from(t.aboard.is_some()) << 32,
                pair(t.x, t.z),
                pair(t.yaw, t.plane_progress),
            ]);
        }
        for l in &self.m57.loiters {
            out.extend([u64::from(l.id), pair(l.x, l.z), u64::from(l.elapsed_secs.to_bits())]);
            for p in &l.planes {
                out.extend([pair(p.leave_secs, p.orbit), u64::from(p.attacks_left)]);
            }
        }
        for (round, (plane, _)) in &self.m55.plane_rounds {
            out.push(u64::from(*round) | u64::from(*plane) << 32);
        }
        out
    }
}
