//! Aircraft hit points, anti-aircraft fire and plane crashes.
//!
//! In retail an anti-aircraft round never gets through an aircraft (its armor is 1000 against
//! penetrations of 20 to 60) and so takes none of its 1000 hit points. What brings planes down
//! is the critical every such round may cause (`critical_combo` against `aircraft`:
//! `vehicle_destroy`), so a gun has a chance a round, not a rate of damage: [`AaGun`]. The guns
//! fire at every plane there is ([`SimWorld::aircraft_in_flight`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::*;
use crate::commanders::aircraft_in_flight::AircraftInFlight;
use crate::construction::retail_constructions::ConstructionRuntime;

/// `stuka_smoke_bomb_mp` `health_ext/hitpoints`.
pub const AIRCRAFT_HP: f32 = 1000.0;
/// `stuka_plane_crash_mp` `weapon_bag/damage/max`.
pub const PLANE_CRASH_DAMAGE: f32 = 240.0;
/// `stuka_plane_crash_mp` `area_effect/area_info/radius`.
pub const PLANE_CRASH_RADIUS_M: f32 = 6.0;
/// `stuka_plane_crash_mp` `damage_friendly`: the plane's own side takes this share.
pub const PLANE_CRASH_FRIENDLY_MULT: f32 = 0.025;
/// Impact pit: radius and depth (m). Heavy cover. The depth is that of the plane that
/// digs deepest, `stuka_fragementation_bomb_mp`: `terrain_hit/deformation/vertical_scale` 0.001
/// on `crater.tga`. (Most planes have 0 and dig nothing at all.)
pub const PLANE_CRASH_PIT_RADIUS_M: f32 = 5.5;
pub const PLANE_CRASH_PIT_DEPTH_M: f32 = 0.12;
/// Seconds a crash site keeps smoking.
pub const PLANE_CRASH_SMOKE_SECS: f32 = 45.0;
/// `flight_ext/crash_fall_rate` 40 from `preferred_height` 60: the plane glides about 1.5 s
/// along its track before it hits the ground.
pub const PLANE_CRASH_GLIDE_SECS: f32 = 1.5;
/// Crash sites kept for the renderer.
pub const MAX_PLANE_CRASHES: usize = 16;
/// Ground distance within which the buildable flak emplacement reaches a plane (m).
pub const AA_RANGE_M: f32 = 40.0;
/// Hit points a second any gun that fires at an aircraft wears off it: splinters. This build's
/// own; what counts is [`AaGun::kills_per_sec`].
pub const AA_SPLINTER_DPS: f32 = 30.0;

/// An anti-aircraft gun against planes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AaGun {
    /// `weapon_bag/range/max` (m).
    pub range_m: f32,
    /// Rounds a second over a whole burst, reload and cooldown included, times the chance of a
    /// round to destroy an aircraft.
    pub kills_per_sec: f32,
}

const fn aa(range_m: f32, rounds_per_sec: f32, destroys: f32) -> AaGun {
    AaGun {
        range_m,
        kills_per_sec: rounds_per_sec * destroys,
    }
}

/// `ostwind_flakpanzer_37mm_gun_mp`; at veterancy 2 `ostwind` destroys with 40% of its rounds.
pub const OSTWIND_AA: AaGun = aa(40.0, 0.841, 0.24);
pub const OSTWIND_VET2_AA: AaGun = aa(40.0, 0.841, 0.40);
/// Sd.Kfz. 251/17 2 cm flak.
pub const FLAK_HALFTRACK_AA: AaGun = aa(45.0, 1.023, 0.17);
/// `flak_emplacement_20mm`.
pub const FLAK_EMPLACEMENT_AA: AaGun = aa(AA_RANGE_M, 1.023, 0.17);
/// `base_building_flak_20mm_flak38_aa_mp` of the OKW Schwerer Panzer Headquarters.
pub const OKW_HQ_FLAK_AA: AaGun = aa(OKW_HQ_FLAK_RANGE_M, 0.766, 0.07);
/// M15A1: the 37 mm (0.832 rounds/s, 30%) and its two .50 cal (2.87 rounds/s each, 8%).
pub const M15A1_AA: AaGun = aa(45.0, 0.832 + 2.0 * 2.87 * 0.08 / 0.30, 0.30);
/// Standing still, the M15A1 reaches as far as in retail's anti-aircraft mode (range x1.5 of
/// its 40 m gun), which this build has no button for.
pub const M15A1_HALTED_RANGE_M: f32 = 60.0;
/// Centaur: its anti-aircraft weapon reaches 50 m.
pub const CENTAUR_AA: AaGun = aa(50.0, 2.03, 0.16);
/// M5 and M16 quad .50 cal.
pub const QUAD_FIFTY_AA: AaGun = aa(45.0, 7.6, 0.05);
/// Bofors 40 mm emplacement.
pub const BOFORS_AA: AaGun = aa(45.0, 1.576, 0.15);

/// Weapon stem of the headquarters' anti-aircraft shots.
pub const OKW_HQ_FLAK_AA_STEM: &str = "base_building_flak_20mm_flak38_aa_mp";
/// Weapon stem of the Bofors emplacement's shots.
pub const BOFORS_AA_STEM: &str = "brit_bofors_40mm_autocannon_mp";
/// Weapon stem of the buildable flak emplacement's shots.
pub const FLAK_EMPLACEMENT_STEM: &str = "flak_emplacement_20mm";

/// One tick of a gun's fire at an aircraft. Kept apart from [`SimWorld::last_shots`]: the
/// rounds go up at the plane, not at the ground under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AntiAircraftShot {
    pub from: (f32, f32),
    /// The plane fired at ([`AircraftInFlight::id`]) and where it is.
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
        if dmg <= 0.0 || !self.aircraft_in_flight().iter().any(|a| a.id == aircraft_id) {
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

    /// The crash site of plane `aircraft_id`, once it was shot down (while the site is kept).
    pub fn plane_crash_of(&self, aircraft_id: u32) -> Option<&PlaneCrashSite> {
        self.plane_crashes
            .iter()
            .find(|c| self.m42.crash_planes.get(&c.id) == Some(&aircraft_id))
    }

    /// Bring aircraft `aircraft_id` down, whatever its mission: what it had not dropped is lost
    /// ([`SimWorld::end_flight`]), and it glides [`PLANE_CRASH_GLIDE_SECS`] along its
    /// track, hits the ground with the retail `stuka_plane_crash_mp` blast, digs a deep
    /// Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].
    pub fn shoot_down_aircraft(&mut self, aircraft_id: u32) -> Option<PlaneCrashSite> {
        let plane: AircraftInFlight = self
            .aircraft_in_flight()
            .into_iter()
            .find(|a| a.id == aircraft_id)?;
        self.end_flight(&plane);
        self.m42.aircraft_hp.remove(&aircraft_id);
        let credit = self.m42.aircraft_last_hit.remove(&aircraft_id);
        let glide = plane.speed_mps * PLANE_CRASH_GLIDE_SECS;
        let (hw, hh) = (
            self.playable_width * 0.5 - 4.0,
            self.playable_height * 0.5 - 4.0,
        );
        let x = (plane.x + plane.yaw.psin() * glide).clamp(-hw, hw);
        let z = (plane.z + plane.yaw.pcos() * glide).clamp(-hh, hh);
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
        let crater_id =
            self.add_plane_crash_pit(x, z, PLANE_CRASH_PIT_RADIUS_M, PLANE_CRASH_PIT_DEPTH_M);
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
        self.m42.crash_planes.insert(id, aircraft_id);
        while self.plane_crashes.len() > MAX_PLANE_CRASHES {
            let old = self.plane_crashes.remove(0);
            self.m42.crash_planes.remove(&old.id);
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
        Self::squad_aa_gun(sq).is_some()
    }

    /// The gun `sq` fires at planes, when it has one and can use it.
    pub fn squad_aa_gun(sq: &Squad) -> Option<AaGun> {
        if sq.models == 0 || sq.abandoned_vehicle || sq.retreating || sq.boarded_in.is_some() {
            return None;
        }
        if sq.has_quad_fifty {
            return Some(QUAD_FIFTY_AA);
        }
        let is = |k: &str| sq.retail_squad.contains(k);
        if is("ostwind") {
            Some(if sq.vet_level >= 2 { OSTWIND_VET2_AA } else { OSTWIND_AA })
        } else if is("251_17") || is("flak") || is("zsu") {
            Some(FLAK_HALFTRACK_AA)
        } else if is("m15a1") {
            let halted = sq.cur_speed <= 0.05 && sq.target_pos.is_none();
            Some(AaGun {
                range_m: if halted { M15A1_HALTED_RANGE_M } else { M15A1_AA.range_m },
                ..M15A1_AA
            })
        } else if is("centaur") {
            Some(CENTAUR_AA)
        } else if is("bofors") {
            Some(BOFORS_AA)
        } else if ["_quad", "quad_50", "quad_fifty", "m16_"].into_iter().any(is) {
            Some(QUAD_FIFTY_AA)
        } else {
            None
        }
    }

    /// This tick's fire at aircraft, gun by gun (empty when nothing flies in reach).
    pub fn anti_aircraft_shots(&self) -> &[AntiAircraftShot] {
        &self.m42.aa_shots
    }

    /// Per tick: every gun that can reach an enemy aircraft fires at the nearest one (flak and
    /// Bofors emplacements, the OKW Schwerer Panzer Headquarters and anti-aircraft vehicles),
    /// all round and whatever its orders. Its fire at the ground goes on beside it. Every plane
    /// is fair game: reconnaissance, smoke runs, loitering hunters, strikes and transports.
    pub(crate) fn m42_step_anti_aircraft(&mut self) {
        self.m42.aa_shots.clear();
        let mut flying = self.aircraft_in_flight();
        // Whoever flew off takes its damage along.
        let up = |id: &u32| flying.iter().any(|a| a.id == *id);
        self.m42.aircraft_hp.retain(|id, _| up(id));
        self.m42.aircraft_last_hit.retain(|id, _| up(id));
        if flying.is_empty() {
            return;
        }
        let stem = crate::combat::weapon_stem::WeaponStem::new;
        // (position, gun, side, owner, squad, weapon)
        let mut guns = Vec::new();
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 {
                continue;
            }
            let flak = self
                .retail_placed
                .get(&d.id)
                .is_some_and(|p| p.runtime == ConstructionRuntime::Flak);
            let (gun, weapon) = if flak {
                (FLAK_EMPLACEMENT_AA, FLAK_EMPLACEMENT_STEM)
            } else if d.kind == FieldDefenseKind::Bofors
                && !self.defense_braced(d.id)
                && !self.emplacement_hold_fire(d.id)
            {
                (BOFORS_AA, BOFORS_AA_STEM)
            } else {
                continue;
            };
            guns.push(((d.x, d.z), gun, d.team, d.owner, None, stem(weapon)));
        }
        for b in &self.buildings {
            if self.okw_flak_headquarters(b) {
                guns.push((
                    (b.x, b.z),
                    OKW_HQ_FLAK_AA,
                    b.team,
                    b.owner,
                    None,
                    stem(OKW_HQ_FLAK_AA_STEM),
                ));
            }
        }
        for s in self.squads.values() {
            if let Some(gun) = Self::squad_aa_gun(s) {
                guns.push((
                    (s.x, s.z),
                    gun,
                    s.team,
                    s.owner,
                    Some(s.id),
                    crate::combat::weapon_stem::shot_stem(&s.weapon),
                ));
            }
        }
        for (from, gun, team, owner, squad_id, weapon_stem) in guns {
            let nearest = flying
                .iter()
                .filter(|a| a.team != team)
                .map(|a| (dist_sq(from.0, from.1, a.x, a.z), a.id, (a.x, a.z)))
                .filter(|(d2, ..)| *d2 <= gun.range_m * gun.range_m)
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
                    (to.0 - from.0).patan2(to.1 - from.1),
                );
            }
            let destroyed = self.next_rand_f32() < gun.kills_per_sec * SIM_DT;
            let dmg = if destroyed { f32::MAX } else { AA_SPLINTER_DPS * SIM_DT };
            if self.damage_aircraft(aircraft_id, dmg, Some(owner)).is_some() {
                flying.retain(|a| a.id != aircraft_id);
            }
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
