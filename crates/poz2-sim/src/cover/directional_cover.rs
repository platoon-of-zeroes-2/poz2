//! Walls and sandbags shelter from one side only, and the formation cover preview.
//!
//! Flanking a sandbag or wall negates its cover; the HUD draws the per-model preview while the
//! player right-click-drags.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{cover_from_u8, cover_max, dist_sq, wrap_angle, CoverLevel, SimWorld, Squad, SquadId};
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
        let (ox, oz) = (px - self.x, pz - self.z);
        let along = ox * self.tx + oz * self.tz;
        let side = ox * self.nx + oz * self.nz;
        if along.abs() > self.half_len + LINEAR_COVER_END_PAD_M || side.abs() > self.band {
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
    /// The best soldier decides, as for [`Squad::cover`]. Garrisoned and boarded squads keep
    /// their own cover; vehicles and retreating squads have none. Where no cover source lies
    /// under any soldier (a snap just outside a cover cell) it falls back to `defender.cover`
    /// with the old +-88 deg `cover_facing` check.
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
                    best = cover_max(best, CoverLevel::Heavy);
                }
                continue;
            }
            // Directional: sandbags, walls, fences, hedges.
            let mut on_linear = false;
            for l in &linear {
                if let Some(shelters) = l.shelters(px, pz, attacker_x, attacker_z) {
                    found = true;
                    on_linear = true;
                    if shelters {
                        best = cover_max(best, l.level);
                    }
                }
            }
            if on_linear {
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
                let (dx, dz) = (ang.sin(), ang.cos());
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

        if !found {
            let protects = match defender.cover_facing {
                Some(face) => {
                    let incoming = (attacker_x - defender.x).atan2(attacker_z - defender.z);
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
                dx.atan2(dz)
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
