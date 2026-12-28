//! Milestone 18 wave 2: retail battlefield mechanics read from the installed game's
//! `AttribArchive.sga` (patch 4.0.24336.0).
//!
//! - Base defenses on each map's authored `bunker_marker`s ([`BaseDefenseKind`]), with the
//!   OKW base flak emplacement (`flak_emplacement_base`) instead of an MG bunker.
//! - US Forces command posts raised from the HQ ([`BuildingTech::UsfActivatePlatoon`] and
//!   its siblings) and the one-of-each officer cap.
//! - Cancelling research and squad upgrades for a full refund.
//! - Team-weapon decrew: the gun drops as a neutral recrewable weapon, the last crewman runs
//!   off the map ([`FleeingCrewman`]).
//! - Rubble that keeps a destroyed structure's footprint blocked ([`BuildingRubble`]).
//! - US Airborne paradropped .50 cal and 57 mm guns ([`ParadropWeapon`]).
//! - Pathfinder radio beacons ([`RadioBeacon`], `airborne_beacon_mp`).
//! - Fog-of-war linger bubbles ([`FowLinger`]).

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::protocol::{
    BuildingKind, BuildingTech, CommanderSquadUpgrade, Faction, FieldDefenseKind, SquadRole,
    TechUpgrade, roster_unit,
};
use crate::{
    BuildingId, DroppedWeapon, PlacedBuilding, PlayerId, SIM_DT, SimWorld, Squad, SquadId, TeamId,
    TickerKind, WeaponStats, building_max_hp, building_obstacle_radius, dist_sq,
};

// ---- OKW base flak emplacement (`ebps/races/west_german/.../flak_emplacement_base`) ----

/// `health_ext.hitpoints` of `flak_emplacement_base`.
pub const OKW_BASE_FLAK_HP: f32 = 470.0;
/// Weapon `flak_emplacement_base_20mm`: `range.max` (m).
pub const OKW_BASE_FLAK_RANGE_M: f32 = 40.0;
/// `range.min` (m).
pub const OKW_BASE_FLAK_MIN_RANGE_M: f32 = 3.0;
/// `damage.min` / `max` per round.
pub const OKW_BASE_FLAK_DAMAGE: f32 = 15.0;
/// Seconds per round: 0.5-0.75 s bursts at 6 rounds/s, 2-2.5 s cooldown and a 4-4.5 s
/// reload every 1-2 bursts: (0.625 + 2.25 + 4.25 / 1.5) / 3.75 rounds.
pub const OKW_BASE_FLAK_SHOT_SECS: f32 = 1.52;
/// Suppression per round on infantry: `suppression.amount` 0.001 x infantry multiplier 100.
pub const OKW_BASE_FLAK_SUPPRESSION: f32 = 0.1;
/// Far `area_effect.distance` of a round (m): 0.625 / 1.25 / 1.875.
pub const OKW_BASE_FLAK_AOE_RADIUS_M: f32 = 1.875;

/// Retail `flak_emplacement_base_20mm` accuracy and penetration at `d` m: near 0.05 / 35,
/// mid 0.0375 / 25, far 0.025 / 20 (`range.distance` near 10 m, mid 24 m, far 40 m,
/// linear between).
pub fn okw_base_flak_profile(d: f32) -> (f32, f32) {
    const PTS: [(f32, f32, f32); 3] = [
        (10.0, 0.05, 35.0),
        (24.0, 0.0375, 25.0),
        (40.0, 0.025, 20.0),
    ];
    if d <= PTS[0].0 {
        return (PTS[0].1, PTS[0].2);
    }
    for w in PTS.windows(2) {
        let ((d0, a0, p0), (d1, a1, p1)) = (w[0], w[1]);
        if d <= d1 {
            let t = (d - d0) / (d1 - d0);
            return (a0 + (a1 - a0) * t, p0 + (p1 - p0) * t);
        }
    }
    (PTS[2].1, PTS[2].2)
}

// ---- Pathfinder radio beacon (`ebps/races/aef/.../airborne_beacon_mp`) ----

/// `health_ext.hitpoints`.
pub const RADIO_BEACON_HP: f32 = 120.0;
/// `construction_ext` build time (s).
pub const RADIO_BEACON_BUILD_SECS: f32 = 6.0;
/// `pathfinder_plant_beacon` recharge (s).
pub const RADIO_BEACON_RECHARGE_SECS: f32 = 15.0;
/// `pathfinder_plant_beacon` range (m): the Pathfinders plant it where they stand.
pub const RADIO_BEACON_PLANT_RANGE_M: f32 = 2.0;
/// Camouflage `detection_radius` (m): enemies closer than this see the beacon.
pub const RADIO_BEACON_DETECTION_RADIUS_M: f32 = 15.0;
/// Extended sight radius the beacon gives its team (m).
pub const RADIO_BEACON_SIGHT_RADIUS_M: f32 = 35.0;
/// `paradrop_beacon_reinforce_aura_mp` radius (m): own airborne infantry reinforce here.
pub const RADIO_BEACON_REINFORCE_RADIUS_M: f32 = 35.0;

// ---- Fog-of-war linger ----

/// Seconds a linger bubble keeps fog lifted.
pub const FOW_LINGER_SECS: f32 = 3.8;
/// Ticks between trail bubbles behind a moving squad (one per second at 8 Hz).
pub const FOW_TRAIL_INTERVAL_TICKS: u64 = 8;
/// Squads slower than this (m/s) leave no trail.
const FOW_TRAIL_MIN_SPEED: f32 = 0.4;
/// Hard cap on live bubbles (oldest go first).
const FOW_LINGER_CAP: usize = 768;

// ---- Paradropped team weapons ----

/// Plane progress (0 at the map edge, 1 past the drop point) at which the gun is released.
pub const PARADROP_RELEASE_PROGRESS: f32 = 0.45;
/// Seconds under the parachute from release to touchdown.
pub const PARADROP_FALL_SECS: f32 = 4.5;
/// Seconds the plane takes from the map edge to `plane_progress` 1.0. The gun lands just as
/// the plane leaves: 0.45 + 4.5 / 8.0 = 1.01.
pub const PARADROP_PLANE_SECS: f32 = 8.0;
/// Retail squad of the paradropped .50 cal.
pub const PARADROP_HMG_SQUAD: &str = "m2hb_50cal_hmg_squad_mp";
/// Retail squad of the paradropped 57 mm AT gun.
pub const PARADROP_AT_GUN_SQUAD: &str = "m1_57mm_at_gun_squad_mp";

// ---- Decrewed team weapons ----

/// Run speed of the last crewman of a wiped team weapon (m/s).
pub const FLEEING_CREW_SPEED: f32 = 4.2;
/// The crewman is gone after this long even if his route is blocked (s).
pub const FLEEING_CREW_MAX_SECS: f32 = 60.0;

/// Radius of the rubble a destroyed base emplacement (bunker, nest, pit) leaves (m).
const EMPLACEMENT_RUBBLE_RADIUS_M: f32 = 2.4;

/// Fallback base-defense sites, `(back, side)` metres from the HQ in its facing frame
/// (back is away from the map centre). The first three are the pre-wave-2 layout.
const FALLBACK_BASE_DEFENSE_OFFSETS: [(f32, f32); 11] = [
    (-15.0, -14.0),
    (-18.0, 0.0),
    (-15.0, 14.0),
    (-12.0, -20.0),
    (-12.0, 20.0),
    (-22.0, -8.0),
    (-22.0, 8.0),
    (0.0, -20.0),
    (0.0, 20.0),
    (8.0, -18.0),
    (8.0, 18.0),
];
/// How many fallback sites a base gets.
const FALLBACK_BASE_DEFENSES: usize = 3;
/// Side-by-side slots beside the HQ for a raised US Forces post, `(side, forward)` metres.
const USF_POST_SLOTS: [(f32, f32); 12] = [
    (16.0, 4.0),
    (-16.0, 4.0),
    (16.0, -10.0),
    (-16.0, -10.0),
    (30.0, 0.0),
    (-30.0, 0.0),
    (16.0, 18.0),
    (-16.0, 18.0),
    (0.0, 20.0),
    (30.0, 14.0),
    (-30.0, 14.0),
    (0.0, -24.0),
];

/// The retail base emplacement each army starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BaseDefenseKind {
    /// Soviet, Wehrmacht and British base MG bunker.
    MgBunker,
    /// US Forces `aef_mg_nest_aef_base` (.50 cal `aef_base_m2hb_50cal_mp`).
    UsM2hbNest,
    /// OKW `flak_emplacement_base` (20 mm `flak_emplacement_base_20mm`).
    OkwFlakEmplacement,
}

impl BaseDefenseKind {
    pub fn for_faction(faction: Faction) -> Self {
        match faction {
            Faction::UsForces => Self::UsM2hbNest,
            Faction::Okw => Self::OkwFlakEmplacement,
            _ => Self::MgBunker,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MgBunker => "MG Bunker",
            Self::UsM2hbNest => "M2HB .50 cal Nest",
            Self::OkwFlakEmplacement => "Flak Emplacement",
        }
    }

    /// The retail entity blueprint, where the archive has a base-only one.
    pub fn retail_ebps(self) -> Option<&'static str> {
        match self {
            Self::MgBunker => None,
            Self::UsM2hbNest => Some("aef_mg_nest_aef_base"),
            Self::OkwFlakEmplacement => Some("flak_emplacement_base"),
        }
    }

    pub fn max_hp(self) -> f32 {
        match self {
            Self::OkwFlakEmplacement => OKW_BASE_FLAK_HP,
            _ => building_max_hp(BuildingKind::BaseBunker),
        }
    }

    /// Maximum engagement range (m).
    pub fn range_m(self) -> f32 {
        match self {
            Self::MgBunker => crate::BASE_BUNKER_RANGE_M,
            Self::UsM2hbNest => crate::US_BASE_MG_RANGE_M,
            Self::OkwFlakEmplacement => OKW_BASE_FLAK_RANGE_M,
        }
    }
}

/// The last crewman of a wiped team weapon, running for the map edge. Not a squad: it
/// cannot be selected, ordered or shot, and it disappears when it gets there.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleeingCrewman {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    /// The gun's army (so the right uniform runs off).
    pub faction: Faction,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub exit_x: f32,
    pub exit_z: f32,
    #[serde(default)]
    pub waypoints: Vec<(f32, f32)>,
    pub remaining_secs: f32,
}

/// Rubble of a destroyed base building, emplacement or map house. Its disc stays blocked
/// for movement and building placement for the rest of the match.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingRubble {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub radius: f32,
    /// The army whose structure it was; `None` for a map house.
    pub faction: Option<Faction>,
    pub is_world_building: bool,
    /// The field defense it came from, if any (so each wreck leaves one pile).
    #[serde(default)]
    pub defense_id: Option<u32>,
}

/// A US Airborne .50 cal or 57 mm on its way down: the plane crosses from the owner's map
/// edge, releases the gun at [`PARADROP_RELEASE_PROGRESS`], and the gun floats down for
/// `fall_total` seconds before it lands as a neutral [`DroppedWeapon`] anyone may crew.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParadropWeapon {
    pub id: u32,
    pub owner: PlayerId,
    pub faction: Faction,
    pub role: SquadRole,
    pub retail_squad: String,
    /// Landing point.
    pub x: f32,
    pub z: f32,
    /// 0 at the map edge, 1 past the drop point.
    pub plane_progress: f32,
    /// Seconds left under the parachute (equals `fall_total` until release).
    pub fall_remaining: f32,
    pub fall_total: f32,
    /// Heading of the plane (and the way the gun faces when it lands).
    #[serde(default)]
    pub plane_yaw: f32,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub weapon: Option<WeaponStats>,
}

impl ParadropWeapon {
    /// Whether the gun has left the plane.
    pub fn released(&self) -> bool {
        self.plane_progress >= PARADROP_RELEASE_PROGRESS
    }

    /// Height fraction under the parachute: 1.0 at release, 0.0 on the ground.
    pub fn fall_fraction(&self) -> f32 {
        if self.fall_total <= 0.0 {
            0.0
        } else {
            (self.fall_remaining / self.fall_total).clamp(0.0, 1.0)
        }
    }
}

/// Fog lifted for `team` around a point for [`FOW_LINGER_SECS`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FowLinger {
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub remaining_secs: f32,
}

/// A Pathfinder radio beacon (`airborne_beacon_mp`): camouflaged, gives its team sight and
/// lets airborne infantry reinforce nearby.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RadioBeacon {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// 0.0 just placed, 1.0 working.
    pub built_progress: f32,
    /// An enemy stands within [`RADIO_BEACON_DETECTION_RADIUS_M`] this tick.
    pub revealed: bool,
    pub planted_by: SquadId,
    pub planted_tick: u64,
}

impl RadioBeacon {
    pub fn is_built(&self) -> bool {
        self.built_progress >= 1.0 && self.hp > 0.0
    }
}

/// US Forces Lieutenant, Captain or Major.
pub fn is_usf_officer(sbps: &str) -> bool {
    matches!(
        sbps,
        "lieutenant_squad_mp" | "captain_squad_mp" | "major_squad_mp"
    )
}

/// Pathfinders and Paratroopers (the squads a radio beacon reinforces).
pub fn is_airborne_squad(sq: &Squad) -> bool {
    if !sq.retail_squad.is_empty()
        && (sq.retail_squad.starts_with("pathfinder") || sq.retail_squad.starts_with("paratrooper"))
    {
        return true;
    }
    let name = sq.display_name.to_ascii_lowercase();
    name.contains("pathfinder") || name.contains("paratrooper")
}

/// Pathfinders (the squads that plant radio beacons).
pub fn is_pathfinder(sq: &Squad) -> bool {
    sq.retail_squad.starts_with("pathfinder")
        || sq.display_name.to_ascii_lowercase().contains("pathfinder")
}

fn mix(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x0000_0100_0000_01b3);
}

impl SimWorld {
    // ------------------------------------------------------------------
    // 1. Base defenses
    // ------------------------------------------------------------------

    /// The base emplacement a `BaseBunker` building is, by its owner's army.
    pub fn base_defense_kind(&self, building_id: BuildingId) -> Option<BaseDefenseKind> {
        let b = self
            .buildings
            .iter()
            .find(|b| b.id == building_id && b.kind == BuildingKind::BaseBunker)?;
        self.players
            .get(b.owner as usize)
            .map(|p| BaseDefenseKind::for_faction(p.faction))
    }

    /// Whether a base emplacement fits at `(x, z)`: inside the map, clear of every base
    /// building (the HQ included), intact map house and the `taken` sites.
    fn base_defense_site_clear(&self, x: f32, z: f32, taken: &[(f32, f32, f32)]) -> bool {
        let r = building_obstacle_radius(BuildingKind::BaseBunker);
        let (hw, hh) = (
            self.playable_width * 0.5 - r,
            self.playable_height * 0.5 - r,
        );
        if x.abs() > hw || z.abs() > hh {
            return false;
        }
        if self.nav.is_blocked_world(x, z) {
            return false;
        }
        if self.buildings.iter().any(|b| {
            let min = building_obstacle_radius(b.kind) + r + 1.0;
            dist_sq(x, z, b.x, b.z) < min * min
        }) {
            return false;
        }
        if taken
            .iter()
            .any(|&(tx, tz, _)| dist_sq(x, z, tx, tz) < (2.0 * r + 1.0).powi(2))
        {
            return false;
        }
        !self.world_buildings.iter().any(|wb| {
            let min = wb.radius + r + 0.5;
            !wb.destroyed && dist_sq(x, z, wb.x, wb.z) < min * min
        })
    }

    /// Milestone 80 (BUG-459): whether an authored `bunker_marker` site can be used. The map
    /// author stood it there, so only what really overlaps counts: retail pairs markers
    /// 5.5 m apart, and a house blocks by its walls, not by its bounding circle.
    pub(crate) fn authored_site_clear(&self, x: f32, z: f32, taken: &[(f32, f32, f32)]) -> bool {
        let r = building_obstacle_radius(BuildingKind::BaseBunker);
        let gap = |ox: f32, oz: f32, min: f32| dist_sq(x, z, ox, oz) >= min * min;
        x.abs() <= self.playable_width * 0.5 - r
            && z.abs() <= self.playable_height * 0.5 - r
            && !self.nav.is_blocked_world(x, z)
            && self.buildings.iter().all(|b| {
                let spare = if b.kind == BuildingKind::BaseBunker { 0.0 } else { 1.0 };
                gap(b.x, b.z, building_obstacle_radius(b.kind) + r + spare)
            })
            && taken.iter().all(|&(tx, tz, _)| gap(tx, tz, 2.0 * r))
            && !self
                .world_buildings
                .iter()
                .any(|wb| !wb.destroyed && wb.footprint_contains(x, z, r))
    }

    pub(crate) fn sector_at(&self, x: f32, z: f32) -> Option<u8> {
        self.map
            .territory
            .as_ref()
            .map(|t| t.sector_at_world(x, z, self.playable_width, self.playable_height))
    }

    /// Fallback sites when the map authors none for this start: passable ground, the HQ's
    /// own territory sector, clear of the HQ and buildings, facing the map centre.
    fn fallback_base_defense_sites(&self, pid: PlayerId) -> Vec<(f32, f32, f32)> {
        let Some(p) = self.players.get(pid as usize) else {
            return Vec::new();
        };
        let (hx, hz) = (p.hq_x, p.hq_z);
        let len = (hx * hx + hz * hz).sqrt().max(1.0);
        let (fx, fz) = (-hx / len, -hz / len);
        let (rx, rz) = (fz, -fx);
        let hq_sector = self.sector_at(hx, hz);
        let r = building_obstacle_radius(BuildingKind::BaseBunker);
        let mut out: Vec<(f32, f32, f32)> = Vec::new();
        for &(back, side) in &FALLBACK_BASE_DEFENSE_OFFSETS {
            if out.len() >= FALLBACK_BASE_DEFENSES {
                break;
            }
            let x = hx + fx * back + rx * side;
            let z = hz + fz * back + rz * side;
            if !self.base_defense_site_clear(x, z, &out) {
                continue;
            }
            // The whole footprint on passable ground.
            let ring_blocked = (0..8).any(|k| {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                self.nav.is_blocked_world(x + a.psin() * r, z + a.pcos() * r)
            });
            if ring_blocked {
                continue;
            }
            if hq_sector.is_some() && self.sector_at(x, z) != hq_sector {
                continue;
            }
            let yaw = if x.abs() + z.abs() > 0.5 {
                (-x).patan2(-z)
            } else {
                fx.patan2(fz)
            };
            out.push((x, z, yaw));
        }
        out
    }

    /// Lay `pid`'s starting base emplacements: one on each of the map's authored
    /// `bunker_marker`s for that start (passable and clear of the HQ and buildings), or the
    /// checked fallback sites when there are none.
    pub(crate) fn place_starting_base_defenses(&mut self, pid: PlayerId) {
        let Some((hx, hz, team, faction)) = self
            .players
            .get(pid as usize)
            .map(|p| (p.hq_x, p.hq_z, p.team, p.faction))
        else {
            return;
        };
        let mut sites: Vec<(f32, f32, f32)> = Vec::new();
        for m in self.map.authored_base_defenses_near(hx, hz) {
            if self.authored_site_clear(m.x, m.z, &sites) {
                sites.push((m.x, m.z, m.yaw));
            }
        }
        if sites.is_empty() {
            sites = self.fallback_base_defense_sites(pid);
        }
        let hp = BaseDefenseKind::for_faction(faction).max_hp();
        for (x, z, yaw) in sites {
            let id = self.next_building_id;
            self.next_building_id += 1;
            self.buildings.push(PlacedBuilding {
                id,
                owner: pid,
                team,
                kind: BuildingKind::BaseBunker,
                x,
                z,
                yaw,
                hp,
                max_hp: hp,
                fire_cooldown: 0.0,
                build_progress: 1.0,
                build_time_secs: 0.0,
                rally_point: None,
                production_queue: Vec::new(),
            });
            self.nav.set_obstacle_disc(
                x,
                z,
                building_obstacle_radius(BuildingKind::BaseBunker),
                true,
            );
        }
    }

    // ------------------------------------------------------------------
    // 2. US Forces posts and officers
    // ------------------------------------------------------------------

    /// Whether `player_id` already has its one `sbps` officer (alive or in a production
    /// queue). Always false for a squad that is not a US Forces officer. A dead officer
    /// frees the slot again.
    pub fn officer_cap_reached(&self, player_id: PlayerId, sbps: &str) -> bool {
        if !is_usf_officer(sbps) {
            return false;
        }
        let alive = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && s.retail_squad == sbps)
            .count();
        let queued = self
            .buildings
            .iter()
            .filter(|b| b.owner == player_id && b.hp > 0.0)
            .flat_map(|b| b.production_queue.iter())
            .filter(|item| item.retail_sbps.as_deref() == Some(sbps))
            .count();
        alive + queued >= 1
    }

    /// Extra rules for a US Forces activation: the post is not standing yet, and the
    /// Battalion Command (`major_dispatched_upgrade_mp`) needs the Lieutenant or the Captain
    /// with that post's mechanized unlock, or both posts (Milestone 57, BUG-126:
    /// [`crate::base::usf_base::usf_major_requirement_met`]).
    pub(crate) fn usf_activation_allowed(&self, player_id: PlayerId, tech: BuildingTech) -> bool {
        let Some((kind, _)) = tech.usf_activated_post() else {
            return true;
        };
        if self.has_structure_placed(player_id, kind) {
            return false;
        }
        if tech == BuildingTech::UsfActivateBattalion {
            return crate::base::usf_base::usf_major_requirement_met(|t| self.has_building_tech(player_id, t));
        }
        true
    }

    /// A finished activation: the post sets up beside the HQ and its officer reports.
    pub(crate) fn raise_usf_post(&mut self, player_id: PlayerId, tech: BuildingTech) {
        let Some((kind, _)) = tech.usf_activated_post() else {
            return;
        };
        let Some((team, hx, hz)) = self
            .players
            .get(player_id as usize)
            .map(|p| (p.team, p.hq_x, p.hq_z))
        else {
            return;
        };
        if self.has_structure_placed(player_id, kind) {
            return;
        }
        let hq_yaw = self
            .buildings
            .iter()
            .find(|b| b.owner == player_id && b.kind == BuildingKind::Hq)
            .map(|b| b.yaw)
            .unwrap_or(0.0);
        let (fx, fz) = (hq_yaw.psin(), hq_yaw.pcos());
        let (rx, rz) = (fz, -fx);
        let hw = self.playable_width * 0.46;
        let hh = self.playable_height * 0.46;
        let at = |side: f32, fwd: f32| {
            (
                (hx + rx * side + fx * fwd).clamp(-hw, hw),
                (hz + rz * side + fz * fwd).clamp(-hh, hh),
            )
        };
        // The post rises on its own base pad (m22 base modules), else beside the HQ.
        let site = self
            .module_pad_for_building(player_id, kind)
            .or_else(|| {
                USF_POST_SLOTS
                    .iter()
                    .map(|&(side, fwd)| at(side, fwd))
                    .find(|&(x, z)| {
                        self.can_place_building(x, z, kind) && !self.nav.is_blocked_world(x, z)
                    })
            })
            .or_else(|| self.base_structure_site(player_id, kind))
            .unwrap_or_else(|| at(-16.0, -10.0));
        // BUG-522 (M85): turned as it stood there from the start.
        let yaw = self
            .base_modules
            .iter()
            .find(|m| m.owner == player_id && (m.x, m.z) == site)
            .map_or(hq_yaw, |m| m.yaw);
        let max_hp = building_max_hp(kind);
        let id = self.next_building_id;
        self.next_building_id += 1;
        self.buildings.push(PlacedBuilding {
            id,
            owner: player_id,
            team,
            kind,
            x: site.0,
            z: site.1,
            yaw,
            hp: max_hp,
            max_hp,
            fire_cooldown: 0.0,
            build_progress: 1.0,
            build_time_secs: 0.0,
            rally_point: None,
            production_queue: Vec::new(),
        });
        self.nav
            .set_obstacle_disc(site.0, site.1, building_obstacle_radius(kind), true);
        let name = tech.label();
        self.note_building_built(player_id, name);
        self.push_ticker(
            site.0,
            site.1,
            format!("{} ESTABLISHED!", name.to_uppercase()),
            TickerKind::Xp,
        );
        self.dispatch_usf_officer(player_id, kind, site.0, site.1);
    }

    // ------------------------------------------------------------------
    // 3. Field upgrades
    // ------------------------------------------------------------------

    /// Whether `sq` stands in supplied territory of its own team.
    pub(crate) fn squad_in_supply(&self, sq: &Squad) -> bool {
        match self.sector_at(sq.x, sq.z) {
            Some(sector) => self.is_sector_supplied(sq.team, sector),
            // A map without territory counts as supplied everywhere.
            None => true,
        }
    }

    // ------------------------------------------------------------------
    // 4. Cancel for a full refund
    // ------------------------------------------------------------------

    fn refund(&mut self, player_id: PlayerId, (mp, mun, fuel): (f32, f32, f32)) {
        if let Some(p) = self.players.get_mut(player_id as usize) {
            p.resources.manpower += mp;
            p.resources.munitions += mun;
            p.resources.fuel += fuel;
        }
    }

    fn hq_pos(&self, player_id: PlayerId) -> (f32, f32) {
        self.players
            .get(player_id as usize)
            .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z))
    }

    /// Stop a running base research and give back everything it cost.
    pub(crate) fn cancel_building_tech(&mut self, player_id: PlayerId, tech: BuildingTech) {
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return;
        };
        if p.faction != tech.faction() {
            return;
        }
        if let Some(ft) = tech.as_faction_tech() {
            if p.faction_tech_research.remove(&ft).is_some() {
                self.refund(player_id, ft.cost());
                let (x, z) = self.hq_pos(player_id);
                self.push_ticker(x, z, "RESEARCH CANCELLED", TickerKind::Bounce);
            }
            return;
        }
        if let Some(upgrade) = tech.as_tech_upgrade() {
            self.cancel_tech_upgrade(player_id, upgrade);
            return;
        }
        if p.building_tech_research.remove(&tech).is_some() {
            self.refund(player_id, tech.cost());
            let (x, z) = self.hq_pos(player_id);
            self.push_ticker(x, z, "RESEARCH CANCELLED", TickerKind::Bounce);
        }
    }

    /// Stop a running HQ research ([`TechUpgrade`]) and give back everything it cost.
    pub(crate) fn cancel_tech_upgrade(&mut self, player_id: PlayerId, upgrade: TechUpgrade) {
        let Some(p) = self.players.get_mut(player_id as usize) else {
            return;
        };
        let cost = upgrade.cost_for_faction(p.faction);
        let was_running = match upgrade.canonical() {
            TechUpgrade::Molotov | TechUpgrade::AtGrenades => {
                let running = p.molotov_research_secs > 0.0 || p.at_grenade_research_secs > 0.0;
                p.molotov_research_secs = 0.0;
                p.at_grenade_research_secs = 0.0;
                running
            }
            TechUpgrade::FieldMedics => std::mem::take(&mut p.medics_research_secs) > 0.0,
            TechUpgrade::BritishPlatoonPost => {
                std::mem::take(&mut p.platoon_post_research_secs) > 0.0
            }
            TechUpgrade::BritishCompanyPost => {
                std::mem::take(&mut p.company_post_research_secs) > 0.0
            }
            TechUpgrade::BritishWeaponRacks => {
                std::mem::take(&mut p.weapon_racks_research_secs) > 0.0
            }
        };
        if was_running {
            self.refund(player_id, cost);
            let (x, z) = self.hq_pos(player_id);
            self.push_ticker(x, z, "RESEARCH CANCELLED", TickerKind::Bounce);
        }
    }

    /// Stop the upgrade `squad_id` is fitting (a [`crate::protocol::SquadUpgrade`] or a
    /// [`CommanderSquadUpgrade`]) and give back what it cost.
    pub(crate) fn cancel_squad_upgrade(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let queued_slots = self.queued_commander_slots(squad_id);
        let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id)
        else {
            return;
        };
        let refund = if let Some(up) = sq.pending_upgrade.take() {
            sq.upgrade_remaining_secs = 0.0;
            sq.upgrade_total_secs = 0.0;
            sq.quad_fifty_install_secs = 0.0;
            sq.pending_upgrade_refund
                .take()
                .unwrap_or_else(|| up.cost())
        } else if let Some((up, _)) = sq.pending_commander_upgrade.take() {
            if up.is_field_upgrade() || crate::commanders::commander_weapon_packages::commander_upgrade_slots(sq, up) > 0 {
                // Milestone 64: the Jaeger packages and Heavy Engineers hold slots too.
                let finished: u8 = sq
                    .commander_upgrades
                    .iter()
                    .map(|&u| {
                        if u.is_field_upgrade() {
                            u.weapon_slots()
                        } else {
                            crate::commanders::commander_weapon_packages::commander_upgrade_slots(sq, u)
                        }
                    })
                    .sum();
                sq.commander_weapon_slots =
                    sq.commander_weapon_slots.min(finished.saturating_add(queued_slots));
                sq.refresh_weapon_slots();
            }
            sq.pending_upgrade_refund
                .take()
                .unwrap_or_else(|| up.cost())
        } else if let Some((stem, _, _)) = self
            .m23
            .squads
            .get_mut(&squad_id)
            .and_then(|st| st.pending_kit_upgrade.take())
        {
            let (x, z) = (sq.x, sq.z);
            let kit_cost = self
                .squads
                .get(&squad_id)
                .and_then(|s| self.squad_kit(s))
                .and_then(|k| k.upgrades.iter().find(|u| u.stem == stem))
                .map(|u| (u.cost_mp, u.cost_mun, u.cost_fuel))
                .unwrap_or((0.0, 0.0, 0.0));
            self.refund(player_id, kit_cost);
            self.recount_weapon_slots(squad_id);
            self.push_ticker(x, z, "UPGRADE CANCELLED", TickerKind::Bounce);
            return;
        } else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        self.refund(player_id, refund);
        self.push_ticker(x, z, "UPGRADE CANCELLED", TickerKind::Bounce);
    }

    // ------------------------------------------------------------------
    // 5. Team-weapon decrew
    // ------------------------------------------------------------------

    /// A crewed team weapon down to its last soldier: the gun drops where it stands as a
    /// neutral recrewable weapon (keeping its army, role and retail squad), the survivor
    /// runs off the map, and the squad counts as wiped (popcap freed).
    pub(crate) fn step_team_weapon_decrew(&mut self) {
        let doomed: Vec<SquadId> = self
            .squads
            .values()
            .filter(|sq| {
                sq.role.is_team_weapon()
                    && sq.models == 1
                    && sq.max_models > 1
                    && sq.garrisoned_in.is_none()
                    && sq.boarded_in.is_none()
            })
            .map(|sq| sq.id)
            .collect();
        for sid in doomed {
            let Some((owner, team, faction, x, z, yaw)) = self
                .squads
                .get(&sid)
                .map(|s| (s.owner, s.team, s.origin_faction, s.x, s.z, s.facing_yaw))
            else {
                continue;
            };
            let (exit_x, exit_z) = self.offmap_entry_point(owner);
            let waypoints = self.nav.find_path_for(x, z, exit_x, exit_z, false);
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.fleeing_crew.push(FleeingCrewman {
                id,
                owner,
                team,
                faction,
                x,
                z,
                yaw,
                exit_x,
                exit_z,
                waypoints,
                remaining_secs: FLEEING_CREW_MAX_SECS,
            });
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.models = 0;
                sq.model_hps.clear();
                sq.current_model_hp = 0.0;
            }
            self.push_ticker(x, z, "WEAPON ABANDONED!", TickerKind::Critical);
            // Drops the gun (with its retail squad) and frees the popcap.
            self.cleanup_dead_squads(vec![sid]);
        }
    }

    fn step_fleeing_crew(&mut self) {
        for c in &mut self.fleeing_crew {
            c.remaining_secs -= SIM_DT;
            let mut budget = FLEEING_CREW_SPEED * SIM_DT;
            while budget > 0.0 {
                let (tx, tz) = c.waypoints.first().copied().unwrap_or((c.exit_x, c.exit_z));
                let (dx, dz) = (tx - c.x, tz - c.z);
                let d = (dx * dx + dz * dz).sqrt();
                if d <= budget {
                    c.x = tx;
                    c.z = tz;
                    budget -= d;
                    if c.waypoints.is_empty() {
                        c.remaining_secs = 0.0;
                        break;
                    }
                    c.waypoints.remove(0);
                } else {
                    c.x += dx / d * budget;
                    c.z += dz / d * budget;
                    c.yaw = dx.patan2(dz);
                    budget = 0.0;
                }
            }
        }
        self.fleeing_crew.retain(|c| c.remaining_secs > 0.0);
    }

    // ------------------------------------------------------------------
    // 6. Prioritize Vehicles
    // ------------------------------------------------------------------

    /// Flip "Prioritize Vehicles" on an AT gun or armoured gun vehicle of `player_id`.
    pub(crate) fn toggle_prioritize_vehicles(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(sq) = self
            .squads
            .get_mut(&squad_id)
            .filter(|s| s.owner == player_id && s.supports_prioritize_vehicles())
        else {
            return;
        };
        sq.prioritize_vehicles = !sq.prioritize_vehicles;
        let (x, z) = (sq.x, sq.z);
        let label = if sq.prioritize_vehicles {
            "PRIORITIZING VEHICLES"
        } else {
            "ENGAGING ALL TARGETS"
        };
        self.push_ticker(x, z, label, TickerKind::Bounce);
    }

    // ------------------------------------------------------------------
    // 7. Rubble
    // ------------------------------------------------------------------

    /// Leave rubble at `(x, z)` and keep its disc blocked for good.
    #[allow(
        clippy::too_many_arguments,
        reason = "flat helper: bundling its inputs into a struct would only move the list"
    )]
    pub(crate) fn add_building_rubble(
        &mut self,
        x: f32,
        z: f32,
        yaw: f32,
        radius: f32,
        faction: Option<Faction>,
        is_world_building: bool,
        defense_id: Option<u32>,
    ) {
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.building_rubbles.push(BuildingRubble {
            id,
            x,
            z,
            yaw,
            radius,
            faction,
            is_world_building,
            defense_id,
        });
        self.nav.set_obstacle_disc(x, z, radius, true);
    }

    /// Rubble for finished weapon emplacements destroyed since the last tick.
    fn rubble_destroyed_emplacements(&mut self) {
        let wrecked: Vec<(u32, f32, f32, f32, Faction, FieldDefenseKind)> = self
            .field_defenses
            .iter()
            .filter(|d| d.destroyed && d.build_progress >= 0.999 && d.kind.is_weapon_emplacement())
            .filter(|d| {
                !self
                    .building_rubbles
                    .iter()
                    .any(|r| r.defense_id == Some(d.id))
            })
            .map(|d| (d.id, d.x, d.z, d.yaw, d.faction, d.kind))
            .collect();
        for (id, x, z, yaw, faction, kind) in wrecked {
            let radius = if kind == FieldDefenseKind::Bunker {
                EMPLACEMENT_RUBBLE_RADIUS_M + 0.6
            } else {
                EMPLACEMENT_RUBBLE_RADIUS_M
            };
            self.add_building_rubble(x, z, yaw, radius, Some(faction), false, Some(id));
        }
    }

    /// Whether `(x, z)` lies on rubble.
    pub fn point_on_rubble(&self, x: f32, z: f32) -> bool {
        self.building_rubbles
            .iter()
            .any(|r| dist_sq(x, z, r.x, r.z) <= r.radius * r.radius)
    }

    // ------------------------------------------------------------------
    // 8. Paradropped team weapons
    // ------------------------------------------------------------------

    /// Send a plane with a US Airborne .50 cal (`role` MachineGun) or 57 mm (AtGun) to
    /// `(x, z)`. Returns the paradrop id.
    pub(crate) fn spawn_paradrop_weapon(
        &mut self,
        player_id: PlayerId,
        role: SquadRole,
        display_name: &str,
        weapon: Option<WeaponStats>,
        x: f32,
        z: f32,
    ) -> u32 {
        let retail_squad = if role == SquadRole::AtGun {
            PARADROP_AT_GUN_SQUAD
        } else {
            PARADROP_HMG_SQUAD
        };
        let weapon = weapon
            .or_else(|| roster_unit(retail_squad).map(|u| self.stats.roster_blueprint(u).weapon));
        let (ex, ez) = self.offmap_entry_point(player_id);
        let plane_yaw = if dist_sq(ex, ez, x, z) > 0.25 {
            (x - ex).patan2(z - ez)
        } else {
            0.0
        };
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        self.paradrop_weapons.push(ParadropWeapon {
            id,
            owner: player_id,
            faction: Faction::UsForces,
            role,
            retail_squad: retail_squad.to_string(),
            x,
            z,
            plane_progress: 0.0,
            fall_remaining: PARADROP_FALL_SECS,
            fall_total: PARADROP_FALL_SECS,
            plane_yaw,
            display_name: display_name.to_string(),
            weapon,
        });
        self.push_ticker(
            x,
            z,
            format!("{} INBOUND!", display_name.to_uppercase()),
            TickerKind::Xp,
        );
        id
    }

    fn step_paradrops(&mut self) {
        let mut landed: Vec<ParadropWeapon> = Vec::new();
        for pw in &mut self.paradrop_weapons {
            let was_released = pw.released();
            pw.plane_progress = (pw.plane_progress + SIM_DT / PARADROP_PLANE_SECS).min(1.0);
            if was_released {
                pw.fall_remaining = (pw.fall_remaining - SIM_DT).max(0.0);
            }
        }
        self.paradrop_weapons.retain(|pw| {
            if pw.released() && pw.fall_remaining <= 0.0 {
                landed.push(pw.clone());
                false
            } else {
                true
            }
        });
        for pw in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.dropped_weapons.push(DroppedWeapon {
                id,
                role: pw.role,
                faction: pw.faction,
                x: pw.x,
                z: pw.z,
                hp: 120.0,
                max_hp: 120.0,
                yaw: pw.plane_yaw,
                display_name: pw.display_name.clone(),
                weapon: pw.weapon.clone(),
                retail_squad: pw.retail_squad.clone(),
            });
            self.push_ticker(pw.x, pw.z, "SUPPLIES LANDED!", TickerKind::Xp);
        }
    }

    // ------------------------------------------------------------------
    // 9. Radio beacons
    // ------------------------------------------------------------------

    /// Seconds before `squad_id` may plant another beacon (0 when ready).
    pub fn radio_beacon_recharge_secs(&self, squad_id: SquadId) -> f32 {
        self.radio_beacons
            .iter()
            .filter(|b| b.planted_by == squad_id)
            .map(|b| {
                let since = self.tick.saturating_sub(b.planted_tick) as f32 * SIM_DT;
                (RADIO_BEACON_RECHARGE_SECS - since).max(0.0)
            })
            .fold(0.0, f32::max)
    }

    /// Whether `squad_id` of `player_id` may plant a radio beacon at `(x, z)` now.
    pub fn can_place_radio_beacon(
        &self,
        player_id: PlayerId,
        squad_id: SquadId,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        sq.owner == player_id
            && sq.models > 0
            && !sq.retreating
            && sq.boarded_in.is_none()
            && is_pathfinder(sq)
            && x.abs() <= hw
            && z.abs() <= hh
            && !self.nav.is_blocked_world(x, z)
            && self.radio_beacon_recharge_secs(squad_id) <= 0.0
            && !self.beacon_limit_reached(player_id)
    }

    /// Pathfinders walk to `(x, z)` and plant a radio beacon there (6 s). An army holds at
    /// most [`crate::abilities::radio_beacons::MAX_BEACONS_PER_PLAYER`] beacons; a fourth order is refused with
    /// [`crate::abilities::radio_beacons::BEACON_LIMIT_MESSAGE`] (BUG-259, retail: no replacement).
    pub(crate) fn place_radio_beacon(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        x: f32,
        z: f32,
    ) {
        if self
            .squads
            .get(&squad_id)
            .is_some_and(|s| s.owner == player_id)
            && self.refuse_beacon_at_cap(player_id, squad_id)
        {
            return;
        }
        if !self.can_place_radio_beacon(player_id, squad_id, x, z) {
            return;
        }
        let Some((team, sx, sz)) = self.squads.get(&squad_id).map(|s| (s.team, s.x, s.z)) else {
            return;
        };
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let yaw = if dist_sq(sx, sz, x, z) > 0.25 {
            (x - sx).patan2(z - sz)
        } else {
            0.0
        };
        self.radio_beacons.push(RadioBeacon {
            id,
            owner: player_id,
            team,
            x,
            z,
            yaw,
            hp: RADIO_BEACON_HP,
            max_hp: RADIO_BEACON_HP,
            built_progress: 0.0,
            revealed: false,
            planted_by: squad_id,
            planted_tick: self.tick,
        });
        if dist_sq(sx, sz, x, z) > RADIO_BEACON_PLANT_RANGE_M * RADIO_BEACON_PLANT_RANGE_M {
            let path = self.nav.find_path_for(sx, sz, x, z, false);
            if let Some(sq) = self.squads.get_mut(&squad_id) {
                sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
                sq.target_pos = sq.waypoints.first().copied();
                sq.capturing_point = None;
            }
        }
    }

    /// Whether `beacon_id` shows for `team`: always for its own team, for enemies only while
    /// one of them stands within the camouflage detection radius.
    pub fn radio_beacon_visible_to_team(&self, beacon_id: u32, team: TeamId) -> bool {
        self.radio_beacons
            .iter()
            .any(|b| b.id == beacon_id && (b.team == team || b.revealed))
    }

    /// Damage a radio beacon (destroyed at 0 HP).
    pub fn damage_radio_beacon(&mut self, beacon_id: u32, dmg: f32) {
        if let Some(b) = self.radio_beacons.iter_mut().find(|b| b.id == beacon_id) {
            b.hp = (b.hp - dmg.max(0.0)).max(0.0);
        }
    }

    fn step_radio_beacons(&mut self) {
        if self.radio_beacons.is_empty() {
            return;
        }
        let planters: Vec<(SquadId, f32, f32, bool)> = self
            .radio_beacons
            .iter()
            .map(|b| {
                let near = self.squads.get(&b.planted_by).is_some_and(|s| {
                    s.models > 0
                        && dist_sq(s.x, s.z, b.x, b.z) <= (RADIO_BEACON_PLANT_RANGE_M + 1.5).powi(2)
                });
                let alive = self.squads.get(&b.planted_by).is_some_and(|s| s.models > 0);
                (b.planted_by, if near { 1.0 } else { 0.0 }, 0.0, alive)
            })
            .collect();
        let r2 = RADIO_BEACON_DETECTION_RADIUS_M * RADIO_BEACON_DETECTION_RADIUS_M;
        let sweep_r2 = crate::MINE_SWEEP_RADIUS
            .max(RADIO_BEACON_DETECTION_RADIUS_M)
            .powi(2);
        let mut destroyed: Vec<(f32, f32)> = Vec::new();
        for (b, &(_, near, _, alive)) in self.radio_beacons.iter_mut().zip(&planters) {
            if b.built_progress < 1.0 {
                if !alive {
                    b.hp = 0.0;
                } else if near > 0.0 {
                    b.built_progress =
                        (b.built_progress + SIM_DT / RADIO_BEACON_BUILD_SECS).min(1.0);
                }
            }
            // Enemies inside the detection radius see it, and shoot it once it is up.
            let mut dps = 0.0;
            let mut seen = false;
            for s in self.squads.values() {
                if s.team == b.team || s.models == 0 || s.boarded_in.is_some() {
                    continue;
                }
                let d2 = dist_sq(s.x, s.z, b.x, b.z);
                if s.has_minesweeper && d2 <= sweep_r2 {
                    seen = true;
                }
                if d2 <= r2 {
                    seen = true;
                    if !s.retreating && s.weapon.damage > 0.0 {
                        dps += s.weapon.damage * s.models as f32 / s.weapon.cooldown_secs.max(0.3)
                            * 0.5;
                    }
                }
            }
            b.revealed = seen;
            if seen {
                b.hp = (b.hp - dps * SIM_DT).max(0.0);
            }
            if b.hp <= 0.0 && b.built_progress >= 1.0 {
                destroyed.push((b.x, b.z));
            }
        }
        self.radio_beacons.retain(|b| b.hp > 0.0);
        for (x, z) in destroyed {
            self.push_ticker(x, z, "RADIO BEACON DESTROYED", TickerKind::Critical);
        }
    }

    /// Whether `sq` may reinforce where it stands: a base building or transport
    /// ([`SimWorld::can_reinforce_at`]), or, for Pathfinders and Paratroopers, a working
    /// radio beacon of their own army within [`RADIO_BEACON_REINFORCE_RADIUS_M`].
    pub fn can_reinforce_squad_at(&self, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        self.can_reinforce_at(sq.owner, sq.x, sq.z) || self.radio_beacon_reinforces(sq)
    }

    pub(crate) fn radio_beacon_reinforces(&self, sq: &Squad) -> bool {
        let r2 = RADIO_BEACON_REINFORCE_RADIUS_M * RADIO_BEACON_REINFORCE_RADIUS_M;
        is_airborne_squad(sq)
            && self
                .radio_beacons
                .iter()
                .any(|b| b.owner == sq.owner && b.is_built() && dist_sq(b.x, b.z, sq.x, sq.z) <= r2)
    }

    // ------------------------------------------------------------------
    // 10. Fog-of-war linger
    // ------------------------------------------------------------------

    /// Lift fog for `team` around `(x, z)` for [`FOW_LINGER_SECS`].
    pub fn add_fow_linger(&mut self, team: TeamId, x: f32, z: f32, radius: f32) {
        if radius <= 0.0 {
            return;
        }
        if self.fow_lingers.len() >= FOW_LINGER_CAP {
            self.fow_lingers.remove(0);
        }
        self.fow_lingers.push(FowLinger {
            team,
            x,
            z,
            radius,
            remaining_secs: FOW_LINGER_SECS,
        });
    }

    /// A blast at `(x, z)`: both teams glimpse it, and a radio beacon in it takes damage.
    pub(crate) fn note_detonation(&mut self, x: f32, z: f32, radius: f32, damage: f32) {
        // Explosions (mortars, rockets, artillery, grenades, Molotovs) light up neither the
        // target nor the shooter: indirect fire stays hidden in the fog (JD's rule).
        if damage > 0.0 && radius > 0.0 {
            for b in &mut self.radio_beacons {
                let d2 = dist_sq(x, z, b.x, b.z);
                if d2 <= radius * radius {
                    let falloff = 1.0 - (d2.sqrt() / radius) * 0.5;
                    b.hp = (b.hp - damage * falloff).max(0.0);
                }
            }
        }
    }

    /// Whether a linger bubble or a working radio beacon of `team` lifts the fog at
    /// `(x, z)`. Camouflaged targets are not revealed this way.
    pub fn retail_reveal_at(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.fow_lingers
            .iter()
            .any(|l| l.team == team && dist_sq(l.x, l.z, x, z) <= l.radius * l.radius)
            || self.radio_beacons.iter().any(|b| {
                b.team == team
                    && b.is_built()
                    && dist_sq(b.x, b.z, x, z)
                        <= RADIO_BEACON_SIGHT_RADIUS_M * RADIO_BEACON_SIGHT_RADIUS_M
            })
    }

    /// Whether `team` sees the ground at `(x, z)`: its squads' sight, its HQs, recon
    /// reveals, linger bubbles and radio beacons.
    /// Ground sight (squads, HQs, linger bubbles, beacons) stops at hedges, groves, tall
    /// walls and houses ([`SimWorld::terrain_blocks_sight`], BUG-286); recon from the air
    /// does not.
    ///
    /// Milestone 55 (BUG-100): the single fog-of-war test. Squad and HQ sight stop at smoke
    /// as well as at intact heavy hedgerows, and [`Self::is_squad_visible_to_team`] uses
    /// exactly this for any squad that is not camouflaged or giving itself away by firing.
    pub fn is_point_visible_to_team(&self, team: TeamId, x: f32, z: f32) -> bool {
        let squads = self
            .squads
            .values()
            .any(|s| s.team == team && self.squad_sees_point(s, x, z));
        squads
            || self.players.iter().any(|p| {
                p.team == team
                    && dist_sq(p.hq_x, p.hq_z, x, z) <= crate::HQ_VISION_M * crate::HQ_VISION_M
                    && !self.line_blocked_by_smoke(p.hq_x, p.hq_z, x, z)
                    && !self.terrain_blocks_sight(p.hq_x, p.hq_z, x, z)
            })
            || self
                .recon_reveals
                .iter()
                .any(|r| r.team == team && dist_sq(r.x, r.z, x, z) <= r.radius * r.radius)
            || self.retail_reveal_with_los(team, x, z)
            || self.static_vision_reaches(team, x, z)
    }

    /// [`Self::retail_reveal_at`] for ground sight: a linger bubble or radio beacon only
    /// reveals `(x, z)` when no intact heavy hedgerow stands between it and the point.
    pub fn retail_reveal_with_los(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.fow_lingers.iter().any(|l| {
            l.team == team
                && dist_sq(l.x, l.z, x, z) <= l.radius * l.radius
                && !self.terrain_blocks_sight(l.x, l.z, x, z)
        }) || self.radio_beacons.iter().any(|b| {
            b.team == team
                && b.is_built()
                && dist_sq(b.x, b.z, x, z)
                    <= RADIO_BEACON_SIGHT_RADIUS_M * RADIO_BEACON_SIGHT_RADIUS_M
                && !self.terrain_blocks_sight(b.x, b.z, x, z)
        })
    }

    fn step_fow_lingers(&mut self) {
        for l in &mut self.fow_lingers {
            l.remaining_secs -= SIM_DT;
        }
        self.fow_lingers.retain(|l| l.remaining_secs > 0.0);
        if !self.tick.is_multiple_of(FOW_TRAIL_INTERVAL_TICKS) {
            return;
        }
        let trail: Vec<(TeamId, f32, f32, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.boarded_in.is_none()
                    && s.garrisoned_in.is_none()
                    && s.cur_speed >= FOW_TRAIL_MIN_SPEED
            })
            .map(|s| (s.team, s.x, s.z, s.vision_radius))
            .collect();
        for (team, x, z, r) in trail {
            self.add_fow_linger(team, x, z, r);
        }
    }

    /// Recon that is about to expire leaves a linger bubble behind it.
    pub(crate) fn linger_expiring_recon(&mut self) {
        let expiring: Vec<(TeamId, f32, f32, f32)> = self
            .recon_reveals
            .iter()
            .filter(|r| r.remaining_secs <= 0.0)
            .map(|r| (r.team, r.x, r.z, r.radius))
            .collect();
        for (team, x, z, r) in expiring {
            self.add_fow_linger(team, x, z, r);
        }
    }

    // ------------------------------------------------------------------
    // Per tick and hash
    // ------------------------------------------------------------------

    /// Per tick (after [`SimWorld::step_team_weapon_decrew`]): fleeing crews, paradrops, radio beacons, emplacement rubble, fog
    /// linger, and the refunds of finished upgrades.
    pub(crate) fn step_retail_mechanics(&mut self) {
        self.step_fleeing_crew();
        self.step_paradrops();
        self.step_radio_beacons();
        self.step_beacon_scuttles();
        self.rubble_destroyed_emplacements();
        self.step_fow_lingers();
        for sq in self.squads.values_mut() {
            if sq.pending_upgrade.is_none() && sq.pending_commander_upgrade.is_none() {
                sq.pending_upgrade_refund = None;
            }
        }
    }

    /// Mix the wave-2 state into [`SimWorld::state_hash`].
    pub(crate) fn hash_retail_mechanics(&self, h: &mut u64) {
        for sq in self.squads.values() {
            mix(h, sq.id as u64);
            mix(
                h,
                u64::from(sq.prioritize_vehicles) | (u64::from(sq.commander_weapon_slots) << 1),
            );
            let (mp, mun, fuel) = sq.pending_upgrade_refund.unwrap_or((-1.0, -1.0, -1.0));
            mix(h, mp.to_bits() as u64 | (mun.to_bits() as u64) << 32);
            mix(h, fuel.to_bits() as u64);
            mix(
                h,
                sq.pending_commander_upgrade.map_or(u64::MAX, |(u, left)| {
                    u as u8 as u64 | (left.to_bits() as u64) << 8
                }),
            );
        }
        for r in &self.building_rubbles {
            mix(h, r.id as u64);
            mix(h, r.x.to_bits() as u64 | (r.z.to_bits() as u64) << 32);
            mix(
                h,
                r.radius.to_bits() as u64 | (r.yaw.to_bits() as u64) << 32,
            );
            mix(
                h,
                u64::from(r.is_world_building) | r.defense_id.map_or(0, |d| u64::from(d) << 1),
            );
        }
        for p in &self.paradrop_weapons {
            mix(h, p.id as u64);
            mix(h, p.owner as u64 | (p.role as u8 as u64) << 8);
            mix(h, p.x.to_bits() as u64 | (p.z.to_bits() as u64) << 32);
            mix(
                h,
                p.plane_progress.to_bits() as u64 | (p.fall_remaining.to_bits() as u64) << 32,
            );
        }
        for b in &self.radio_beacons {
            mix(h, b.id as u64);
            mix(h, b.x.to_bits() as u64 | (b.z.to_bits() as u64) << 32);
            mix(
                h,
                b.hp.to_bits() as u64 | (b.built_progress.to_bits() as u64) << 32,
            );
            mix(h, u64::from(b.revealed) | (b.planted_by as u64) << 1);
            mix(h, b.planted_tick);
        }
        for c in &self.fleeing_crew {
            mix(h, c.id as u64);
            mix(h, c.x.to_bits() as u64 | (c.z.to_bits() as u64) << 32);
            mix(h, c.remaining_secs.to_bits() as u64);
        }
        for l in &self.fow_lingers {
            mix(h, l.team as u64);
            mix(h, l.x.to_bits() as u64 | (l.z.to_bits() as u64) << 32);
            mix(
                h,
                l.radius.to_bits() as u64 | (l.remaining_secs.to_bits() as u64) << 32,
            );
        }
        for d in &self.dropped_weapons {
            mix(h, d.id as u64);
            mix(h, crate::fnv1a(d.retail_squad.as_bytes()));
        }
    }
}

/// The field upgrade's weapon change on the squad; the ticker text. `single` is the
/// one-slot M1919A6 (`paratrooper_m1919a6_lmg_1_mp`).
pub(crate) fn apply_field_upgrade(sq: &mut Squad, upgrade: CommanderSquadUpgrade) -> &'static str {
    let single = sq.commander_weapon_slots <= 1;
    let w = &mut sq.weapon;
    match upgrade {
        CommanderSquadUpgrade::CaptainBar => {
            // `lieutenant_bar_mp`: one BAR (`riflemen_bar_30_06_light_machine_gun_mp`).
            crate::push_slot_weapon(
                sq,
                "riflemen_bar_30_06_light_machine_gun_mp",
                1,
                None,
                Some(upgrade),
            );
            "M1918A2 BAR"
        }
        CommanderSquadUpgrade::LieutenantBazooka => {
            // `captain_bazooka_upgrade_mp`: one M9 bazooka.
            crate::push_slot_weapon(sq, "m9_bazooka_mp", 1, None, Some(upgrade));
            "M9 BAZOOKA"
        }
        CommanderSquadUpgrade::ParatrooperBazooka => {
            // `paratrooper_bazooka_upgrade_mp`: two `m9_bazooka_paratrooper_mp`.
            crate::push_slot_weapon(sq, "m9_bazooka_paratrooper_mp", 2, None, Some(upgrade));
            "M9 BAZOOKAS"
        }
        CommanderSquadUpgrade::ParatrooperM1919 => {
            // `paratrooper_m1919a6_lmg_mp` adds two M1919A6s, `_lmg_1_mp` one.
            let carriers = if single { 1 } else { 2 };
            crate::push_slot_weapon(
                sq,
                "paratrooper_m1919a6_lmg_moving_mp",
                carriers,
                None,
                Some(upgrade),
            );
            if single {
                "M1919A6 LMG"
            } else {
                "M1919A6 LMGS"
            }
        }
        CommanderSquadUpgrade::ParatrooperThompson => {
            w.name = "M1A1 Thompson SMGs".to_string();
            w.acc_near *= 1.5;
            w.acc_far *= 0.75;
            w.cooldown_secs *= 0.6;
            w.moving_acc_mult = w.moving_acc_mult.max(0.8);
            "THOMPSON SMGS"
        }
        _ => "UPGRADE FITTED",
    }
}
