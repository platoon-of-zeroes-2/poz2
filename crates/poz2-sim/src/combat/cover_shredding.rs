//! What an anti-tank or tank shell does to the cover in its way.
//!
//! A shell flies flat: a sandbag wall, a fence or a low stone wall between the muzzle and
//! where the shell ends is torn up by it, whether or not the shell was meant for the cover.
//! The blast at the end of its flight does its own work (`SimWorld::apply_aoe_blast_hit`).

use crate::protocol::FieldDefenseKind;
use crate::{SimWorld, Squad, SquadRole};
use poz2_map::CrushTier;

/// Vehicle shells lighter than this (autocannons, light tank guns) leave cover standing as
/// they pass. Every retail medium tank gun fires 120 or more; towed guns all count.
pub(crate) const SHREDDING_SHELL_DAMAGE: f32 = 120.0;
/// Cover this close to the muzzle is what the crew shoots over, not what it hits.
pub(crate) const MUZZLE_CLEARANCE_M: f32 = 5.0;
/// A shell fired at a structure stops tearing at things this far short of it: the volley has
/// its own damage on a wall it was aimed at.
pub(crate) const SHORT_OF_STRUCTURE_M: f32 = 4.0;
/// How far beside a piece of cover a shell may pass and still tear at it.
const PASSING_MARGIN_M: f32 = 0.4;

/// Whether the main gun of `sq` fires flat shells heavy enough to tear up cover.
pub(crate) fn shreds_cover(sq: &Squad) -> bool {
    let w = &sq.weapon;
    let heavy = sq.role.is_vehicle() && w.is_cannon && w.damage >= SHREDDING_SHELL_DAMAGE;
    (sq.role == SquadRole::AtGun || heavy)
        && !w.is_mortar
        && !crate::squad_fires_flame(sq)
        && !crate::vehicles::howitzer_motor_carriage::is_m8_howitzer_weapon(w)
}

/// A box on the ground: centre, unit axis along its length, half extents.
struct Strip {
    x: f32,
    z: f32,
    axis: (f32, f32),
    half_len: f32,
    half_depth: f32,
}

impl Strip {
    /// Whether the line from `a` to `b` passes through the box widened by the margin.
    fn crossed_by(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let local = |p: (f32, f32)| {
            let (dx, dz) = (p.0 - self.x, p.1 - self.z);
            (
                dx * self.axis.0 + dz * self.axis.1,
                dz * self.axis.0 - dx * self.axis.1,
            )
        };
        let (from, to) = (local(a), local(b));
        let (mut enter, mut leave) = (0.0f32, 1.0f32);
        for (p, q, half) in [
            (from.0, to.0, self.half_len + PASSING_MARGIN_M),
            (from.1, to.1, self.half_depth + PASSING_MARGIN_M),
        ] {
            let d = q - p;
            if d.abs() < 1.0e-4 {
                if p.abs() > half {
                    return false;
                }
                continue;
            }
            let (t0, t1) = ((-half - p) / d, (half - p) / d);
            enter = enter.max(t0.min(t1));
            leave = leave.min(t0.max(t1));
        }
        enter <= leave
    }
}

/// How much of the end of its flight a shell of `gun` that bursts there leaves to its blast.
pub(crate) fn blast_reach(gun: &Squad) -> f32 {
    if gun.weapon.aoe_radius >= 1.0 {
        gun.weapon.aoe_radius
    } else {
        0.0
    }
}

impl SimWorld {
    /// A shell of `gun` that flew to `end` tears up the cover it passed through: sandbag
    /// walls, tank traps and heavy map walls lose its damage, fences and hedges break. Its
    /// own side's works are spared, and so is the last `short_by` metres, where the shell's
    /// own blast or volley does its damage.
    pub(crate) fn shred_cover_on_the_way(&mut self, gun: &Squad, end: (f32, f32), short_by: f32) {
        if !shreds_cover(gun) {
            return;
        }
        let (dx, dz) = (end.0 - gun.x, end.1 - gun.z);
        let len = (dx * dx + dz * dz).sqrt();
        let reach = len - short_by.max(0.0);
        if reach <= MUZZLE_CLEARANCE_M {
            return;
        }
        let end = (gun.x + dx / len * reach, gun.z + dz / len * reach);
        let from = (
            gun.x + dx / len * MUZZLE_CLEARANCE_M,
            gun.z + dz / len * MUZZLE_CLEARANCE_M,
        );
        let damage = gun.weapon.damage;
        self.shred_works(gun.team, from, end, damage);
        self.shred_map_cover(from, end, damage);
    }

    /// Sandbag walls and tank traps of the other side between `from` and `end`.
    fn shred_works(&mut self, team: crate::TeamId, from: (f32, f32), end: (f32, f32), damage: f32) {
        let struck: Vec<u32> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed
                    && d.team != team
                    && matches!(
                        d.kind,
                        FieldDefenseKind::Sandbags | FieldDefenseKind::TankTrap
                    )
            })
            .filter(|d| {
                let (half_len, half_depth) = if d.kind == FieldDefenseKind::Sandbags {
                    (self.sandbag_half_len(d.id), self.sandbag_half_depth(d.id))
                } else {
                    (1.0, 1.0)
                };
                Strip {
                    x: d.x,
                    z: d.z,
                    axis: crate::protocol::defense_axis(d.yaw),
                    half_len,
                    half_depth,
                }
                .crossed_by(from, end)
            })
            .map(|d| d.id)
            .collect();
        for id in struck {
            self.damage_field_defense(id, damage);
        }
    }

    /// Fences, hedges and low walls of the map between `from` and `end`.
    fn shred_map_cover(&mut self, from: (f32, f32), end: (f32, f32), damage: f32) {
        let struck: Vec<(u32, f32, f32, f32)> = self
            .map
            .cover
            .objects
            .iter()
            .filter(|o| o.destructible)
            .filter(|o| {
                Strip {
                    x: o.x,
                    z: o.z,
                    axis: (o.tangent_x, o.tangent_z),
                    half_len: o.half_len,
                    half_depth: o.half_depth,
                }
                .crossed_by(from, end)
            })
            .map(|o| (o.entity_id, o.x, o.z, o.half_len + o.half_depth))
            .collect();
        if struck.is_empty() {
            return;
        }
        let (pw, ph) = (self.playable_width, self.playable_height);
        for (id, x, z, reach) in struck {
            // A light prop breaks; anything sturdier has to lose its hitpoints first.
            let Some(o) = self
                .map_mut()
                .cover
                .objects
                .iter_mut()
                .find(|o| o.entity_id == id && (o.x - x).abs() + (o.z - z).abs() < 1.0e-3)
            else {
                continue;
            };
            if o.crush_tier > CrushTier::Light {
                o.hp = (o.hp - damage).max(0.0);
                if o.hp > 0.0 {
                    continue;
                }
            }
            let gone = self
                .map_mut()
                .cover
                .damage_objects_near(x, z, 0.05, 0.0, pw, ph)
                .destroyed;
            self.nav
                .restamp_cover_near(&self.map.cover.objects, x, z, reach);
            self.destroyed_props.extend(gone);
        }
    }
}
