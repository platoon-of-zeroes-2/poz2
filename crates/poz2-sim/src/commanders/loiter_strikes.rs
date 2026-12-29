//! Planes that circle a target area and hunt vehicles.
//!
//! - BUG-140: the P-47 Rocket Strike loiters over a 50 m circle hunting vehicles
//!   ([`crate::SimWorld::active_loiter_strikes`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{
    dist_sq, wrap_angle, ActiveGrenade, GrenadePayload, PlayerId, SIM_DT, SimWorld, SquadRole,
    TeamId, TickerKind,
};
use crate::commanders::directional_air_strikes::AircraftKind;

// ---------------------------------------------------------------------------------------
// BUG-140: loiter strikes
// ---------------------------------------------------------------------------------------

/// One retail loitering air strike (`air_strike_action` with `loiter_info`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoiterStrikeSpec {
    /// `attrib/abilities/**` stem.
    pub ability: &'static str,
    pub aircraft: AircraftKind,
    /// `loiter_info/loiter_area_radius` (m), also `ui_reticule_radius`.
    pub radius_m: f32,
    /// Per plane: `(delay before it arrives, loiter_time_sec)`.
    pub planes: [(f32, f32); 2],
    /// `attack_info/attacks_per_aircraft`.
    pub attacks_per_plane: u8,
    /// `attack_info/delay_between_attack` (s).
    pub attack_gap_secs: f32,
    /// Rockets per pass: 2 hardpoints x `burst/duration` 3 s x `rate_of_fire` 1.
    pub rockets_per_pass: u8,
    /// Seconds between two rockets of one pass.
    pub rocket_gap_secs: f32,
    /// `p47_rockets` `damage` and `area_effect/area_info/radius`.
    pub rocket_damage: f32,
    pub rocket_radius_m: f32,
    /// Flight of a rocket from release to impact (`p47_rocket` speed 30+, about 2 s).
    pub rocket_flight_secs: f32,
    /// Orbit speed (m/s) of the loitering plane.
    pub orbit_speed_mps: f32,
}

/// `p47_rocket_attack`: two P-47s (6.0 s and 9.5 s after the click) loiter 25 / 23 s over a
/// 50 m circle and make up to three rocket passes each, 8 s apart, on enemy vehicles.
pub const P47_ROCKET_LOITER: LoiterStrikeSpec = LoiterStrikeSpec {
    ability: "p47_rocket_attack",
    aircraft: AircraftKind::P47,
    radius_m: 50.0,
    planes: [(6.0, 25.0), (9.5, 23.0)],
    attacks_per_plane: 3,
    attack_gap_secs: 8.0,
    rockets_per_pass: 6,
    rocket_gap_secs: 0.5,
    rocket_damage: 65.0,
    rocket_radius_m: 6.0,
    rocket_flight_secs: 1.6,
    orbit_speed_mps: 45.0,
};

/// Retail P-47 rocket model (`p47_rocket` animator).
pub const P47_ROCKET_RGM: &str =
    "data/art/armies/aef/projectiles/aef_p47_rocket/aef_p47_rocket.rgm";
/// Retail P-47 Thunderbolt model (`p47_rockets` animator).
pub const P47_THUNDERBOLT_RGM: &str =
    "data/art/armies/aef/vehicles/p47_thunderbolt/p47_thunderbolt.rgm";

pub const LOITER_STRIKES: &[LoiterStrikeSpec] = &[P47_ROCKET_LOITER];

/// The loiter strike an ability stem or `.rgd` path casts.
pub fn loiter_strike(ability: &str) -> Option<&'static LoiterStrikeSpec> {
    let stem = ability
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(ability)
        .trim_end_matches(".rgd");
    LOITER_STRIKES.iter().find(|s| s.ability == stem)
}

/// Circle radius (m), aircraft and orbit speed (m/s) of a loitering strike.
pub(crate) fn circle_of(ability: &str) -> Option<(f32, AircraftKind, f32)> {
    if let Some(s) = loiter_strike(ability) {
        return Some((s.radius_m, s.aircraft, s.orbit_speed_mps));
    }
    let plan = crate::commanders::commander_cards::air_plan(ability)?;
    Some((
        plan.radius,
        plan.sorties.first()?.aircraft,
        P47_ROCKET_LOITER.orbit_speed_mps,
    ))
}

/// Radius (m) of the circle a loitering strike patrols, for the targeting reticule.
///
/// The strikes of [`crate::commanders::commander_cards::AIR_PLANS`] included.
pub fn ability_loiter_radius(ability: &str) -> Option<f32> {
    loiter_strike(ability)
        .map(|s| s.radius_m)
        .or_else(|| crate::commanders::commander_cards::air_plan(ability).map(|p| p.radius))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterPlane {
    pub arrive_secs: f32,
    pub leave_secs: f32,
    pub attacks_left: u8,
    pub next_attack_secs: f32,
    /// Orbit angle (rad) around the centre.
    pub orbit: f32,
}

impl LoiterPlane {
    /// Whether it is over the circle `elapsed_secs` into the strike.
    pub(crate) fn over_target(&self, elapsed_secs: f32) -> bool {
        elapsed_secs >= self.arrive_secs && elapsed_secs < self.leave_secs
    }

    /// `(x, z, heading)` on the circle of `radius` metres about `centre`.
    pub(crate) fn position(&self, centre: (f32, f32), radius: f32) -> (f32, f32, f32) {
        let r = radius * 0.8;
        (
            centre.0 + r * self.orbit.psin(),
            centre.1 + r * self.orbit.pcos(),
            // Flying counter-clockwise: the heading is the orbit tangent.
            wrap_angle(self.orbit + std::f32::consts::FRAC_PI_2),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterStrike {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub ability: String,
    pub name: String,
    pub x: f32,
    pub z: f32,
    pub elapsed_secs: f32,
    pub planes: Vec<LoiterPlane>,
}

/// A loiter strike for the client: its circle, time left and planes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoiterStrikeView {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub ability: String,
    pub aircraft_kind: AircraftKind,
    pub center_x: f32,
    pub center_z: f32,
    pub radius: f32,
    /// Seconds until the last plane leaves.
    pub remaining_secs: f32,
    /// `(x, z, heading)` of each plane over the circle now.
    pub planes: Vec<(f32, f32, f32)>,
}

impl SimWorld {
    // ---- BUG-140 -----------------------------------------------------------------------

    /// Start a loiter strike when `row` casts one. Returns whether it did.
    pub(crate) fn m57_try_loiter_strike(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        row: &crate::doctrine::DoctrineAbility,
        name: &str,
        x: f32,
        z: f32,
    ) -> bool {
        let Some(spec) = row
            .abilities
            .iter()
            .find_map(|a| loiter_strike(a))
            .or_else(|| loiter_strike(row.rgd_path))
        else {
            return false;
        };
        self.m57_start_loiter(player_id, team, spec, name, x, z);
        true
    }

    pub(crate) fn m57_start_loiter(
        &mut self,
        player_id: PlayerId,
        team: TeamId,
        spec: &LoiterStrikeSpec,
        name: &str,
        x: f32,
        z: f32,
    ) {
        let id = self.m57.next_loiter_id;
        self.m57.next_loiter_id += 1;
        let planes = spec
            .planes
            .iter()
            .enumerate()
            .map(|(i, &(arrive, loiter))| LoiterPlane {
                arrive_secs: arrive,
                leave_secs: arrive + loiter,
                attacks_left: spec.attacks_per_plane,
                next_attack_secs: arrive,
                orbit: i as f32 * std::f32::consts::PI,
            })
            .collect();
        self.m57.loiters.push(LoiterStrike {
            id,
            owner: player_id,
            team,
            ability: spec.ability.to_string(),
            name: name.to_string(),
            x,
            z,
            elapsed_secs: 0.0,
            planes,
        });
        self.push_ticker(x, z, name.to_uppercase(), TickerKind::Critical);
    }

    /// Loitering air strikes over the battlefield now.
    pub fn active_loiter_strikes(&self) -> Vec<LoiterStrikeView> {
        self.m57
            .loiters
            .iter()
            .filter_map(|l| {
                let (radius, aircraft, _) = circle_of(&l.ability)?;
                let leave = l.planes.iter().map(|p| p.leave_secs).fold(0.0, f32::max);
                let planes = l
                    .planes
                    .iter()
                    .filter(|p| p.over_target(l.elapsed_secs))
                    .map(|p| p.position((l.x, l.z), radius))
                    .collect();
                Some(LoiterStrikeView {
                    id: l.id,
                    owner: l.owner,
                    team: l.team,
                    ability: l.ability.clone(),
                    aircraft_kind: aircraft,
                    center_x: l.x,
                    center_z: l.z,
                    radius,
                    remaining_secs: (leave - l.elapsed_secs).max(0.0),
                    planes,
                })
            })
            .collect()
    }

    /// Whether grenade `grenade_id` is a loitering plane's rocket.
    pub fn is_loiter_rocket(&self, grenade_id: u32) -> bool {
        self.m57.loiter_rockets.contains(&grenade_id)
    }

    pub(crate) fn step_m57_loiters(&mut self) {
        let mut passes: Vec<(usize, usize, f32, f32)> = Vec::new();
        for (li, l) in self.m57.loiters.iter_mut().enumerate() {
            l.elapsed_secs += SIM_DT;
            let Some((radius, _, speed)) = circle_of(&l.ability) else {
                continue;
            };
            let r = radius * 0.8;
            for (pi, p) in l.planes.iter_mut().enumerate() {
                if l.elapsed_secs < p.arrive_secs || l.elapsed_secs >= p.leave_secs {
                    continue;
                }
                p.orbit = wrap_angle(p.orbit + speed / r.max(1.0) * SIM_DT);
                if p.attacks_left > 0 && l.elapsed_secs >= p.next_attack_secs {
                    passes.push((li, pi, l.x, l.z));
                }
            }
        }
        for (li, pi, cx, cz) in passes {
            if let Some(plan) = crate::commanders::commander_cards::air_plan(&self.m57.loiters[li].ability) {
                self.m72_air_pass(li, pi, plan);
                continue;
            }
            let (team, owner, name, spec) = {
                let l = &self.m57.loiters[li];
                let Some(spec) = loiter_strike(&l.ability) else {
                    continue;
                };
                (l.team, l.owner, l.name.clone(), *spec)
            };
            // `search_attack_target`: the nearest enemy vehicle inside the circle.
            let target = self
                .squads
                .values()
                .filter(|s| {
                    s.team != team
                        && s.models > 0
                        && s.role.is_vehicle()
                        && s.boarded_in.is_none()
                        && dist_sq(s.x, s.z, cx, cz) <= spec.radius_m * spec.radius_m
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, cx, cz)
                        .total_cmp(&dist_sq(b.x, b.z, cx, cz))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| {
                    (
                        s.x,
                        s.z,
                        s.facing_yaw.psin() * s.cur_speed,
                        s.facing_yaw.pcos() * s.cur_speed,
                    )
                });
            let Some((tx, tz, vx, vz)) = target else {
                // Nothing to hunt: look again in a second.
                self.m57.loiters[li].planes[pi].next_attack_secs += 1.0;
                continue;
            };
            {
                let p = &mut self.m57.loiters[li].planes[pi];
                p.attacks_left -= 1;
                p.next_attack_secs += spec.attack_gap_secs;
            }
            let (px, pz) = {
                let p = &self.m57.loiters[li].planes[pi];
                let r = spec.radius_m * 0.8;
                (cx + r * p.orbit.psin(), cz + r * p.orbit.pcos())
            };
            let first = self.grenades.len();
            for k in 0..spec.rockets_per_pass {
                let lead = spec.rocket_flight_secs + k as f32 * spec.rocket_gap_secs;
                let (sx, sz) = (
                    (self.next_rand_f32() - 0.5) * 3.0,
                    (self.next_rand_f32() - 0.5) * 3.0,
                );
                let id = self.next_fx_id;
                self.next_fx_id += 1;
                self.grenades.push(ActiveGrenade {
                    id,
                    owner_team: team,
                    start_x: px,
                    start_z: pz,
                    target_x: tx + vx * lead + sx,
                    target_z: tz + vz * lead + sz,
                    fuse_total: lead,
                    fuse_remaining: lead,
                    payload: GrenadePayload::Shell {
                        radius_dm: (spec.rocket_radius_m * 10.0).round() as u16,
                        damage: spec.rocket_damage.round() as u16,
                    },
                    source_player: owner,
                    source_name: name.clone(),
                    source_role: SquadRole::LineInfantry,
                    source_mortar: false,
                    source_squad: None,
                });
                self.m57.loiter_rockets.insert(id);
            }
            self.load_loiter_rounds(li, pi, first, spec.rocket_flight_secs);
        }
        self.m57
            .loiters
            .retain(|l| l.planes.iter().any(|p| l.elapsed_secs < p.leave_secs));
        let grenades = &self.grenades;
        self.m57
            .loiter_rockets
            .retain(|id| grenades.iter().any(|g| g.id == *id));
    }
}

#[cfg(test)]
mod loiter_lookup_tests {
    use super::*;

    #[test]
    fn loiter_lookup_takes_stems_and_paths() {
        assert_eq!(ability_loiter_radius("p47_rocket_attack"), Some(50.0));
        assert_eq!(
            ability_loiter_radius(
                "attrib/abilities/aef/modal_ability/commander_ability/p47_rocket_attack.rgd"
            ),
            Some(50.0)
        );
        assert_eq!(ability_loiter_radius("usf_strafing_run"), None);
    }
}
