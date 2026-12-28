//! BUG-301: how much it takes to bring a map house down, from live 4.0.24336.0.
//!
//! Every garrisonable building authors `health_ext/hitpoints` 1000 and armor 0, but that is
//! not what stands between a shell and a collapse: `building_destruction_ext` sets
//! `use_panel_health_system`, so a house is made of wall and roof panels with their own
//! health (`building_info`: 160 for log and thatch, 320 for plaster and brick, 560 for
//! stone) and falls once `panel_death_percentage` (50) of them are gone. A small log cottage
//! holds 5600, a plaster church 16640, the big stone church 81760. The sim used the bare
//! 1000 and dealt every blast in full times 1.6, so four tank shells felled any house.
//!
//! Seven map structures have no panels and do stand on their `health_ext`: the German bunker
//! (1200 at armor 35), the wooden bunker (600 at 35), boats (200 at 25), the watchtower
//! (10 at 10), the windmill (2000) and the guard post (1000).
//!
//! Here a house's hitpoints are the pool of panel health it can lose, and a blast hurts
//! each panel it reaches, never for more than a panel holds. `building_info` also says what
//! does nothing: hits under `min_damage`, small arms (all but log and thatch), and flame
//! against stone. Flame still heats stone toward its ignition threshold.
use poz2_map::portable_math::PortableMath;
use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};

use crate::abilities::satchel_charges::{footprint_gap, satchel_structure_damage};
use crate::combat::structure_armor::{band, class_penetration};
use crate::stats::AoeProfile;
use crate::*;

/// lookup2 keys of a panel vertex's `x`, `y` and `z`.
const KEY_VERT_X: u32 = 0x437e_2a40;
const KEY_VERT_Y: u32 = 0xd963_a09f;
const KEY_VERT_Z: u32 = 0xcd10_43f3;

/// Height (m) a direct-fire shell strikes a wall at, and a round bursts at on the ground.
const WALL_HIT_HEIGHT_M: f32 = 1.5;
const GROUND_BURST_HEIGHT_M: f32 = 0.3;
/// `area_effect/building_damage` near / mid / far of the live heavy howitzers and off-map
/// guns, for one whose weapon the sim does not carry.
const HEAVY_SHELL_BUILDING_DAMAGE: [f32; 3] = [1.0, 0.5, 0.005];
const HEAVY_SHELL_RADIUS_M: f32 = 5.0;

/// The walls and roof of one house.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HousePanels {
    /// `building_info_bag/panel_health`.
    pub panel_health: f32,
    /// `building_info_bag/min_damage`: a smaller hit does nothing to a panel.
    pub min_damage: f32,
    /// `building_info_bag/weapon_immunities`.
    pub small_arms_immune: bool,
    pub flame_immune: bool,
    /// `health_ext/armor`: 0 on every panelled house, 35 on a bunker.
    pub armor: f32,
    /// `building_destruction_ext/panel_death_percentage`.
    pub death_percentage: f32,
    /// Each panel's box `[min x, min y, min z, max x, max y, max z]` in the house's local
    /// footprint coordinates. Empty for a house without live data.
    pub boxes: Vec<[f32; 6]>,
}

impl Default for HousePanels {
    /// `building_strength_normal` (251 of the 344 garrisonable blueprints), no panels.
    fn default() -> Self {
        Self {
            panel_health: 320.0,
            min_damage: 10.0,
            small_arms_immune: true,
            flame_immune: false,
            armor: 0.0,
            death_percentage: 50.0,
            boxes: Vec::new(),
        }
    }
}

fn num(v: &RgdValue) -> Option<f32> {
    v.as_f32()
        .or_else(|| v.as_i32().map(|n| n as f32))
        .filter(|n| n.is_finite())
}

impl HousePanels {
    /// A structure without panels, on its own `health_ext`. Bullets only hurt a bare one.
    pub fn solid(armor: f32) -> Self {
        Self {
            min_damage: 0.0,
            small_arms_immune: armor > 0.0,
            armor,
            ..Self::default()
        }
    }

    /// The panels of house blueprint `root`, with its `building_info` blueprint `info`.
    /// `None` when the house does not use the panel health system.
    pub fn decode(root: &RgdTable, info: &RgdTable) -> Option<Self> {
        let ext = root.get("building_destruction_ext")?.as_table()?;
        if ext
            .get("use_panel_health_system")
            .and_then(RgdValue::as_bool)
            != Some(true)
        {
            return None;
        }
        let bag = info.get("building_info_bag")?.as_table()?;
        // One `weapon_type` entry, or several under the same key.
        let immune = |kind: &str| {
            bag.get("weapon_immunities")
                .and_then(RgdValue::as_table)
                .is_some_and(|t| t.entries.iter().any(|e| e.value.as_str() == Some(kind)))
        };
        let mut boxes = Vec::new();
        for panel in ext
            .get("Building")?
            .as_table()?
            .entries
            .iter()
            .filter_map(|e| e.value.as_table())
        {
            let Some(verts) = panel.get("verts").and_then(RgdValue::as_table) else {
                continue;
            };
            let mut b = [f32::MAX, f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MIN];
            for v in verts.entries.iter().filter_map(|e| e.value.as_table()) {
                let at = |key| v.get_by_hash(key).and_then(num).unwrap_or(0.0);
                // `S_x`: local x -> -x, like the garrison markers.
                for (i, c) in [-at(KEY_VERT_X), at(KEY_VERT_Y), at(KEY_VERT_Z)]
                    .into_iter()
                    .enumerate()
                {
                    b[i] = b[i].min(c);
                    b[i + 3] = b[i + 3].max(c);
                }
            }
            if b[0] <= b[3] {
                boxes.push(b);
            }
        }
        // The archive's table order is by key hash; keep one order on every machine.
        boxes.sort_by(|a, b| {
            a.iter()
                .zip(b)
                .map(|(x, y)| x.total_cmp(y))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Some(Self {
            panel_health: bag.get("panel_health").and_then(num).filter(|h| *h > 0.0)?,
            min_damage: bag.get("min_damage").and_then(num).unwrap_or(0.0),
            small_arms_immune: immune("small_arms"),
            flame_immune: immune("flame"),
            armor: root
                .get_path(&["health_ext", "armor"])
                .and_then(num)
                .unwrap_or(0.0),
            death_percentage: ext
                .get("panel_death_percentage")
                .and_then(num)
                .unwrap_or(50.0),
            boxes,
        })
    }

    /// Panel health the house loses before it falls; `None` without panels.
    pub fn hitpoints(&self) -> Option<f32> {
        let panels = (self.boxes.len() as f32 * self.death_percentage / 100.0).ceil();
        (panels > 0.0).then_some(panels * self.panel_health)
    }

    /// The same panels under a placement scale.
    pub(crate) fn scaled(&self, sx: f32, sz: f32) -> Self {
        let boxes = self
            .boxes
            .iter()
            .map(|b| [b[0] * sx, b[1], b[2] * sz, b[3] * sx, b[4], b[5] * sz])
            .collect();
        Self {
            boxes,
            ..self.clone()
        }
    }

    /// Distance from `p` to panel `b`, and the panel's nearest point.
    fn reach(b: &[f32; 6], p: [f32; 3]) -> (f32, [f32; 3]) {
        let q = [0, 1, 2].map(|i| p[i].clamp(b[i], b[i + 3]));
        let d = [0, 1, 2]
            .map(|i| (p[i] - q[i]).powi(2))
            .iter()
            .sum::<f32>()
            .sqrt();
        (d, q)
    }

    /// `p` moved onto the nearest panel.
    fn onto_wall(&self, p: [f32; 3]) -> [f32; 3] {
        self.boxes
            .iter()
            .map(|b| Self::reach(b, p))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(p, |(_, q)| q)
    }

    /// Height of the roof over `(x, z)`, or of the whole house where nothing is above.
    fn roof_over(&self, x: f32, z: f32) -> f32 {
        let top =
            |boxes: &mut dyn Iterator<Item = &[f32; 6]>| boxes.map(|b| b[4]).max_by(f32::total_cmp);
        top(&mut self
            .boxes
            .iter()
            .filter(|b| x >= b[0] && x <= b[3] && z >= b[2] && z <= b[5]))
        .or_else(|| top(&mut self.boxes.iter()))
        .unwrap_or(0.0)
    }

    /// `(health lost, whether a panel went in one blow)` when a blast at `p` deals
    /// `damage(distance)`. The panel it bursts on takes it at its face; the splash on the
    /// others is measured to their middles.
    fn blast(&self, p: [f32; 3], damage: &dyn Fn(f32) -> f32) -> (f32, bool) {
        let mut lost = 0.0;
        let mut broke = false;
        let face = |b: &[f32; 6]| Self::reach(b, p).0;
        let struck = (0..self.boxes.len())
            .min_by(|&i, &j| face(&self.boxes[i]).total_cmp(&face(&self.boxes[j])));
        for (i, b) in self.boxes.iter().enumerate() {
            let middle = [0, 1, 2]
                .map(|k| (p[k] - 0.5 * (b[k] + b[k + 3])).powi(2))
                .iter()
                .sum::<f32>()
                .sqrt();
            let hit = damage(if Some(i) == struck { face(b) } else { middle });
            if hit >= self.min_damage && hit > 0.0 {
                lost += hit.min(self.panel_health);
                broke |= hit >= self.panel_health;
            }
        }
        (lost, broke)
    }
}

impl WorldBuilding {
    /// World `(x, z)` -> local footprint coordinates.
    fn world_to_local(&self, x: f32, z: f32) -> (f32, f32) {
        let (s, c) = self.footprint_yaw.psin_cos();
        let (dx, dz) = (x - self.x, z - self.z);
        (dx * c + dz * s, -dx * s + dz * c)
    }
}

impl SimWorld {
    /// The wall panels of house `id` (an ordinary house without any when it has no live data).
    pub fn house_panels(&self, id: u32) -> std::borrow::Cow<'_, HousePanels> {
        use std::borrow::Cow;
        self.m70
            .houses
            .get(&id)
            .map_or_else(|| Cow::Owned(HousePanels::default()), Cow::Borrowed)
    }

    /// A shell, grenade or bomb of `radius` and centre `damage` bursts at `(x, z)`: every
    /// house in reach loses what its panels take. `shell` is the firing weapon's own blast,
    /// when a gun fired it.
    #[allow(clippy::too_many_arguments, reason = "one blast, flat")]
    pub(crate) fn blast_houses(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        aoe: &AoeProfile,
        shell: Option<crate::combat::structure_armor::BlastShell>,
        source: Option<&DamageSource>,
    ) {
        let gun = source
            .filter(|s| s.is_mortar)
            .and_then(|s| s.squad_id)
            .and_then(|id| self.squads.get(&id));
        let pen = shell.as_ref().map_or_else(
            || class_penetration(source, damage),
            |s| s.profile.aoe_penetration,
        );
        let (damage, bands) = match (shell, gun) {
            (Some(s), _) => (s.damage, s.profile.building_damage),
            (None, Some(g)) => (damage, g.weapon.structure.building_damage),
            (None, None)
                if radius >= HEAVY_SHELL_RADIUS_M
                    && source.is_none_or(|s| s.squad_id.is_none()) =>
            {
                (damage, HEAVY_SHELL_BUILDING_DAMAGE)
            }
            _ => (damage, [1.0; 3]),
        };
        let radius = radius.max(0.5);
        let aoe = *aoe;
        self.blast_houses_with(
            x,
            z,
            radius,
            source,
            &|d| band(pen, &aoe, d, radius),
            &|d| {
                if d > radius {
                    0.0
                } else {
                    damage * aoe.falloff(d, radius) * band(bands, &aoe, d, radius)
                }
            },
        );
    }

    /// [`Self::blast_houses`] with the penetration and damage `d` metres from the burst.
    pub(crate) fn blast_houses_with(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        source: Option<&DamageSource>,
        penetration: &dyn Fn(f32) -> f32,
        damage: &dyn Fn(f32) -> f32,
    ) {
        if damage(0.0) <= 0.0 {
            return;
        }
        let firer = source
            .and_then(|s| s.squad_id)
            .and_then(|id| self.squads.get(&id))
            .map(|s| (s.x, s.z));
        let indirect = source.is_some_and(indirect_fire);
        // Explosions blow glass out further than they hurt walls (Milestone 31).
        let near: Vec<u32> = self
            .world_buildings
            .iter()
            .filter(|b| {
                let reach = b.radius + radius.max(WORLD_BUILDING_BLAST_PAD);
                !b.destroyed && dist_sq(b.x, b.z, x, z) <= reach * reach
            })
            .map(|b| b.id)
            .collect();
        for id in near {
            let Some(b) = self.world_buildings.iter().find(|b| b.id == id) else {
                continue;
            };
            let max_hp = b.max_hp;
            let panels = self.house_panels(id);
            let (lost, broke) = if panels.boxes.is_empty() {
                let gap = footprint_gap(b, x, z);
                let armor = panels.armor;
                drop(panels);
                let through = damage(gap) > 0.0
                    && (armor <= 0.0
                        || shot_penetrates(
                            self.structure_roll(id),
                            penetration_ratio(penetration(gap), armor),
                        ));
                (if through { damage(gap) } else { 0.0 }, false)
            } else {
                let (lx, lz) = b.world_to_local(x, z);
                let burst = match (b.footprint_contains(x, z, 0.0), firer) {
                    (true, _) if indirect => [lx, panels.roof_over(lx, lz), lz],
                    // A direct shell into the house bursts on the wall that faces the gun.
                    (true, Some(gun)) if !b.footprint_contains(gun.0, gun.1, 0.0) => {
                        let (gx, gz) = b.world_to_local(gun.0, gun.1);
                        let (hw, hd) = b.footprint_half_extents();
                        let (dx, dz) = (gx - lx, gz - lz);
                        let edge = |p: f32, d: f32, h: f32| {
                            if d.abs() < 1.0e-4 {
                                1.0
                            } else {
                                (h.copysign(d) - p) / d
                            }
                        };
                        let t = edge(lx, dx, hw).min(edge(lz, dz, hd)).clamp(0.0, 1.0);
                        panels.onto_wall([lx + dx * t, WALL_HIT_HEIGHT_M, lz + dz * t])
                    }
                    _ => [lx, GROUND_BURST_HEIGHT_M, lz],
                };
                panels.blast(burst, damage)
            };
            let breach = if broke { max_hp } else { lost };
            if lost > 0.0 {
                self.note_house_breach(id, x, z, breach, source);
            }
            self.shatter_windows_from_blast(id, x, z, firer);
            self.apply_world_structure_damage(id, lost, source);
        }
    }

    /// Structural damage of small-arms fire that dealt a garrison of house `id` `total`:
    /// nothing on masonry and plaster, or from a bullet under the panels' minimum.
    pub(crate) fn small_arms_on_house(&self, id: Option<u32>, round: f32, total: f32) -> f32 {
        let Some(id) = id else { return 0.0 };
        let panels = self.house_panels(id);
        if panels.small_arms_immune || round < panels.min_damage {
            0.0
        } else {
            total * GARRISON_SMALL_ARMS_MULT
        }
    }

    /// Structural damage of `flame` damage on house `id`: none on stone.
    pub(crate) fn flame_on_house(&self, id: u32, flame: f32) -> f32 {
        if self.house_panels(id).flame_immune {
            0.0
        } else {
            flame
        }
    }

    /// Take `per_mille` thousandths of its full strength off house `id`: damage the archive
    /// gives no figure for (an open fire, a hull scraping along the wall, a demolition
    /// charge), authored against the plain 1000-hitpoint house.
    pub(crate) fn wear_house(&mut self, id: u32, per_mille: f32, source: Option<&DamageSource>) {
        let Some(b) = self.world_buildings.iter().find(|b| b.id == id) else {
            return;
        };
        self.apply_world_structure_damage(id, per_mille * b.max_hp / WORLD_BUILDING_HP, source);
    }

    /// A satchel going off at `(x, z)` ([`satchel_structure_damage`] on every panel).
    pub(crate) fn satchel_on_houses(&mut self, x: f32, z: f32, source: Option<&DamageSource>) {
        let pen = class_penetration(source, SATCHEL_DAMAGE)[0];
        let source = source.filter(|s| !indirect_fire(s));
        self.blast_houses_with(
            x,
            z,
            SATCHEL_BLAST_RADIUS,
            source,
            &|_| pen,
            &satchel_structure_damage,
        );
    }
}

/// Fire that comes down on the roof.
fn indirect_fire(s: &DamageSource) -> bool {
    s.is_mortar || matches!(s.role, SquadRole::Mortar | SquadRole::RocketArtillery)
}
