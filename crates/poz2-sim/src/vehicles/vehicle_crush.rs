//! Milestone 70 (sim lane): what a hull drives over, drives round and leaves behind
//! (BUG-291), and engineers cutting the map's own barbed wire (BUG-287).
//!
//! Retail gives every entity an `impass_ext` triple (light, medium, heavy) and every vehicle
//! a `crush_ext` class. A vehicle of the class or above drives over the entity and breaks
//! it; one below is stopped. The values here are live `AttribArchive.sga` 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use poz2_map::CrushTier;

use crate::cover::tank_trap_cover::TANK_TRAP_HALF_EXTENT_M;
use crate::match_play::queued_orders::mix_u64;
use crate::protocol::{FieldDefense, FieldDefenseKind, defense_axis};
use crate::squad_kits::RetailAbilitySpec;
use crate::{
    ExplosionEvent, OrderKind, PlayerId, SIM_DT, SimWorld, Squad, SquadId, SquadRole, TickerKind,
    dist_sq,
};

/// What went under a hull or a wire cutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CrushKind {
    /// A fence, hedge, wall, crate or other destructible map prop.
    MapProp,
    /// A heavy hedgerow broken open by a heavy tank.
    Hedgerow,
    /// Map-placed barbed wire or another solid map prop.
    SolidProp,
    /// A sandbag wall somebody built.
    Sandbags,
    /// Barbed wire somebody built.
    BarbedWire,
    /// A destroyed vehicle's hull.
    Wreck,
    /// Barbed wire an engineer cut by hand ([`SimWorld::squad_can_cut_wire`]).
    WireCut,
}

/// Something crushed or cut, for the renderer's debris and the audio. Kept for
/// [`CRUSH_EVENT_TICKS`] with a unique rising `id`, so a frame can skip ticks and still draw
/// each once. Not part of the state hash.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CrushEvent {
    pub id: u64,
    pub tick: u64,
    pub kind: CrushKind,
    /// Where the broken thing stood.
    pub x: f32,
    pub z: f32,
    /// Direction the hull was driving (`atan2(dx, dz)`); the cutter's facing for wire.
    pub yaw: f32,
    /// The vehicle or engineer squad that did it.
    pub by: SquadId,
    /// `PlacedEntity::id` of a map prop, `FieldDefense::id` of a built defense, or
    /// `TankWreck::id` of a hull.
    pub source_id: u32,
    /// The crush class the thing needed.
    pub tier: CrushTier,
}

/// Ticks a [`CrushEvent`] stays in [`crate::abilities::bulletin_effects::M70State::crush_events`] (2 s).
pub const CRUSH_EVENT_TICKS: u64 = 2 * crate::SIM_TICK_HZ as u64;

/// Half length and half width (m) of a hull of crush class `tier`.
pub fn hull_half_extents(tier: CrushTier) -> (f32, f32) {
    match tier {
        CrushTier::Light => (2.3, 1.05),
        CrushTier::Medium => (2.9, 1.4),
        CrushTier::Heavy | CrushTier::Uncrushable => (3.4, 1.7),
    }
}

/// An oriented box on the ground: centre, unit vector along it, half extents.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GroundBox {
    pub x: f32,
    pub z: f32,
    pub ax: f32,
    pub az: f32,
    pub half_len: f32,
    pub half_width: f32,
}

impl GroundBox {
    /// The hull of `sq`.
    pub fn hull(sq: &Squad) -> Self {
        let (half_len, half_width) = hull_half_extents(sq.crush_tier().unwrap_or(CrushTier::Light));
        let (ax, az) = sq.facing_yaw.psin_cos();
        Self {
            x: sq.x,
            z: sq.z,
            ax,
            az,
            half_len,
            half_width,
        }
    }

    /// `(along, across)` of a world point.
    pub fn local(&self, x: f32, z: f32) -> (f32, f32) {
        let (dx, dz) = (x - self.x, z - self.z);
        (dx * self.ax + dz * self.az, dx * self.az - dz * self.ax)
    }

    /// Distance from a point to the box (0 inside).
    pub fn distance(&self, x: f32, z: f32) -> f32 {
        let (a, c) = self.local(x, z);
        let (da, dc) = (
            (a.abs() - self.half_len).max(0.0),
            (c.abs() - self.half_width).max(0.0),
        );
        (da * da + dc * dc).sqrt()
    }

    /// Whether the two boxes touch (separating axis test).
    pub fn touches(&self, o: &Self) -> bool {
        let (dx, dz) = (o.x - self.x, o.z - self.z);
        let axes = [
            (self.ax, self.az),
            (self.az, -self.ax),
            (o.ax, o.az),
            (o.az, -o.ax),
        ];
        axes.iter().all(|&(ux, uz)| {
            let reach = |b: &Self| {
                b.half_len * (b.ax * ux + b.az * uz).abs()
                    + b.half_width * (b.az * ux - b.ax * uz).abs()
            };
            (dx * ux + dz * uz).abs() <= reach(self) + reach(o)
        })
    }

    /// Where a point inside the box grown by `pad` leaves it by the shortest way.
    fn push_out(&self, pad: f32, x: f32, z: f32) -> Option<(f32, f32)> {
        let (a, c) = self.local(x, z);
        let (hl, hw) = (self.half_len + pad, self.half_width + pad);
        if a.abs() >= hl || c.abs() >= hw {
            return None;
        }
        let side = |v: f32, h: f32| if v < 0.0 { -h } else { h };
        let (na, nc) = if hl - a.abs() < hw - c.abs() {
            (side(a, hl), c)
        } else {
            (a, side(c, hw))
        };
        Some((
            self.x + na * self.ax + nc * self.az,
            self.z + na * self.az - nc * self.ax,
        ))
    }
}

/// `impass_ext` of a built field defense: the lightest class that crushes it. Wire is
/// 0,0,0 except the OKW reinforced fence (1,0,0), sandbags are 1,0,0, and a finished tank
/// trap is 1,1,1: no vehicle drives over one, however heavy.
/// Only the Sturmpioneers' wire is the reinforced one: [`FieldDefense::crush_tier`] tells it
/// from the Volksgrenadiers' Razor Wire.
pub fn built_defense_crush_tier(
    kind: FieldDefenseKind,
    faction: crate::Faction,
) -> Option<CrushTier> {
    match kind {
        FieldDefenseKind::BarbedWire if faction == crate::Faction::Okw => Some(CrushTier::Medium),
        FieldDefenseKind::BarbedWire => Some(CrushTier::Light),
        FieldDefenseKind::Sandbags => Some(CrushTier::Medium),
        FieldDefenseKind::TankTrap => Some(CrushTier::Uncrushable),
        _ => None,
    }
}

/// Something on the ground that stops hulls below a crush class.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VehicleBar {
    pub shape: GroundBox,
    /// The lightest class that drives over it.
    pub tier: CrushTier,
    /// How far (m) outside the box a stopped hull's centre is held.
    pub pad: f32,
}

/// How far outside a built defense's box a stopped hull's centre is held (m).
const DEFENSE_VEHICLE_PAD_M: f32 = 1.5;
/// The same for a tank trap: its box is small, and hulls stay 3 m off its centre.
const TANK_TRAP_PAD_M: f32 = 1.9;
/// A built defense stands in a vehicle's way from this build progress on; below it any
/// vehicle flattens the blueprint ([`crate::construction::defense_blueprints`]).
const SOLID_BUILD_PROGRESS: f32 = 0.5;
/// Ticks between two re-plans of a vehicle held off by something it cannot crush.
const BAR_REPLAN_TICKS: u8 = 12;

/// Live `*_barbed_wire_cutting_ability_*`: the wire falls after `delay` 4.5 s.
pub const WIRE_CUT_SECS: f32 = 4.5;
/// `received_accuracy_modifier` on a squad cutting wire.
pub const WIRE_CUT_RECEIVED_ACCURACY: f32 = 2.0;
/// `received_damage_modifier` on a squad cutting wire.
pub const WIRE_CUT_RECEIVED_DAMAGE: f32 = 3.0;
/// How close (m) to the wire's box the cutters kneel: the ability's `range` 1 to 2 m from
/// one man plus the squad's spread round its centre.
pub const WIRE_CUT_REACH_M: f32 = 2.5;

/// The wire a squad was sent to cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WireTarget {
    /// `PlacedEntity::id` of wire the map maker placed.
    Map(u32),
    /// `FieldDefense::id` of wire somebody built.
    Built(u32),
}

/// A squad walking to wire or cutting it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WireCutJob {
    pub target: WireTarget,
    /// Seconds cut so far, out of [`WIRE_CUT_SECS`]; 0 while walking there.
    pub progress_secs: f32,
    /// The effect on the cutters is running.
    pub cutting: bool,
}

/// A piece of map-placed barbed wire still standing.
#[derive(Debug, Clone, PartialEq)]
pub struct MapWire {
    /// `PlacedEntity::id`, for [`crate::SimCommand::CutMapWire`].
    pub prop_id: u32,
    pub shape: GroundBox,
}

const WIRE_CUT_BUFF: &str = "m70_wire_cutting";

/// Whether map prop `ebp` (blueprint path or stem) is barbed wire engineers can cut. The
/// out-of-bounds fence (`oob_barbed_wire_01`) is the map's edge and stays.
pub fn is_map_barbed_wire(ebp: &str) -> bool {
    let stem = ebp.rsplit(['/', '\\']).next().unwrap_or(ebp);
    stem.trim_end_matches(".rgd")
        .to_ascii_lowercase()
        .starts_with("barbed_wire")
}

/// Whether kit ability `a` is a retail wire cutter.
pub fn is_wire_cutter(a: &RetailAbilitySpec) -> bool {
    a.stem.contains("wire_cutting")
}

impl SimWorld {
    pub(crate) fn note_crush(
        &mut self,
        kind: CrushKind,
        at: (f32, f32),
        yaw: f32,
        by: SquadId,
        source_id: u32,
        tier: CrushTier,
    ) {
        self.m70.next_crush_id += 1;
        self.m70.crush_events.push(CrushEvent {
            id: self.m70.next_crush_id,
            tick: self.tick,
            kind,
            x: at.0,
            z: at.1,
            yaw,
            by,
            source_id,
            tier,
        });
    }

    pub(crate) fn expire_crush_events(&mut self) {
        let tick = self.tick;
        self.m70
            .crush_events
            .retain(|e| tick.saturating_sub(e.tick) < CRUSH_EVENT_TICKS);
    }

    /// Vehicle `by` rolls over `(x, z)`: flatten the map props its class crushes under the
    /// hull, and note each for the renderer.
    pub(crate) fn crush_under_hull(&mut self, by: SquadId) {
        let Some(sq) = self.squads.get(&by) else {
            return;
        };
        let Some(tier) = sq.crush_tier() else { return };
        let (x, z, wheeled) = (sq.x, sq.z, sq.uses_wheeled_drive());
        let drive = crate::vehicles::vehicle_facing::drives_reversed(sq);
        let yaw = if drive {
            crate::wrap_angle(sq.facing_yaw + std::f32::consts::PI)
        } else {
            sq.facing_yaw
        };
        let hull = GroundBox::hull(sq);
        // Solid props (map wire, lamps, campfires): the hull itself touches them.
        let touched: Vec<(u32, f32, f32, CrushTier)> = self
            .nav
            .solids()
            .iter()
            .filter(|s| s.tier.crushed_by(tier))
            .filter(|s| {
                let shape = GroundBox {
                    x: s.x,
                    z: s.z,
                    ax: s.tangent_x,
                    az: s.tangent_z,
                    half_len: s.half_len,
                    half_width: s.half_depth,
                };
                dist_sq(s.x, s.z, x, z) <= 15.0 * 15.0 && hull.touches(&shape)
            })
            .map(|s| (s.entity_id, s.x, s.z, s.tier))
            .collect();
        if !touched.is_empty() {
            let ids: Vec<u32> = touched.iter().map(|t| t.0).collect();
            self.nav.remove_solids(&ids);
            self.destroyed_props.extend(ids);
            for (id, px, pz, t) in touched {
                self.note_crush(CrushKind::SolidProp, (px, pz), yaw, by, id, t);
            }
        }
        let radius = if wheeled {
            WHEELED_CRUSH_RADIUS_M
        } else {
            crate::battlefield_terrain::CRUSH_PROP_RADIUS_M
        };
        let reach = crate::battlefield_terrain::CRUSH_PROP_RADIUS_M;
        let near: Vec<(u32, f32, f32, bool, CrushTier)> = self
            .map
            .cover
            .objects
            .iter()
            .filter(|o| {
                o.distance_to_line(x, z) <= reach || dist_sq(o.x, o.z, x, z) <= reach * reach
            })
            .map(|o| (o.entity_id, o.x, o.z, o.is_heavy_hedgerow(), o.crush_tier))
            .collect();
        if near.is_empty() {
            return;
        }
        let gone = self.crush_props_within(x, z, tier, radius);
        for (id, px, pz, hedge, t) in near {
            if gone.contains(&id) {
                let kind = if hedge {
                    CrushKind::Hedgerow
                } else {
                    CrushKind::MapProp
                };
                self.note_crush(kind, (px, pz), yaw, by, id, t);
            }
        }
    }

    /// The ground box of sandbags, wire or a tank trap somebody built. Live `simbox` half
    /// extents: wire 2.13 x 0.5 m, tank traps 1.1 x 1.1 m, sandbags by their blueprint.
    pub fn built_defense_box(&self, d: &FieldDefense) -> GroundBox {
        let (half_len, half_width) = match d.kind {
            FieldDefenseKind::Sandbags => self.retail_sandbag_half_extents(d),
            FieldDefenseKind::BarbedWire => (2.13, 0.5),
            _ => (TANK_TRAP_HALF_EXTENT_M, TANK_TRAP_HALF_EXTENT_M),
        };
        let (ax, az) = defense_axis(d.yaw);
        GroundBox {
            x: d.x,
            z: d.z,
            ax,
            az,
            half_len,
            half_width,
        }
    }

    /// Moving hulls break the sandbags and wire their class crushes, on contact. Cover and
    /// nav cells clear at once.
    pub(crate) fn crush_built_defenses(&mut self) {
        let crushers: Vec<(SquadId, GroundBox, CrushTier)> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0 && s.cur_speed > 0.05 && s.role.is_vehicle() && s.boarded_in.is_none()
            })
            .filter_map(|s| Some((s.id, GroundBox::hull(s), s.crush_tier()?)))
            .collect();
        if crushers.is_empty() {
            return;
        }
        let mut crushed = Vec::new();
        for d in self.field_defenses.iter().filter(|d| !d.destroyed) {
            let Some(tier) = d.crush_tier() else {
                continue;
            };
            let shape = self.built_defense_box(d);
            let by = crushers.iter().find(|(_, hull, class)| {
                tier.crushed_by(*class)
                    && dist_sq(hull.x, hull.z, d.x, d.z) <= 12.0 * 12.0
                    && hull.touches(&shape)
            });
            if let Some((by, hull, _)) = by {
                crushed.push((d.id, d.kind, d.x, d.z, *by, hull.ax.patan2(hull.az), tier));
            }
        }
        for (id, kind, x, z, by, yaw, tier) in crushed {
            self.remove_built_defense(id);
            let kind = if kind == FieldDefenseKind::Sandbags {
                CrushKind::Sandbags
            } else {
                CrushKind::BarbedWire
            };
            self.note_crush(kind, (x, z), yaw, by, id, tier);
        }
    }

    /// Take built defense `id` off the field: its cover and nav cells clear at once.
    fn remove_built_defense(&mut self, id: u32) {
        let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == id) else {
            return;
        };
        d.destroyed = true;
        d.hp = 0.0;
        let (x, z) = (d.x, d.z);
        self.retail_placed.remove(&id);
        self.restore_defense_cover(id);
        self.nav.clear_vaultable_near(x, z, 2.0);
        self.refresh_built_wire();
    }

    /// Moving hulls shatter the wrecks their class crushes on contact (retail `impass_ext`
    /// of the wreck blueprint): light-vehicle hulls go under anything, medium hulls under
    /// medium and heavy tanks, heavy hulls under heavy tanks only.
    pub(crate) fn crush_wrecks(&mut self) {
        if self.wrecks.is_empty() {
            return;
        }
        let crushers: Vec<(SquadId, GroundBox)> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.role.is_vehicle()
                    && s.boarded_in.is_none()
                    && s.cur_speed >= 0.5
                    && !s.wheels_spinning()
            })
            .map(|s| (s.id, GroundBox::hull(s)))
            .collect();
        let mut gone = Vec::new();
        for (i, w) in self.wrecks.iter().enumerate() {
            let shape = wreck_box(w);
            let by = crushers
                .iter()
                .find(|(id, hull)| hull.touches(&shape) && self.vehicle_crushes_wreck(*id, w));
            if let Some(&(by, hull)) = by {
                gone.push((i, by, hull.ax.patan2(hull.az)));
            }
        }
        for (i, by, yaw) in gone.into_iter().rev() {
            let w = self.wrecks.remove(i);
            self.explosions.push(ExplosionEvent {
                x: w.x,
                z: w.z,
                radius: 3.5,
                remaining_secs: 0.45,
            });
            let tier = crate::vehicles::vehicle_wrecks::wreck_profile(&w.retail_squad, &w.display_name).crush;
            self.note_crush(CrushKind::Wreck, (w.x, w.z), yaw, by, w.id, tier);
            self.last_crushed_wrecks.push(w);
        }
    }

    /// Wrecks and built defenses that stop some hulls.
    pub fn vehicle_bars(&self) -> Vec<VehicleBar> {
        let wrecks = self.wrecks.iter().map(|w| VehicleBar {
            shape: wreck_box(w),
            tier: crate::vehicles::vehicle_wrecks::wreck_profile(&w.retail_squad, &w.display_name).crush,
            pad: crate::vehicles::vehicle_wrecks::WRECK_VEHICLE_PAD_M,
        });
        let built = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.build_progress >= SOLID_BUILD_PROGRESS)
            .filter_map(|d| {
                let tier = d.crush_tier()?;
                let pad = if d.kind == FieldDefenseKind::TankTrap {
                    TANK_TRAP_PAD_M
                } else {
                    DEFENSE_VEHICLE_PAD_M
                };
                Some(VehicleBar {
                    shape: self.built_defense_box(d),
                    tier,
                    pad,
                })
            });
        // Nothing is lighter than a light vehicle: what it crushes bars nobody.
        wrecks
            .chain(built)
            .filter(|b| b.tier > CrushTier::Light)
            .collect()
    }

    /// Before movement: the planner knows every wreck and defense a hull cannot crush, and a
    /// vehicle whose route a new one fell across plans round it.
    pub(crate) fn refresh_vehicle_bars(&mut self) {
        let bars = self.vehicle_bars();
        if bars == self.m70.bars {
            return;
        }
        self.nav.set_vehicle_bars(&bars);
        let grew = bars.iter().any(|b| !self.m70.bars.contains(b));
        self.m70.bars = bars;
        if !grew {
            return;
        }
        let nav = &self.nav;
        for sq in self.squads.values_mut() {
            if !sq.role.is_vehicle() || sq.models == 0 || sq.waypoints.is_empty() {
                continue;
            }
            let agent = sq.nav_agent();
            let mut from = (sq.x, sq.z);
            let crosses = sq.waypoints.iter().any(|&to| {
                let hit = nav.leg_hits_vehicle_bar(from, to, agent);
                from = to;
                hit
            });
            if crosses {
                replan(sq, nav);
            }
        }
    }

    /// Whether something `sq`'s hull cannot crush keeps its centre off `(x, z)`.
    pub(crate) fn vehicle_barred_at(&self, sq: &Squad, x: f32, z: f32) -> bool {
        let class = Self::vehicle_crush_class(sq);
        self.m70
            .bars
            .iter()
            .any(|b| !b.tier.crushed_by(class) && b.shape.push_out(b.pad, x, z).is_some())
    }

    /// Hold vehicles outside what they cannot crush, and plan them round it.
    pub(crate) fn hold_vehicles_off_bars(&mut self) {
        if self.m70.bars.is_empty() {
            return;
        }
        let nav = &self.nav;
        for sq in self.squads.values_mut() {
            if !sq.role.is_vehicle() || sq.models == 0 || sq.boarded_in.is_some() {
                continue;
            }
            let class = Self::vehicle_crush_class(sq);
            let mut held = false;
            for b in &self.m70.bars {
                if b.tier.crushed_by(class) {
                    continue;
                }
                if let Some((nx, nz)) = b.shape.push_out(b.pad, sq.x, sq.z) {
                    sq.x = nx;
                    sq.z = nz;
                    held = true;
                }
            }
            if held && sq.nav_repath_cd == 0 && !sq.waypoints.is_empty() {
                replan(sq, nav);
                sq.nav_repath_cd = BAR_REPLAN_TICKS;
            }
        }
    }

    // ------------------------------------------------------------- BUG-287: wire cutting

    /// Standing map-placed barbed wire.
    pub fn map_wires(&self) -> Vec<MapWire> {
        self.nav
            .solids()
            .iter()
            .filter(|s| {
                self.map
                    .placed_entities
                    .iter()
                    .find(|e| e.id == s.entity_id)
                    .is_some_and(|e| is_map_barbed_wire(&e.ebp_name))
            })
            .map(|s| MapWire {
                prop_id: s.entity_id,
                shape: GroundBox {
                    x: s.x,
                    z: s.z,
                    ax: s.tangent_x,
                    az: s.tangent_z,
                    half_len: s.half_len,
                    half_width: s.half_depth,
                },
            })
            .collect()
    }

    /// The standing map wire nearest `(x, z)` whose box lies within `radius` metres: what a
    /// click there cuts ([`crate::SimCommand::CutMapWire`]).
    pub fn map_wire_at(&self, x: f32, z: f32, radius: f32) -> Option<MapWire> {
        self.map_wires()
            .into_iter()
            .map(|w| (w.shape.distance(x, z), w))
            .filter(|(d, _)| *d <= radius)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.prop_id.cmp(&b.1.prop_id)))
            .map(|(_, w)| w)
    }

    /// Whether squad `squad_id` carries wire cutters now: its command card has a retail
    /// wire-cutting ability and the upgrade that ability needs (a minesweeper for Combat
    /// Engineers, Pioneers and Rear Echelon; the repair package for Sturmpioneers; nothing
    /// for Assault Engineers). A squad with no retail card needs a minesweeper.
    pub fn squad_can_cut_wire(&self, squad_id: SquadId) -> bool {
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.models > 0 && !s.retreating)
        else {
            return false;
        };
        match self.squad_kit(sq) {
            Some(kit) => kit
                .abilities
                .iter()
                .any(|a| is_wire_cutter(a) && self.ability_lock(sq, a).is_none()),
            None => sq.role == SquadRole::Pioneer && sq.has_minesweeper,
        }
    }

    /// Whether squad `squad_id`'s card has wire cutters it cannot use yet: they come with the
    /// minesweeper, or the repair package of Sturmpioneers.
    pub fn squad_wire_cutters_locked(&self, squad_id: SquadId) -> bool {
        self.squads
            .get(&squad_id)
            .filter(|s| s.models > 0)
            .is_some_and(|sq| {
                self.squad_kit(sq)
                    .is_some_and(|k| k.abilities.iter().any(is_wire_cutter))
                    && !self.squad_can_cut_wire(squad_id)
            })
    }

    fn wire_box(&self, t: WireTarget) -> Option<GroundBox> {
        match t {
            WireTarget::Map(id) => self
                .map_wires()
                .into_iter()
                .find(|w| w.prop_id == id)
                .map(|w| w.shape),
            WireTarget::Built(id) => self
                .field_defenses
                .iter()
                .find(|d| d.id == id && !d.destroyed && d.kind == FieldDefenseKind::BarbedWire)
                .map(|d| self.built_defense_box(d)),
        }
    }

    /// [`crate::SimCommand::CutMapWire`]: walk to the wire and cut it.
    pub(crate) fn order_cut_map_wire(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        prop_id: u32,
    ) -> bool {
        if self
            .squads
            .get(&squad_id)
            .is_none_or(|s| s.owner != player_id)
            || !self.squad_can_cut_wire(squad_id)
        {
            return false;
        }
        self.start_wire_cut(squad_id, WireTarget::Map(prop_id))
    }

    /// The wire-cutting ability aimed at `aim`: the wire nearest it, built or on the map.
    pub(crate) fn cut_wire_at(&mut self, squad_id: SquadId, aim: (f32, f32), reach: f32) -> bool {
        let map = self
            .map_wire_at(aim.0, aim.1, reach)
            .map(|w| (w.shape.distance(aim.0, aim.1), WireTarget::Map(w.prop_id)));
        let built = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.kind == FieldDefenseKind::BarbedWire)
            .map(|d| {
                (
                    self.built_defense_box(d).distance(aim.0, aim.1),
                    WireTarget::Built(d.id),
                )
            })
            .filter(|(d, _)| *d <= reach)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let target = match (map, built) {
            (Some(m), Some(b)) => Some(if b.0 <= m.0 { b.1 } else { m.1 }),
            (m, b) => m.or(b).map(|t| t.1),
        };
        target.is_some_and(|t| self.start_wire_cut(squad_id, t))
    }

    fn start_wire_cut(&mut self, squad_id: SquadId, target: WireTarget) -> bool {
        let (Some(shape), Some(sq)) = (self.wire_box(target), self.squads.get(&squad_id)) else {
            return false;
        };
        let (sx, sz, owner) = (sq.x, sq.z, sq.owner);
        self.end_wire_cut(squad_id);
        self.release_garrison_for_order(owner, squad_id);
        if shape.distance(sx, sz) > WIRE_CUT_REACH_M {
            // Kneel a metre off the near face, beside where the squad comes from.
            let (a, c) = shape.local(sx, sz);
            let a = a.clamp(-shape.half_len, shape.half_len);
            let c = (shape.half_width + 1.2).copysign(if c == 0.0 { 1.0 } else { c });
            let (gx, gz) = (
                shape.x + a * shape.ax + c * shape.az,
                shape.z + a * shape.az - c * shape.ax,
            );
            self.m44_walk_to(squad_id, gx, gz);
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.focus_target = None;
        }
        self.m70.wire_cuts.insert(
            squad_id,
            WireCutJob {
                target,
                progress_secs: 0.0,
                cutting: false,
            },
        );
        true
    }

    /// Drop squad `squad_id`'s wire job, if it has one.
    pub(crate) fn end_wire_cut(&mut self, squad_id: SquadId) {
        if self
            .m70
            .wire_cuts
            .remove(&squad_id)
            .is_some_and(|j| j.cutting)
        {
            self.end_wire_cut_buff(squad_id, WIRE_CUT_BUFF);
        }
    }

    /// Squads sent to wire walk up, kneel and cut it over [`WIRE_CUT_SECS`], easy targets
    /// who do not shoot meanwhile. The piece comes off the map for everyone.
    pub(crate) fn step_wire_cuts(&mut self) {
        let jobs: Vec<(SquadId, WireCutJob)> = self
            .m70
            .wire_cuts
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (sid, job) in jobs {
            let alive = self
                .squads
                .get(&sid)
                .is_some_and(|s| s.models > 0 && !s.retreating && !s.is_pinned());
            let shape = self.wire_box(job.target);
            let (true, Some(shape)) = (alive, shape) else {
                self.end_wire_cut(sid);
                continue;
            };
            let sq = self.squads.get(&sid).expect("squad");
            let (x, z, yaw) = (sq.x, sq.z, sq.facing_yaw);
            if shape.distance(x, z) > WIRE_CUT_REACH_M {
                // Walking; a route that ended short of the wire ends the job.
                if sq.target_pos.is_none() {
                    self.end_wire_cut(sid);
                }
                continue;
            }
            if !job.cutting {
                self.m44_stop_walking(sid);
                self.start_wire_cut_buff(sid, WIRE_CUT_BUFF);
            }
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.shot_cooldown = sq.shot_cooldown.max(0.5);
                sq.desired_facing = Some((shape.x - x).patan2(shape.z - z));
            }
            let j = self.m70.wire_cuts.get_mut(&sid).expect("job");
            j.cutting = true;
            j.progress_secs += SIM_DT;
            if j.progress_secs < WIRE_CUT_SECS - 1e-4 {
                continue;
            }
            self.end_wire_cut(sid);
            let id = match job.target {
                WireTarget::Map(id) => {
                    self.nav.remove_solids(&[id]);
                    self.destroyed_props.insert(id);
                    id
                }
                WireTarget::Built(id) => {
                    self.remove_built_defense(id);
                    id
                }
            };
            self.push_ticker(shape.x, shape.z, "WIRE CUT", TickerKind::Xp);
            self.note_crush(
                CrushKind::WireCut,
                (shape.x, shape.z),
                yaw,
                sid,
                id,
                CrushTier::Light,
            );
        }
    }

    /// `received_damage_modifier` of what squad `id` is busy with.
    pub(crate) fn m70_received_damage_mult(&self, id: SquadId) -> f32 {
        if self.m70.wire_cuts.get(&id).is_some_and(|j| j.cutting) {
            WIRE_CUT_RECEIVED_DAMAGE
        } else {
            self.squads.get(&id).map_or(1.0, |s| s.m86.work_damage)
        }
    }

    pub(crate) fn hash_m70(&self, h: &mut u64) {
        for p in &self.m70.loadouts_set {
            mix_u64(h, 0x7000_0000 ^ u64::from(*p));
        }
        for (id, waited) in &self.m70.wire_gates {
            mix_u64(h, 0x7100_0000_0000 ^ u64::from(*id) ^ (u64::from(*waited) << 48));
        }
        for (sid, j) in &self.m70.wire_cuts {
            let t = match j.target {
                WireTarget::Map(id) => u64::from(id),
                WireTarget::Built(id) => u64::from(id) | 1 << 40,
            };
            mix_u64(h, u64::from(*sid) ^ (t << 20));
            mix_u64(
                h,
                u64::from(j.progress_secs.to_bits()) ^ (u64::from(j.cutting) << 40),
            );
        }
    }
}

/// A wheeled car's hull flattens fences this close to its centre (m).
const WHEELED_CRUSH_RADIUS_M: f32 = 2.4;

/// The hull `w` leaves, at the size of its own retail `wrecked_*` model.
pub(crate) fn wreck_box(w: &crate::TankWreck) -> GroundBox {
    let (ax, az) = w.yaw.psin_cos();
    let (half_len, half_width) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
    GroundBox {
        x: w.x,
        z: w.z,
        ax,
        az,
        half_len,
        half_width,
    }
}

/// Plan `sq`'s route to its goal again from where it stands.
fn replan(sq: &mut Squad, nav: &crate::NavGrid) {
    let Some(&goal) = sq.waypoints.last() else {
        return;
    };
    let path = nav.find_path_for(sq.x, sq.z, goal.0, goal.1, sq.nav_agent());
    if !path.is_empty() {
        sq.waypoints = path;
        sq.target_pos = sq.waypoints.first().copied();
    }
}

/// Wire jobs by squad.
pub type WireCuts = BTreeMap<SquadId, WireCutJob>;
