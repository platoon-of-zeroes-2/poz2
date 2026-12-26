//! Aircraft hit points, anti-aircraft fire and plane crashes.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::*;
use crate::construction::retail_constructions::ConstructionRuntime;

/// `stuka_smoke_bomb_mp` `health_ext/hitpoints`.
pub const AIRCRAFT_HP: f32 = 1000.0;
/// `stuka_plane_crash_mp` `weapon_bag/damage/max`.
pub const PLANE_CRASH_DAMAGE: f32 = 240.0;
/// `stuka_plane_crash_mp` `area_effect/area_info/radius`.
pub const PLANE_CRASH_RADIUS_M: f32 = 6.0;
/// `stuka_plane_crash_mp` `damage_friendly`: the plane's own side takes this share.
pub const PLANE_CRASH_FRIENDLY_MULT: f32 = 0.025;
/// Impact pit: radius and depth (m). Heavy cover.
pub const PLANE_CRASH_PIT_RADIUS_M: f32 = 6.0;
pub const PLANE_CRASH_PIT_DEPTH_M: f32 = 1.6;
/// Seconds a crash site keeps smoking.
pub const PLANE_CRASH_SMOKE_SECS: f32 = 45.0;
/// `flight_ext/crash_fall_rate` 40 from `preferred_height` 60: the plane glides about 1.5 s
/// along its track before it hits the ground.
pub const PLANE_CRASH_GLIDE_SECS: f32 = 1.5;
/// Crash sites kept for the renderer.
pub const MAX_PLANE_CRASHES: usize = 16;
/// Flak emplacement damage per second against aircraft: one `flak_emplacement_20mm` cycle
/// (2.25 s at 3 rounds/s, 20 damage) every 5.75 s.
pub const FLAK_EMPLACEMENT_AA_DPS: f32 = 2.25 * 3.0 * 20.0 / 5.75;
/// Damage per second an anti-aircraft vehicle (quad .50, Ostwind, flak half-track) puts into
/// an aircraft in range.
pub const AA_VEHICLE_DPS: f32 = 30.0;
/// Ground distance within which anti-aircraft fire reaches a plane (m): the flak
/// emplacement's 40 m.
pub const AA_RANGE_M: f32 = 40.0;

/// OKW Schwerer Panzer Headquarters flak against aircraft, the live
/// `base_building_flak_20mm_flak38_aa_mp`: the ground gun's 40 damage at its rate of fire.
pub const OKW_HQ_FLAK_AA_DPS: f32 = 40.0 / OKW_HQ_FLAK_COOLDOWN_SECS;
/// Weapon stem of the headquarters' anti-aircraft shots.
pub const OKW_HQ_FLAK_AA_STEM: &str = "base_building_flak_20mm_flak38_aa_mp";
/// Weapon stem of the buildable flak emplacement's shots.
pub const FLAK_EMPLACEMENT_STEM: &str = "flak_emplacement_20mm";

/// One tick of a gun's fire at an aircraft. Kept apart from [`SimWorld::last_shots`]: the
/// rounds go up at the plane, not at the ground under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AntiAircraftShot {
    pub from: (f32, f32),
    /// The plane fired at ([`ActiveAircraft::id`]) and where it is.
    pub aircraft_id: u32,
    pub to: (f32, f32),
    pub team: TeamId,
    /// The squad firing; `None` for a building or an emplacement.
    pub squad_id: Option<SquadId>,
    pub weapon_stem: crate::combat::weapon_stem::WeaponStem,
}

/// A shot-down aircraft's crash site: wreckage smoking in a Heavy-cover impact pit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaneCrashSite {
    pub id: u32,
    pub x: f32,
    pub z: f32,
    /// The plane's heading as it hit (`atan2(dx, dz)`).
    pub yaw: f32,
    pub remaining_smoke_secs: f32,
    /// Display name of the run it flew.
    pub name: String,
    /// The [`crate::ShellCrater::id`] of its impact pit.
    pub crater_id: Option<u32>,
}

impl SimWorld {
    // ---- 7. aircraft, crash pits -------------------------------------------------------

    /// Hit points left on aircraft `id` ([`AIRCRAFT_HP`] until it takes fire).
    pub fn aircraft_hp(&self, aircraft_id: u32) -> f32 {
        self.m42
            .aircraft_hp
            .get(&aircraft_id)
            .copied()
            .unwrap_or(AIRCRAFT_HP)
    }

    /// Damage aircraft `aircraft_id` (credit to `by`); returns the crash site when the hit
    /// brings it down.
    pub fn damage_aircraft(
        &mut self,
        aircraft_id: u32,
        dmg: f32,
        by: Option<PlayerId>,
    ) -> Option<PlaneCrashSite> {
        if dmg <= 0.0 || !self.active_aircraft.iter().any(|a| a.id == aircraft_id) {
            return None;
        }
        let hp = self.aircraft_hp(aircraft_id) - dmg;
        self.m42.aircraft_hp.insert(aircraft_id, hp);
        if let Some(p) = by {
            self.m42.aircraft_last_hit.insert(aircraft_id, p);
        }
        if hp <= 0.0 {
            self.shoot_down_aircraft(aircraft_id)
        } else {
            None
        }
    }

    /// Bring aircraft `aircraft_id` down: it glides [`PLANE_CRASH_GLIDE_SECS`] along its
    /// track, hits the ground with the retail `stuka_plane_crash_mp` blast, digs a deep
    /// Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].
    pub fn shoot_down_aircraft(&mut self, aircraft_id: u32) -> Option<PlaneCrashSite> {
        let idx = self
            .active_aircraft
            .iter()
            .position(|a| a.id == aircraft_id)?;
        let plane = self.active_aircraft.remove(idx);
        self.m42.aircraft_hp.remove(&aircraft_id);
        let credit = self.m42.aircraft_last_hit.remove(&aircraft_id);
        let glide = plane.speed_mps * PLANE_CRASH_GLIDE_SECS;
        let (hw, hh) = (
            self.playable_width * 0.5 - 4.0,
            self.playable_height * 0.5 - 4.0,
        );
        let x = (plane.x + plane.yaw.sin() * glide).clamp(-hw, hw);
        let z = (plane.z + plane.yaw.cos() * glide).clamp(-hh, hh);
        // The crash blast: full damage at the centre, 0.15 at 3 m, 0.05 at 4.5 m.
        let shooter = credit.unwrap_or_else(|| {
            self.players
                .iter()
                .find(|p| p.team != plane.team)
                .map_or(plane.owner, |p| p.id)
        });
        let source =
            DamageSource::labeled(shooter, "Plane Crash", SquadRole::RocketArtillery, false);
        let aoe = stats::AoeProfile {
            near_frac: 0.0,
            mid_frac: 3.0 / PLANE_CRASH_RADIUS_M,
            far_frac: 4.5 / PLANE_CRASH_RADIUS_M,
            mid_mult: 0.15,
            far_mult: 0.05,
            max_members: -1,
            near_mult: 1.0,
        };
        let r2 = PLANE_CRASH_RADIUS_M * PLANE_CRASH_RADIUS_M;
        let hits: Vec<(SquadId, bool, bool)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.boarded_in.is_none() && dist_sq(s.x, s.z, x, z) <= r2)
            .map(|s| (s.id, s.role.is_vehicle(), s.team == plane.team))
            .collect();
        let mut dead = Vec::new();
        for (sid, vehicle, friendly) in hits {
            let dmg = PLANE_CRASH_DAMAGE
                * if friendly {
                    PLANE_CRASH_FRIENDLY_MULT
                } else {
                    1.0
                };
            let wiped = if vehicle {
                self.hurt_and_record(sid, dmg, &source)
            } else {
                self.blast_and_record(sid, x, z, PLANE_CRASH_RADIUS_M, dmg, &aoe, &source)
            };
            if wiped {
                dead.push(sid);
            }
        }
        self.cleanup_dead_squads(dead);
        self.add_crater(
            x,
            z,
            PLANE_CRASH_PIT_RADIUS_M,
            PLANE_CRASH_PIT_DEPTH_M,
            true,
        );
        let crater_id = self
            .craters
            .iter()
            .filter(|c| c.heavy_cover && dist_sq(c.x, c.z, x, z) <= 4.0)
            .map(|c| c.id)
            .next_back();
        let boom = ExplosionEvent {
            x,
            z,
            radius: PLANE_CRASH_RADIUS_M,
            remaining_secs: 1.2,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        let id = self.m42.next_crash_id;
        self.m42.next_crash_id += 1;
        let site = PlaneCrashSite {
            id,
            x,
            z,
            yaw: plane.yaw,
            remaining_smoke_secs: PLANE_CRASH_SMOKE_SECS,
            name: plane.name.clone(),
            crater_id,
        };
        self.plane_crashes.push(site.clone());
        while self.plane_crashes.len() > MAX_PLANE_CRASHES {
            self.plane_crashes.remove(0);
        }
        self.push_ticker(
            x,
            z,
            format!("{} SHOT DOWN!", plane.name.to_uppercase()),
            TickerKind::Critical,
        );
        Some(site)
    }

    /// Whether `sq` is an anti-aircraft vehicle or team that can shoot at planes.
    pub fn squad_fires_anti_aircraft(sq: &Squad) -> bool {
        if sq.models == 0 || sq.abandoned_vehicle || sq.retreating || sq.boarded_in.is_some() {
            return false;
        }
        if sq.has_quad_fifty {
            return true;
        }
        let rs = sq.retail_squad.as_str();
        [
            "ostwind",
            "251_17",
            "m15a1",
            "centaur",
            "bofors",
            "_quad",
            "quad_50",
            "quad_fifty",
            "flak",
            "zsu",
            "m16_",
        ]
        .iter()
        .any(|k| rs.contains(k))
    }

    /// This tick's fire at aircraft, gun by gun (empty when nothing flies in reach).
    pub fn anti_aircraft_shots(&self) -> &[AntiAircraftShot] {
        &self.m42.aa_shots
    }

    /// Per tick: every gun that can reach an enemy aircraft fires at the nearest one (flak
    /// emplacements, the OKW Schwerer Panzer Headquarters and anti-aircraft vehicles), all
    /// round and whatever its orders. Its fire at the ground goes on beside it.
    pub(crate) fn m42_step_anti_aircraft(&mut self) {
        self.m42.aa_shots.clear();
        if self.active_aircraft.is_empty() {
            return;
        }
        let stem = crate::combat::weapon_stem::WeaponStem::new;
        // (position, range, damage per second, side, owner, squad, weapon)
        let mut guns = Vec::new();
        for d in &self.field_defenses {
            let flak = self
                .retail_placed
                .get(&d.id)
                .is_some_and(|p| p.runtime == ConstructionRuntime::Flak);
            if flak && !d.destroyed && d.build_progress >= 0.999 {
                guns.push((
                    (d.x, d.z),
                    AA_RANGE_M,
                    FLAK_EMPLACEMENT_AA_DPS,
                    d.team,
                    d.owner,
                    None,
                    stem(FLAK_EMPLACEMENT_STEM),
                ));
            }
        }
        for b in &self.buildings {
            if self.okw_flak_headquarters(b) {
                guns.push((
                    (b.x, b.z),
                    OKW_HQ_FLAK_RANGE_M,
                    OKW_HQ_FLAK_AA_DPS,
                    b.team,
                    b.owner,
                    None,
                    stem(OKW_HQ_FLAK_AA_STEM),
                ));
            }
        }
        for s in self.squads.values() {
            if Self::squad_fires_anti_aircraft(s) {
                guns.push((
                    (s.x, s.z),
                    AA_RANGE_M,
                    AA_VEHICLE_DPS,
                    s.team,
                    s.owner,
                    Some(s.id),
                    crate::combat::weapon_stem::shot_stem(&s.weapon),
                ));
            }
        }
        for (from, range, dps, team, owner, squad_id, weapon_stem) in guns {
            let nearest = self
                .active_aircraft
                .iter()
                .filter(|a| a.team != team)
                .map(|a| (dist_sq(from.0, from.1, a.x, a.z), a.id, (a.x, a.z)))
                .filter(|(d2, ..)| *d2 <= range * range)
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let Some((_, aircraft_id, to)) = nearest else {
                continue;
            };
            self.m42.aa_shots.push(AntiAircraftShot {
                from,
                aircraft_id,
                to,
                team,
                squad_id,
                weapon_stem,
            });
            // A turret with nothing to shoot at on the ground follows the plane.
            if let Some(sq) = squad_id.and_then(|id| self.squads.get_mut(&id))
                && sq.role.is_vehicle()
                && sq.firing_reveal_ticks == 0
                && crate::vehicle_arcs::main_gun_half_arc_deg(sq).is_none()
            {
                crate::vehicles::vehicle_facing::aim_vehicle_gun(
                    sq,
                    (to.0 - from.0).atan2(to.1 - from.1),
                );
            }
            self.damage_aircraft(aircraft_id, dps * SIM_DT, Some(owner));
        }
    }

    /// Whether `b` is a standing OKW Schwerer Panzer Headquarters, whose 2 cm flak on the
    /// roof is armed from the moment it has deployed (retail gates it behind no upgrade).
    pub fn okw_flak_headquarters(&self, b: &PlacedBuilding) -> bool {
        b.kind == BuildingKind::MotorPool
            && b.hp > 0.0
            && b.is_complete()
            && self
                .players
                .get(b.owner as usize)
                .is_some_and(|p| p.faction == Faction::Okw)
    }

    pub(crate) fn m42_step_plane_crashes(&mut self) {
        for c in &mut self.plane_crashes {
            c.remaining_smoke_secs = (c.remaining_smoke_secs - SIM_DT).max(0.0);
        }
    }
}
