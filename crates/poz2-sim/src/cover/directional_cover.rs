//! Walls and sandbags shelter from one side only, and the formation cover preview.
//!
//! No cover but a house, a trench or a fighting position helps at point-blank range
//! ([`POINT_BLANK_RANGE_M`]), and a set-up anti-tank gun's shield is heavy cover for its crew
//! against fire from the front ([`behind_gun_shield`]).
//!
//! Flanking a sandbag or wall negates its cover; the HUD draws the per-model preview while the
//! player right-click-drags.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{
    CoverLevel, SimWorld, Squad, SquadId, SquadRole, cover_from_u8, cover_max, dist_sq, wrap_angle,
};
use crate::protocol::{self, FieldDefenseKind};

/// Linear cover stops protecting once the shooter is more than 75 degrees off the wall's
/// normal (`cos 75deg`).
pub const LINEAR_COVER_FLANK_COS: f32 = 0.258_819;
/// Lopsided area cover (one side open) protects only toward shooters past this dot.
pub const AREA_COVER_DIRECTION_DOT: f32 = 0.2;
/// A soldier counts as behind a sandbag line within this distance of its centre line (m):
/// the heavy-cover disc the finished bags stamp into the cover grid (2.8 m) plus a margin.
const SANDBAG_COVER_BAND_M: f32 = 3.0;
/// A soldier counts as behind a map wall, fence or hedge within this distance of its face (m).
const MAP_LINEAR_COVER_BAND_M: f32 = 1.6;
/// Extra reach past either end of a linear cover object (m).
const LINEAR_COVER_END_PAD_M: f32 = 0.6;
/// The shot line may pass this far past the end of a wall and still be stopped by it (m).
const LINEAR_COVER_RAY_PAD_M: f32 = 1.5;
/// Slit trenches and tank traps shelter from every side inside their stamped disc (m).
const AREA_DEFENSE_RADIUS_M: f32 = 2.8;
/// Linear cover objects farther than this from the squad centre are skipped (m).
const COVER_SCAN_RADIUS_M: f32 = 16.0;
/// Ring radius sampled to tell area cover (all round) from a wall edge (one side) (m).
const AREA_PROBE_RADIUS_M: f32 = 1.6;

/// A squad just outside its cover's band still belongs to a wall this much farther off (m).
const NEAR_COVER_SLACK_M: f32 = 1.5;
/// Retail `tuning.rgd` `combat.point_blank_range` (m): fire from this near ignores cover.
pub const POINT_BLANK_RANGE_M: f32 = 10.0;
/// Half the front a gun shield covers (rad). Retail marks the gun's cover
/// `is_cover_directional` and leaves the angle to the engine; +-50 degrees is a sim estimate.
pub const GUN_SHIELD_HALF_ARC_RAD: f32 = 50.0 * std::f32::consts::PI / 180.0;

/// Whether the crew of `gun` has the gun's shield between itself and `(ax, az)`. Retail
/// `obj_cover_ext` of every wheeled AT gun (`m1_57mm_antitank_gun_mp`, `m1942_zis-3_76mm`,
/// `6_pounder`, `pak40`, `pak43`, ...): `cover_type` `tp_zz_team_weapon_heavy`, whose rows
/// are heavy cover's, `is_cover_directional` true. The Raketenwerfer has none. On the move
/// or packing up, the crew is not behind it.
pub fn behind_gun_shield(gun: &Squad, ax: f32, az: f32) -> bool {
    gun.role == SquadRole::AtGun
        && !gun.weapon.is_mortar
        && gun.setup_progress >= 1.0
        && gun.models > 0
        && !gun.retreating
        && !crate::combat::captured_weapons::is_raketenwerfer(gun)
        && wrap_angle((ax - gun.x).patan2(az - gun.z) - gun.facing_yaw).abs()
            <= GUN_SHIELD_HALF_ARC_RAD
}

/// A linear cover source near a defender: a sandbag line or a map wall, fence or hedge.
struct LinearCover {
    pub(crate) x: f32,
    pub(crate) z: f32,
    tx: f32,
    tz: f32,
    nx: f32,
    nz: f32,
    half_len: f32,
    band: f32,
    level: CoverLevel,
}

impl LinearCover {
    /// `None` when `(px, pz)` is not behind this cover; else whether it shelters that
    /// soldier from a shooter at `(ax, az)`.
    fn shelters(&self, px: f32, pz: f32, ax: f32, az: f32) -> Option<bool> {
        self.shelters_within(px, pz, ax, az, 0.0)
    }

    /// [`Self::shelters`] for a soldier up to `slack` metres outside the cover's band.
    fn shelters_within(&self, px: f32, pz: f32, ax: f32, az: f32, slack: f32) -> Option<bool> {
        let (ox, oz) = (px - self.x, pz - self.z);
        let along = ox * self.tx + oz * self.tz;
        let side = ox * self.nx + oz * self.nz;
        if along.abs() > self.half_len + LINEAR_COVER_END_PAD_M + slack
            || side.abs() > self.band + slack
        {
            return None;
        }
        let a_side = (ax - self.x) * self.nx + (az - self.z) * self.nz;
        // Which way the wall lies from the soldier; standing in the line, it faces the shooter.
        let s = if side.abs() < 0.05 {
            -a_side.signum()
        } else {
            side.signum()
        };
        let (wx, wz) = (-s * self.nx, -s * self.nz);
        let (dx, dz) = (ax - px, az - pz);
        let len = (dx * dx + dz * dz).sqrt();
        if len < 1e-3 {
            return Some(false);
        }
        let dot = (dx * wx + dz * wz) / len;
        if dot < LINEAR_COVER_FLANK_COS {
            return Some(false);
        }
        // The shot line must cross the wall's line beside the wall itself, not past its end.
        let denom = side - a_side;
        if denom.abs() < 1e-4 {
            return Some(false);
        }
        let t = side / denom;
        let a_along = (ax - self.x) * self.tx + (az - self.z) * self.tz;
        let cross = along + t * (a_along - along);
        Some(cross.abs() <= self.half_len + LINEAR_COVER_RAY_PAD_M)
    }
}

impl SimWorld {
    /// Cover `defender` really has against a shooter at `(attacker_x, attacker_z)`, plus the
    /// Negative (open road) flag.
    ///
    /// - Craters, slit trenches, tank traps and broad area cover shelter from all 360 deg.
    /// - Linear cover (finished sandbags, map walls, fences, hedges) shelters a soldier only
    ///   while it sits between him and the shooter: a shooter more than 75 deg off the
    ///   wall's normal, past its end, or on the soldier's own side meets
    ///   [`CoverLevel::Open`].
    /// - Grid cover with one open side (a wall edge with no cover object) protects toward
    ///   shooters on its covered side (`dot > 0.2`); grid cover all round is area cover.
    ///
    /// - A set-up AT gun's shield is Heavy cover from the front ([`behind_gun_shield`]).
    /// - None of these helps against a shooter within [`POINT_BLANK_RANGE_M`].
    ///
    /// The best soldier decides, as for [`Squad::cover`], but a wall the squad straddles
    /// counts only for the side most of its men are on. Garrisoned, boarded and dug-in squads
    /// keep their own cover at any range; vehicles and retreating squads have none. Where no
    /// cover source lies under any soldier (a snap just outside a cover cell) the wall beside
    /// the squad decides, and failing that `defender.cover` within +-88 deg of `cover_facing`.
    pub fn effective_cover_against(
        &self,
        defender: &Squad,
        attacker_x: f32,
        attacker_z: f32,
    ) -> (CoverLevel, bool) {
        if defender.garrisoned_in.is_some() || defender.boarded_in.is_some() {
            return (defender.cover, defender.negative_cover);
        }
        // A squad seated in a US Forces fighting position has its Heavy cover all round
        // (`obj_cover_ext` `tp_garrison_cover`, Milestone 42).
        if self.in_fighting_position(defender.id) {
            return (CoverLevel::Heavy, false);
        }
        if defender.role.is_vehicle() || defender.retreating || defender.models == 0 {
            return (CoverLevel::Open, false);
        }
        if dist_sq(defender.x, defender.z, attacker_x, attacker_z)
            <= POINT_BLANK_RANGE_M * POINT_BLANK_RANGE_M
            && !self.in_dug_trench(defender)
        {
            return (CoverLevel::Open, defender.negative_cover);
        }
        if behind_gun_shield(defender, attacker_x, attacker_z) {
            return (CoverLevel::Heavy, false);
        }
        let (pw, ph) = (self.playable_width, self.playable_height);
        let mut linear: Vec<LinearCover> = Vec::new();
        let mut area_defenses: Vec<(f32, f32)> = Vec::new();
        let scan2 = COVER_SCAN_RADIUS_M * COVER_SCAN_RADIUS_M;
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 {
                continue;
            }
            if dist_sq(d.x, d.z, defender.x, defender.z) > scan2 {
                continue;
            }
            match d.kind {
                FieldDefenseKind::Sandbags => {
                    let (tx, tz) = protocol::defense_axis(d.yaw);
                    let (nx, nz) = protocol::defense_normal(d.yaw);
                    linear.push(LinearCover {
                        x: d.x,
                        z: d.z,
                        tx,
                        tz,
                        nx,
                        nz,
                        half_len: self.sandbag_half_len(d.id),
                        band: SANDBAG_COVER_BAND_M,
                        level: CoverLevel::Heavy,
                    });
                }
                FieldDefenseKind::SlitTrench | FieldDefenseKind::TankTrap => {
                    area_defenses.push((d.x, d.z));
                }
                _ => {}
            }
        }
        for o in &self.map.cover.objects {
            let reach = COVER_SCAN_RADIUS_M + o.half_len;
            if dist_sq(o.x, o.z, defender.x, defender.z) > reach * reach || o.level == 0 {
                continue;
            }
            linear.push(LinearCover {
                x: o.x,
                z: o.z,
                tx: o.tangent_x,
                tz: o.tangent_z,
                nx: o.normal_x,
                nz: o.normal_z,
                half_len: o.half_len,
                band: o.half_depth + MAP_LINEAR_COVER_BAND_M,
                level: cover_from_u8(o.level),
            });
        }

        let n = defender.models as usize;
        let mut positions: Vec<(f32, f32)> = defender
            .slot_offsets
            .iter()
            .take(n)
            .map(|&(ox, oz)| (defender.x + ox, defender.z + oz))
            .collect();
        if positions.is_empty() {
            positions.push((defender.x, defender.z));
        }

        let grid_level = |x: f32, z: f32| self.map.cover.cover_at_world(x, z, pw, ph);
        let mut found = false;
        let mut best = CoverLevel::Open;
        // Men a wall or hull stands in front of, men it does not, and the best such cover.
        let (mut sheltered, mut turned, mut wall) = (0u32, 0u32, CoverLevel::Open);
        for &(px, pz) in &positions {
            // Omnidirectional: craters, slit trenches, tank traps.
            for c in &self.craters {
                if dist_sq(px, pz, c.x, c.z) <= c.radius * c.radius {
                    found = true;
                    let lvl = if c.heavy_cover {
                        CoverLevel::Heavy
                    } else {
                        CoverLevel::Light
                    };
                    best = cover_max(best, lvl);
                }
            }
            if area_defenses.iter().any(|&(x, z)| {
                dist_sq(px, pz, x, z) <= AREA_DEFENSE_RADIUS_M * AREA_DEFENSE_RADIUS_M
            }) {
                found = true;
                best = CoverLevel::Heavy;
            }
            // Directional: a tank wreck's hull between the shooter and the soldier
            // (Milestone 44).
            if let Some(shelters) = self.m44_wreck_shelter(px, pz, attacker_x, attacker_z) {
                found = true;
                if shelters {
                    sheltered += 1;
                    wall = cover_max(wall, CoverLevel::Heavy);
                } else {
                    turned += 1;
                }
                continue;
            }
            // Directional: sandbags, walls, fences, hedges.
            let mut on_linear = false;
            let mut behind = false;
            for l in &linear {
                if let Some(shelters) = l.shelters(px, pz, attacker_x, attacker_z) {
                    found = true;
                    on_linear = true;
                    if shelters {
                        behind = true;
                        wall = cover_max(wall, l.level);
                    }
                }
            }
            if on_linear {
                if behind {
                    sheltered += 1;
                } else {
                    turned += 1;
                }
                continue;
            }
            // Grid cover with no cover object: area cover, unless one side is open.
            let g = grid_level(px, pz);
            if g == 0 || g > 2 {
                continue;
            }
            found = true;
            let lvl = cover_from_u8(g);
            let (mut sx, mut sz, mut covered) = (0.0f32, 0.0f32, 0u32);
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dz) = (ang.psin(), ang.pcos());
                let q = grid_level(px + dx * AREA_PROBE_RADIUS_M, pz + dz * AREA_PROBE_RADIUS_M);
                if q == 1 || q == 2 {
                    sx += dx;
                    sz += dz;
                    covered += 1;
                }
            }
            let mag = (sx * sx + sz * sz).sqrt();
            if covered >= 7 || mag < 1.2 {
                best = cover_max(best, lvl);
            } else {
                let (dx, dz) = (attacker_x - px, attacker_z - pz);
                let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                if (sx * dx + sz * dz) / (mag * len) > AREA_COVER_DIRECTION_DOT {
                    best = cover_max(best, lvl);
                }
            }
        }

        if sheltered >= turned {
            best = cover_max(best, wall);
        }

        if !found {
            // The cover it snapped to lies a step off: its own side of that wall decides, not
            // the way the men happen to look (they turn to whoever shoots at them).
            let beside: Vec<bool> = linear
                .iter()
                .filter_map(|l| {
                    l.shelters_within(
                        defender.x,
                        defender.z,
                        attacker_x,
                        attacker_z,
                        NEAR_COVER_SLACK_M,
                    )
                })
                .collect();
            let protects = match defender.cover_facing {
                _ if !beside.is_empty() => beside.contains(&true),
                Some(face) => {
                    let incoming = (attacker_x - defender.x).patan2(attacker_z - defender.z);
                    wrap_angle(incoming - face).abs() <= 1.54
                }
                None => true,
            };
            let level = if protects {
                defender.cover
            } else {
                CoverLevel::Open
            };
            return (level, level == CoverLevel::Open && defender.negative_cover);
        }
        let negative = best == CoverLevel::Open
            && (defender.negative_cover
                || positions.iter().any(|&(x, z)| self.negative_cover_at(x, z)));
        (best, negative)
    }

    /// Whether a finished slit trench is under any of `sq`'s men: a hold in the ground, not a
    /// thing to crouch behind, so it shelters at point-blank range too.
    fn in_dug_trench(&self, sq: &Squad) -> bool {
        self.field_defenses.iter().any(|d| {
            d.kind == FieldDefenseKind::SlitTrench
                && !d.destroyed
                && d.build_progress >= 0.999
                && (0..sq.model_hps.len().max(1)).any(|i| {
                    let (x, z) = if i < sq.model_hps.len() {
                        crate::model_world_pos(sq, i)
                    } else {
                        (sq.x, sq.z)
                    };
                    dist_sq(x, z, d.x, d.z) <= AREA_DEFENSE_RADIUS_M * AREA_DEFENSE_RADIUS_M
                })
        })
    }

    /// Per-model destinations a [`crate::SimCommand::Move`] of `squad_id` to
    /// `(dest_x, dest_z)` would give, from the same cover-hugging / open-ground formation
    /// solve the order runs: `(x, z, cover level, on negative road cover)` for each living
    /// soldier. The HUD paints them green (Heavy), yellow (Light), white (Open) or red
    /// (Open on a road) while the player right-click-drags. `facing_yaw` is a dragged
    /// facing; `None` faces along the path as the order does. Vehicles get one point.
    pub fn preview_formation_cover_slots(
        &self,
        squad_id: SquadId,
        dest_x: f32,
        dest_z: f32,
        facing_yaw: Option<f32>,
    ) -> Vec<(f32, f32, CoverLevel, bool)> {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| s.models > 0) else {
            return Vec::new();
        };
        // The same clamp the command gate applies to a Move.
        let hw = (self.playable_width * 0.5 - crate::match_play::order_rules::COMMAND_CLAMP_INSET_M).max(0.0);
        let hh = (self.playable_height * 0.5 - crate::match_play::order_rules::COMMAND_CLAMP_INSET_M).max(0.0);
        let x = if dest_x.is_finite() {
            dest_x.clamp(-hw, hw)
        } else {
            dest_x
        };
        let z = if dest_z.is_finite() {
            dest_z.clamp(-hh, hh)
        } else {
            dest_z
        };
        if sq.role.is_vehicle() {
            return vec![(x, z, CoverLevel::Open, false)];
        }
        let yaw = facing_yaw.unwrap_or_else(|| {
            let (dx, dz) = (x - sq.x, z - sq.z);
            if dx * dx + dz * dz > 0.1 {
                dx.patan2(dz)
            } else {
                sq.facing_yaw
            }
        });
        self.preview_formation(x, z, yaw, facing_yaw.is_some(), sq.max_models as usize)
            .into_iter()
            .take(sq.models as usize)
            .map(|s| {
                let level = cover_from_u8(s.level);
                let negative = level == CoverLevel::Open && self.negative_cover_at(s.x, s.z);
                (s.x, s.z, level, negative)
            })
            .collect()
    }
}
