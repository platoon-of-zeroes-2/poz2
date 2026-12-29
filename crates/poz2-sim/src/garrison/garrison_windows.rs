//! Milestone 31 lane A: garrison doors, window firing positions and glass.
//!
//! Retail houses carry their garrison geometry as model markers under `marker_ext/Markers`
//! (checked against the live 4.0.24336.0 `AttribArchive.sga`): every marker with
//! `type = "combat slot"` is one garrison slot, and its `subtype` says what it is.
//! `doorway` slots are the doors (two on the eastern-rural 2x2 cottage, one on the Ardennes
//! brick terrace, two on the stone church), `medium` slots are the window firing positions
//! (ground floor `y` about 0.1-0.3 m, the upper floor about 3.0 m, church towers 4.6 and
//! 7.7 m) and `destroyed panel` slots are the ports a blown-open wall exposes. The marker
//! position keys are the same lookup2 hashes the build markers use
//! ([`construction::construction_markers::KEY_TRANSFORM_M30`] x, [`construction::construction_markers::KEY_TRANSFORM_M31`] y,
//! [`construction::construction_markers::KEY_TRANSFORM_M32`] z), and local `x` is mirrored by `S_x` exactly as
//! [`construction::construction_markers::decode_build_markers`] does so they line up with the rendered meshes.
//!
//! Each slot marker also carries the direction it looks out along (BUG-300:
//! [`construction::construction_markers::KEY_TRANSFORM_M10`], [`construction::construction_markers::KEY_TRANSFORM_M12`]), so a church's
//! clerestory or the inner wall of an L-shaped house keeps its own facing and place instead
//! of being read off the footprint rectangle.
//!
//! A house without markers (hand-built test houses, the name heuristic without a VFS) gets
//! procedural ones: a door centred on each long wall at the perimeter and windows spaced
//! along all four walls, with an upper-floor row on houses of 12 slots or more.
//!
//! What the sim does with them:
//! - **Entry**: a Garrison order walks the squad to the nearest door's approach point (just
//!   outside the wall) and boards only within [`GARRISON_DOOR_REACH_M`] of a door.
//! - **Exit**: the squad steps out at the door nearest its next move (or facing its HQ).
//! - **Shots**: a shot fired from inside leaves through the window that best faces the
//!   target ([`GARRISON_WINDOW_FACING_DEG`]); the first shot through a window breaks its
//!   glass ([`WorldBuilding::broken_windows`], [`SimWorld::last_glass_breaks`]). One soldier
//!   fires per window ([`crate::garrison::garrison_fire_ports`]).
//! - **Blasts**: explosives that hit a house shatter the windows facing the blast.
//! - **Facing windows**: the weapon crew of a garrison moves to the window that bears.

use poz2_map::portable_math::PortableMath;
use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};
use crate::*;
use crate::construction::construction_markers::{
    KEY_TRANSFORM_M10, KEY_TRANSFORM_M12, KEY_TRANSFORM_M30, KEY_TRANSFORM_M31, KEY_TRANSFORM_M32,
};
use crate::garrison::house_breaches::{BREACH_EAST, BREACH_NORTH, BREACH_SOUTH, BREACH_WEST};

/// A squad boards a house only once its centre is this close to one of its doors (m).
pub const GARRISON_DOOR_REACH_M: f32 = 1.8;
/// A squad whose walk to the door stopped within this much more than
/// [`GARRISON_DOOR_REACH_M`] of it (blocked ground at the doorstep) boards anyway (m).
pub const GARRISON_DOOR_STALL_SLACK_M: f32 = 3.0;
/// Walk target and exit spot: this far outside the wall, in front of the door (m).
pub const GARRISON_DOOR_STANDOFF_M: f32 = 1.0;
/// A window can fire at a target within this angle of its outward normal (degrees).
pub const GARRISON_WINDOW_FACING_DEG: f32 = 85.0;
/// Height of the glass pane (and the muzzle) above a window slot's floor (m).
pub const GARRISON_WINDOW_PANE_HEIGHT_M: f32 = 1.3;
/// A blast shatters windows that face it within this distance of the blast point (m).
pub const GLASS_BLAST_REACH_M: f32 = 9.0;
/// A window counts as firing for this many seconds after a shot left through it.
pub const GARRISON_WINDOW_FIRING_SECS: f32 = 1.5;
/// `broken_windows` is a 32-bit mask: at most this many windows per house.
pub const MAX_GARRISON_WINDOWS: usize = 32;
/// Windows from markers or the fallback take bits `0..28`; bits `28..32` are the four
/// breach ports (north, east, south, west) so their bits never move as walls open.
pub const BREACH_WINDOW_FIRST_SLOT: usize = 28;
/// Fallback windows: about one per this many metres of wall.
const FALLBACK_WINDOW_SPACING_M: f32 = 3.0;
/// Fallback windows per wall, at most.
const FALLBACK_WINDOWS_PER_WALL: usize = 4;
/// Ground-floor slot height of the fallback windows (retail `medium` slots sit at 0.1-0.3 m).
pub const FALLBACK_GROUND_Y_M: f32 = 0.25;
/// Upper-floor slot height (retail attic and first-floor slots sit at about 3.0 m).
pub const FALLBACK_UPPER_Y_M: f32 = 3.0;
/// Houses with at least this many `hold_ext` slots get an upper-floor fallback row.
const FALLBACK_UPPER_FLOOR_SLOTS: u32 = 12;
/// A breach port without a retail `destroyed panel` slot stands this far behind the window
/// it opens beside (m).
const BREACH_PORT_STEP_BACK_M: f32 = 0.8;

/// One window (firing slot) of a garrisoned house, in world space.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct GarrisonWindow {
    /// World position of the slot.
    pub x: f32,
    /// Height of the slot's floor above the house's base (m): where a soldier stands. The
    /// glass and the muzzle are [`GARRISON_WINDOW_PANE_HEIGHT_M`] higher.
    pub y_offset: f32,
    pub z: f32,
    /// Outward normal as a yaw: the window looks along `(sin yaw, cos yaw)` in world
    /// `(x, z)`, the same convention as `Squad::facing_yaw`.
    pub yaw: f32,
    /// World wall face the window is on: [`BREACH_NORTH`] (+z), [`BREACH_EAST`] (+x),
    /// [`BREACH_SOUTH`] (-z) or [`BREACH_WEST`] (-x).
    pub face: u8,
    /// Bit of [`WorldBuilding::broken_windows`] that tracks this window's glass.
    pub slot: u8,
    /// The slot is a retail marker: its position is where the soldier stands, inside the
    /// wall. `false` for a procedural window, which lies on the footprint's edge.
    pub authored: bool,
}

impl GarrisonWindow {
    /// Whether this window's glass is broken on `wb`.
    pub fn is_broken(&self, wb: &WorldBuilding) -> bool {
        wb.broken_windows & (1u32 << self.slot) != 0
    }

    /// Unit outward normal `(x, z)`.
    pub fn normal(&self) -> (f32, f32) {
        self.yaw.psin_cos()
    }
}

/// Glass of a house window shattered this tick (by a shot through it or a blast).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlassBreakEvent {
    pub building_id: u32,
    /// World position of the pane.
    pub x: f32,
    /// Height of the pane above the house's base (slot floor + pane height).
    pub y_offset: f32,
    pub z: f32,
    /// Outward normal of the window (the shards fly this way): `(sin yaw, cos yaw)`.
    pub yaw: f32,
}

/// One retail `combat slot` firing position, in a house's local footprint coordinates
/// (local `x` mirrored by `S_x`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct GarrisonSlotMarker {
    /// Where the soldier stands `(x, floor height, z)`.
    pub pos: [f32; 3],
    /// Unit outward direction `(x, z)` the slot looks along.
    pub out: (f32, f32),
}

impl GarrisonSlotMarker {
    /// The slot under a placement scale.
    pub(crate) fn scaled(self, sx: f32, sz: f32) -> Self {
        let [x, y, z] = self.pos;
        Self {
            pos: [x * sx, y, z * sz],
            ..self
        }
    }
}

/// Retail garrison markers of one house blueprint, in model space (local `x` mirrored by
/// `S_x`, not yet scaled by the placement).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GarrisonMarkers {
    /// `combat slot` / `doorway` markers `(x, z)`, in name order.
    pub doors: Vec<(f32, f32)>,
    /// The firing slots, in name order: `medium`, or `infantry only` in a house without
    /// those (a castle tower), or `destroyed panel` in one with neither (a train shed).
    pub windows: Vec<GarrisonSlotMarker>,
    /// `combat slot` / `destroyed panel` markers, in name order.
    pub breaches: Vec<GarrisonSlotMarker>,
}

fn num(v: &RgdValue) -> Option<f32> {
    v.as_f32().or_else(|| v.as_i32().map(|n| n as f32))
}

/// The floor a `combat slot` marker of `subtype` at authored height `y` stands on. Dug-in
/// holds (Pantherturm, trenches) have theirs below the ground; a breach marker may lie metres
/// under the model, where no floor is.
pub(crate) fn slot_floor(subtype: &str, y: f32) -> f32 {
    if subtype == "destroyed panel" { y.max(0.0) } else { y }
}

/// A house blueprint's door and window markers (empty when it has none).
pub fn decode_garrison_markers(root: &RgdTable) -> GarrisonMarkers {
    let mut doors: Vec<(String, (f32, f32))> = Vec::new();
    let mut windows: Vec<(String, GarrisonSlotMarker)> = Vec::new();
    let mut infantry_only: Vec<(String, GarrisonSlotMarker)> = Vec::new();
    let mut breaches: Vec<(String, GarrisonSlotMarker)> = Vec::new();
    let Some(markers) = root
        .get_path(&["marker_ext", "Markers"])
        .and_then(RgdValue::as_table)
    else {
        return GarrisonMarkers::default();
    };
    for m in markers.entries.iter().filter_map(|e| e.value.as_table()) {
        if m.get("type").and_then(RgdValue::as_str) != Some("combat slot") {
            continue;
        }
        let name = m
            .get("name")
            .and_then(RgdValue::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let subtype = m.get("subtype").and_then(RgdValue::as_str).unwrap_or("");
        let x = m
            .get_by_hash(KEY_TRANSFORM_M30)
            .and_then(num)
            .unwrap_or(0.0);
        let y = m
            .get_by_hash(KEY_TRANSFORM_M31)
            .and_then(num)
            .unwrap_or(0.0);
        let z = m
            .get_by_hash(KEY_TRANSFORM_M32)
            .and_then(num)
            .unwrap_or(0.0);
        // `S_x`: local x -> -x.
        let nx = -m
            .get_by_hash(KEY_TRANSFORM_M10)
            .and_then(num)
            .unwrap_or(0.0);
        let nz = m
            .get_by_hash(KEY_TRANSFORM_M12)
            .and_then(num)
            .unwrap_or(0.0);
        let len = nx.phypot(nz);
        let slot = (len > 0.5).then(|| GarrisonSlotMarker {
            pos: [-x, slot_floor(subtype, y), z],
            out: (nx / len, nz / len),
        });
        match (subtype, slot) {
            ("doorway", _) => doors.push((name, (-x, z))),
            ("medium", Some(slot)) => windows.push((name, slot)),
            ("infantry only", Some(slot)) => infantry_only.push((name, slot)),
            ("destroyed panel", Some(slot)) => breaches.push((name, slot)),
            _ => {}
        }
    }
    doors.sort_by(|a, b| a.0.cmp(&b.0));
    breaches.sort_by(|a, b| a.0.cmp(&b.0));
    if windows.is_empty() {
        windows = if infantry_only.is_empty() {
            breaches.clone()
        } else {
            infantry_only
        };
    }
    windows.sort_by(|a, b| a.0.cmp(&b.0));
    windows.truncate(BREACH_WINDOW_FIRST_SLOT);
    GarrisonMarkers {
        doors: doors.into_iter().map(|(_, p)| p).collect(),
        windows: windows.into_iter().map(|(_, p)| p).collect(),
        breaches: breaches.into_iter().map(|(_, p)| p).collect(),
    }
}

/// World face bit of an outward normal `(nx, nz)`.
fn face_of_normal(nx: f32, nz: f32) -> u8 {
    if nx.abs() > nz.abs() {
        if nx > 0.0 { BREACH_EAST } else { BREACH_WEST }
    } else if nz >= 0.0 {
        BREACH_NORTH
    } else {
        BREACH_SOUTH
    }
}

/// Smallest absolute difference between two angles (radians).
pub(crate) fn angle_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(std::f32::consts::TAU);
    d.min(std::f32::consts::TAU - d)
}

/// Those of `windows` within [`GARRISON_WINDOW_FACING_DEG`] of the bearing to `(tx, tz)`,
/// the squarest first.
pub(crate) fn ports_facing(windows: &[GarrisonWindow], tx: f32, tz: f32) -> Vec<GarrisonWindow> {
    let limit = GARRISON_WINDOW_FACING_DEG.to_radians();
    let mut facing: Vec<(f32, GarrisonWindow)> = windows
        .iter()
        .filter_map(|w| {
            let gap = angle_gap((tx - w.x).patan2(tz - w.z), w.yaw);
            (gap <= limit).then_some((gap, *w))
        })
        .collect();
    facing.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.slot.cmp(&b.1.slot)));
    facing.into_iter().map(|(_, w)| w).collect()
}

impl WorldBuilding {
    /// Local footprint coordinates -> world `(x, z)`.
    fn local_to_world(&self, lx: f32, lz: f32) -> (f32, f32) {
        let (s, c) = self.footprint_yaw.psin_cos();
        (self.x + lx * c - lz * s, self.z + lx * s + lz * c)
    }

    /// Local direction -> world direction.
    fn local_dir_to_world(&self, dx: f32, dz: f32) -> (f32, f32) {
        let (s, c) = self.footprint_yaw.psin_cos();
        (dx * c - dz * s, dx * s + dz * c)
    }

    /// Outward local normal of the wall nearest local point `(lx, lz)`.
    fn local_wall_normal(&self, lx: f32, lz: f32) -> (f32, f32) {
        let (hw, hd) = self.footprint_half_extents();
        if lx.abs() / hw.max(0.1) >= lz.abs() / hd.max(0.1) {
            (if lx >= 0.0 { 1.0 } else { -1.0 }, 0.0)
        } else {
            (0.0, if lz >= 0.0 { 1.0 } else { -1.0 })
        }
    }

    /// Doors in local footprint coordinates: the retail markers, or one centred on each
    /// long wall at the perimeter.
    fn local_doors(&self) -> Vec<(f32, f32)> {
        if !self.door_markers.is_empty() {
            return self.door_markers.clone();
        }
        let (hw, hd) = self.footprint_half_extents();
        if hw >= hd {
            vec![(0.0, hd), (0.0, -hd)]
        } else {
            vec![(hw, 0.0), (-hw, 0.0)]
        }
    }

    /// World `(x, z)` of every entry door.
    pub fn door_positions(&self) -> Vec<(f32, f32)> {
        self.local_doors()
            .into_iter()
            .map(|(lx, lz)| self.local_to_world(lx, lz))
            .collect()
    }

    /// World `(x, z)` just outside each door ([`GARRISON_DOOR_STANDOFF_M`] past the wall),
    /// in the same order as [`Self::door_positions`]: where a squad walks to board and where
    /// it steps out.
    pub fn door_approach_points(&self) -> Vec<(f32, f32)> {
        let (hw, hd) = self.footprint_half_extents();
        self.local_doors()
            .into_iter()
            .map(|(lx, lz)| {
                let (nx, nz) = self.local_wall_normal(lx, lz);
                // Onto the wall plane, then out along its normal.
                let (px, pz) = if nx != 0.0 {
                    (nx * (hw + GARRISON_DOOR_STANDOFF_M), lz.clamp(-hd, hd))
                } else {
                    (lx.clamp(-hw, hw), nz * (hd + GARRISON_DOOR_STANDOFF_M))
                };
                self.local_to_world(px, pz)
            })
            .collect()
    }

    fn window_at(&self, m: GarrisonSlotMarker, slot: usize, authored: bool) -> GarrisonWindow {
        let [lx, y, lz] = m.pos;
        let (wx, wz) = self.local_dir_to_world(m.out.0, m.out.1);
        let (x, z) = self.local_to_world(lx, lz);
        GarrisonWindow {
            x,
            y_offset: y,
            z,
            yaw: wx.patan2(wz),
            face: face_of_normal(wx, wz),
            slot: slot as u8,
            authored,
        }
    }

    /// The port a blown-open world `face` (outward `want`) gives the garrison: the lowest
    /// retail `destroyed panel` slot looking that way, else a step behind the window that
    /// does, else the middle of the footprint's edge (a house without markers).
    fn breach_port(&self, want: (f32, f32), slot: usize) -> GarrisonWindow {
        let facing = |m: &GarrisonSlotMarker| {
            let (x, z) = self.local_dir_to_world(m.out.0, m.out.1);
            x * want.0 + z * want.1
        };
        // Lowest first, then the one nearest the middle of the wall.
        let pick = |slots: &[GarrisonSlotMarker]| {
            let off_centre =
                |m: &GarrisonSlotMarker| (m.pos[0] * m.out.1 - m.pos[2] * m.out.0).abs();
            slots
                .iter()
                .filter(|m| facing(m) > 0.7)
                .min_by(|a, b| {
                    a.pos[1]
                        .total_cmp(&b.pos[1])
                        .then(off_centre(a).total_cmp(&off_centre(b)))
                })
                .copied()
        };
        if let Some(m) = pick(&self.breach_markers) {
            return self.window_at(m, slot, true);
        }
        if let Some(mut m) = pick(&self.window_markers) {
            m.pos[0] -= m.out.0 * BREACH_PORT_STEP_BACK_M;
            m.pos[2] -= m.out.1 * BREACH_PORT_STEP_BACK_M;
            return self.window_at(m, slot, true);
        }
        let (hw, hd) = self.footprint_half_extents();
        let edge = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)]
            .map(|out: (f32, f32)| GarrisonSlotMarker {
                pos: [out.0 * hw, 0.0, out.1 * hd],
                out,
            })
            .into_iter()
            .max_by(|a, b| facing(a).total_cmp(&facing(b)))
            .unwrap_or_default();
        self.window_at(edge, slot, false)
    }

    /// Fallback windows in local coordinates: spaced along all four walls, plus
    /// one upper-floor window per wall on houses of [`FALLBACK_UPPER_FLOOR_SLOTS`] slots.
    fn fallback_local_windows(&self) -> Vec<GarrisonSlotMarker> {
        let (hw, hd) = self.footprint_half_extents();
        let per_wall = |len: f32| {
            ((len / FALLBACK_WINDOW_SPACING_M).round() as usize).clamp(1, FALLBACK_WINDOWS_PER_WALL)
        };
        let slot = |x, y, z| GarrisonSlotMarker {
            pos: [x, y, z],
            out: self.local_wall_normal(x, z),
        };
        let mut out = Vec::new();
        // North (+z), east (+x), south (-z), west (-x) in local space.
        let walls: [(f32, f32, bool); 4] = [
            (0.0, hd, true),
            (hw, 0.0, false),
            (0.0, -hd, true),
            (-hw, 0.0, false),
        ];
        for &(ox, oz, along_x) in &walls {
            let half = if along_x { hw } else { hd };
            let n = per_wall(half * 2.0);
            for i in 0..n {
                let t = -half + half * 2.0 * (i as f32 + 0.5) / n as f32;
                let (lx, lz) = if along_x { (t, oz) } else { (ox, t) };
                out.push(slot(lx, FALLBACK_GROUND_Y_M, lz));
            }
        }
        if self.num_slots >= FALLBACK_UPPER_FLOOR_SLOTS {
            for &(ox, oz, _) in &walls {
                out.push(slot(ox, FALLBACK_UPPER_Y_M, oz));
            }
        }
        out.truncate(BREACH_WINDOW_FIRST_SLOT);
        out
    }

    /// Every window firing slot (markers or fallback, then one port per blown-open wall),
    /// in world space. A window's [`GarrisonWindow::slot`] is its bit in
    /// [`Self::broken_windows`].
    pub fn window_slots(&self) -> Vec<GarrisonWindow> {
        let authored = !self.window_markers.is_empty();
        let local = if authored {
            self.window_markers.clone()
        } else {
            self.fallback_local_windows()
        };
        let mut out: Vec<GarrisonWindow> = local
            .into_iter()
            .take(BREACH_WINDOW_FIRST_SLOT)
            .enumerate()
            .map(|(i, m)| self.window_at(m, i, authored))
            .collect();
        let faces = [
            (BREACH_NORTH, (0.0, 1.0)),
            (BREACH_EAST, (1.0, 0.0)),
            (BREACH_SOUTH, (0.0, -1.0)),
            (BREACH_WEST, (-1.0, 0.0)),
        ];
        for (k, (face, want)) in faces.into_iter().enumerate() {
            if self.breached_faces & face != 0 {
                let port = self.breach_port(want, BREACH_WINDOW_FIRST_SLOT + k);
                out.push(GarrisonWindow { face, ..port });
            }
        }
        out.truncate(MAX_GARRISON_WINDOWS);
        out
    }

    /// Windows and breach ports that bear on `(tx, tz)`, best first: within
    /// [`GARRISON_WINDOW_FACING_DEG`] of the target bearing. Empty when that side of the
    /// house has no opening.
    pub fn firing_ports(&self, tx: f32, tz: f32) -> Vec<GarrisonWindow> {
        ports_facing(&self.window_slots(), tx, tz)
    }

    /// Windows to show or aim a gun at `(tx, tz)` from, best first: [`Self::firing_ports`],
    /// or the nearest window when none faces it.
    pub fn windows_facing(&self, tx: f32, tz: f32) -> Vec<GarrisonWindow> {
        let windows = self.window_slots();
        let facing = ports_facing(&windows, tx, tz);
        if !facing.is_empty() {
            return facing;
        }
        windows
            .into_iter()
            .min_by(|a, b| dist_sq(a.x, a.z, tx, tz).total_cmp(&dist_sq(b.x, b.z, tx, tz)))
            .into_iter()
            .collect()
    }

    /// Whether a squad centred at `(x, z)` may board: within [`GARRISON_DOOR_REACH_M`] of a
    /// door (or its approach point), or already standing inside the walls.
    pub fn can_board_from(&self, x: f32, z: f32) -> bool {
        let reach = GARRISON_DOOR_REACH_M * GARRISON_DOOR_REACH_M;
        self.footprint_contains(x, z, 0.0)
            || self
                .door_positions()
                .into_iter()
                .chain(self.door_approach_points())
                .any(|(dx, dz)| dist_sq(x, z, dx, dz) <= reach)
    }

    /// Index of the door nearest `(x, z)` by its approach point.
    pub fn nearest_door(&self, x: f32, z: f32) -> usize {
        self.door_approach_points()
            .iter()
            .enumerate()
            .min_by(|a, b| dist_sq(a.1.0, a.1.1, x, z).total_cmp(&dist_sq(b.1.0, b.1.1, x, z)))
            .map_or(0, |(i, _)| i)
    }

    /// Corners to walk around the walls from `from` to `to` (both outside) when the straight
    /// line crosses the house; empty when it does not.
    pub(crate) fn detour_around(&self, from: (f32, f32), to: (f32, f32)) -> Vec<(f32, f32)> {
        let (hw, hd) = self.footprint_half_extents();
        // Sample the segment against the footprint shrunk a little (doors sit on the wall).
        let crosses = (1..20).any(|k| {
            let t = k as f32 / 20.0;
            let (x, z) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            self.footprint_contains(x, z, -0.3)
        });
        if !crosses {
            return Vec::new();
        }
        let m = GARRISON_DOOR_STANDOFF_M + 0.5;
        // Corners counter-clockwise in local space, as world points with their local angle.
        let corners_local = [
            (hw + m, hd + m),
            (-hw - m, hd + m),
            (-hw - m, -hd - m),
            (hw + m, -hd - m),
        ];
        let (s, c) = self.footprint_yaw.psin_cos();
        let to_local = |p: (f32, f32)| {
            let (dx, dz) = (p.0 - self.x, p.1 - self.z);
            (dx * c + dz * s, -dx * s + dz * c)
        };
        let ang = |p: (f32, f32)| p.1.patan2(p.0).rem_euclid(std::f32::consts::TAU);
        let (a0, a1) = (ang(to_local(from)), ang(to_local(to)));
        let corner_angles: Vec<f32> = corners_local.iter().map(|&p| ang(p)).collect();
        let ccw_gap = |a: f32, b: f32| (b - a).rem_euclid(std::f32::consts::TAU);
        let route = |ccw: bool| -> Vec<(f32, f32)> {
            let mut idx: Vec<usize> = (0..4)
                .filter(|&i| {
                    let span = if ccw {
                        ccw_gap(a0, a1)
                    } else {
                        ccw_gap(a1, a0)
                    };
                    let off = if ccw {
                        ccw_gap(a0, corner_angles[i])
                    } else {
                        ccw_gap(corner_angles[i], a0)
                    };
                    off > 0.0 && off < span
                })
                .collect();
            idx.sort_by(|&i, &j| {
                let oi = if ccw {
                    ccw_gap(a0, corner_angles[i])
                } else {
                    ccw_gap(corner_angles[i], a0)
                };
                let oj = if ccw {
                    ccw_gap(a0, corner_angles[j])
                } else {
                    ccw_gap(corner_angles[j], a0)
                };
                oi.total_cmp(&oj)
            });
            idx.into_iter()
                .map(|i| self.local_to_world(corners_local[i].0, corners_local[i].1))
                .collect()
        };
        let length = |pts: &[(f32, f32)]| {
            let mut prev = from;
            let mut total = 0.0;
            for &p in pts.iter().chain(std::iter::once(&to)) {
                total += dist_sq(prev.0, prev.1, p.0, p.1).sqrt();
                prev = p;
            }
            total
        };
        let (a, b) = (route(true), route(false));
        if length(&a) <= length(&b) { a } else { b }
    }
}

impl SimWorld {
    /// Glass of window `w` on house `bid` breaks: sets its bit and reports it once.
    pub(crate) fn break_window_glass(&mut self, bid: u32, w: &GarrisonWindow) {
        let Some(b) = self.world_buildings.iter_mut().find(|b| b.id == bid) else {
            return;
        };
        let bit = 1u32 << w.slot;
        if b.broken_windows & bit != 0 {
            return;
        }
        b.broken_windows |= bit;
        self.last_glass_breaks.push(GlassBreakEvent {
            building_id: bid,
            x: w.x,
            y_offset: w.y_offset + GARRISON_WINDOW_PANE_HEIGHT_M,
            z: w.z,
            yaw: w.yaw,
        });
    }

    /// A blast at `(x, z)` that hit house `bid` shatters the windows that face it within
    /// [`GLASS_BLAST_REACH_M`], and always the nearest facing one. A blast on the house
    /// itself blows out the windows facing `toward` (the gun that fired it), or every
    /// window in reach when there is no such point.
    pub(crate) fn shatter_windows_from_blast(
        &mut self,
        bid: u32,
        x: f32,
        z: f32,
        toward: Option<(f32, f32)>,
    ) {
        let Some(b) = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)
        else {
            return;
        };
        let face_point = if b.footprint_contains(x, z, 0.5) {
            toward
        } else {
            Some((x, z))
        };
        let reach = GLASS_BLAST_REACH_M * GLASS_BLAST_REACH_M;
        let mut facing: Vec<(f32, GarrisonWindow)> = b
            .window_slots()
            .into_iter()
            .filter(|w| {
                face_point.is_none_or(|(fx, fz)| {
                    let (nx, nz) = w.normal();
                    (fx - w.x) * nx + (fz - w.z) * nz > 0.0
                })
            })
            .map(|w| (dist_sq(w.x, w.z, x, z), w))
            .collect();
        facing.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.slot.cmp(&b.1.slot)));
        let hits: Vec<GarrisonWindow> = facing
            .iter()
            .enumerate()
            .filter(|(i, (d, _))| *i == 0 || *d <= reach)
            .map(|(_, (_, w))| *w)
            .collect();
        for w in hits {
            self.break_window_glass(bid, &w);
        }
    }

    /// Move every shot fired from inside a garrisoned house this tick to the window it
    /// leaves through, break that window's glass the first time, and remember the window as
    /// firing. Shots from the same house spread over the windows that face their target.
    pub(crate) fn route_garrison_shots(&mut self) {
        if self.last_shots.is_empty() {
            return;
        }
        let houses: Vec<(u32, f32, f32, TeamId)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .filter_map(|b| {
                Some((b.id, b.x, b.z, self.house_team(b)?))
            })
            .collect();
        if houses.is_empty() {
            return;
        }
        let mut per_house: BTreeMap<u32, usize> = BTreeMap::new();
        let mut breaks: Vec<(u32, GarrisonWindow)> = Vec::new();
        let tick = self.tick;
        for i in 0..self.last_shots.len() {
            let shot = self.last_shots[i];
            let Some(&(bid, _, _, _)) = houses.iter().find(|&&(_, hx, hz, team)| {
                team == shot.team && dist_sq(shot.from.0, shot.from.1, hx, hz) < 0.05 * 0.05
            }) else {
                continue;
            };
            let Some(b) = self.world_buildings.iter().find(|b| b.id == bid) else {
                continue;
            };
            let facing = b.windows_facing(shot.to.0, shot.to.1);
            if facing.is_empty() {
                continue;
            }
            let k = per_house.entry(bid).or_insert(0);
            let w = facing[*k % facing.len()];
            *k += 1;
            self.last_shots[i].from = (w.x, w.z);
            self.garrison_window_fire.insert((bid, w.slot), tick);
            breaks.push((bid, w));
        }
        for (bid, w) in breaks {
            self.break_window_glass(bid, &w);
        }
    }

    /// Which window each living soldier of the squad(s) garrisoned in house `building_id`
    /// stands at, and whether a shot left through it in the last
    /// [`GARRISON_WINDOW_FIRING_SECS`]. One entry per soldier (the gunner first for an HMG),
    /// at most one soldier per window: windows that fired most recently come first, then the
    /// windows facing the squad's current enemy, then the rest spread around the walls.
    /// Squads that share a house take the windows in turn; the list stays grouped by squad.
    pub fn garrison_window_occupants(
        &self,
        building_id: u32,
    ) -> Vec<(SquadId, GarrisonWindow, bool)> {
        let Some(b) = self
            .world_buildings
            .iter()
            .find(|b| b.id == building_id && !b.destroyed)
        else {
            return Vec::new();
        };
        let squads = self.garrison_by_window_choice(b);
        if squads.is_empty() {
            return Vec::new();
        }
        let windows = b.window_slots();
        if windows.is_empty() {
            return Vec::new();
        }
        let firing_ticks = (GARRISON_WINDOW_FIRING_SECS * SIM_TICK_HZ as f32).round() as u64;
        let last_fire = |w: &GarrisonWindow| {
            self.garrison_window_fire
                .get(&(building_id, w.slot))
                .copied()
        };
        let is_firing = |w: &GarrisonWindow| {
            last_fire(w).is_some_and(|t| self.tick.saturating_sub(t) <= firing_ticks)
        };
        // The squad's enemy: its focus target, else the nearest visible enemy in range.
        let lead = squads[0];
        let enemy = lead
            .focus_target
            .and_then(|id| self.squads.get(&id))
            .filter(|e| e.models > 0 && e.team != lead.team)
            .map(|e| (e.x, e.z))
            .or_else(|| {
                let range = lead.weapon.range_far.max(35.0) + GARRISON_SIGHT_BONUS_M;
                self.squads
                    .values()
                    .filter(|e| {
                        e.team != lead.team && e.models > 0 && e.garrisoned_in != Some(building_id)
                    })
                    .filter(|e| dist_sq(e.x, e.z, b.x, b.z) <= range * range)
                    .min_by(|a, c| {
                        dist_sq(a.x, a.z, b.x, b.z).total_cmp(&dist_sq(c.x, c.z, b.x, b.z))
                    })
                    .map(|e| (e.x, e.z))
            });
        let facing_slots: Vec<u8> = enemy
            .map(|(tx, tz)| {
                let limit = GARRISON_WINDOW_FACING_DEG.to_radians();
                let mut f: Vec<(f32, u8)> = windows
                    .iter()
                    .filter_map(|w| {
                        let gap = angle_gap((tx - w.x).patan2(tz - w.z), w.yaw);
                        (gap <= limit).then_some((gap, w.slot))
                    })
                    .collect();
                f.sort_by(|a, c| a.0.total_cmp(&c.0).then(a.1.cmp(&c.1)));
                f.into_iter().map(|(_, s)| s).collect()
            })
            .unwrap_or_default();
        // Order: firing windows (most recent first), facing windows, then round-robin by face.
        let mut order: Vec<GarrisonWindow> = Vec::new();
        let mut firing: Vec<GarrisonWindow> =
            windows.iter().copied().filter(|w| is_firing(w)).collect();
        firing.sort_by(|a, c| last_fire(c).cmp(&last_fire(a)).then(a.slot.cmp(&c.slot)));
        order.extend(firing);
        for s in &facing_slots {
            if let Some(w) = windows.iter().find(|w| w.slot == *s)
                && !order.iter().any(|o| o.slot == w.slot)
            {
                order.push(*w);
            }
        }
        let mut by_face: Vec<Vec<GarrisonWindow>> =
            [BREACH_NORTH, BREACH_EAST, BREACH_SOUTH, BREACH_WEST]
                .iter()
                .map(|f| {
                    windows
                        .iter()
                        .copied()
                        .filter(|w| w.face == *f && !order.iter().any(|o| o.slot == w.slot))
                        .collect()
                })
                .collect();
        loop {
            let mut any = false;
            for list in &mut by_face {
                if !list.is_empty() {
                    order.push(list.remove(0));
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        // One soldier of each squad in turn, so that every squad shows at the windows.
        let mut posts: Vec<(usize, GarrisonWindow)> = Vec::new();
        let most = squads.iter().map(|s| s.models).max().unwrap_or(0);
        let men = (0..most).flat_map(|man| {
            let squads = squads.iter().enumerate();
            squads.filter_map(move |(i, sq)| (man < sq.models).then_some(i))
        });
        posts.extend(men.zip(order));
        posts.sort_by_key(|(i, _)| *i);
        posts.into_iter().map(|(i, w)| (squads[i].id, w, is_firing(&w))).collect()
    }

    /// Tick on which squad `id` last took hostile damage or suppression (not its own
    /// firing): what "Squad under attack!" warnings key off.
    pub fn squad_last_damaged_tick(&self, id: SquadId) -> Option<u64> {
        self.squads.get(&id).and_then(|s| s.last_damaged_tick)
    }

    /// Where a squad leaving house `bid` steps out: in front of the door nearest `toward`
    /// (its next move) or, without one, the door facing its owner's HQ. `None` when every
    /// door is blocked.
    pub(crate) fn garrison_door_exit_point(
        &self,
        bid: u32,
        squad_id: SquadId,
        toward: Option<(f32, f32)>,
    ) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let goal = toward.or_else(|| {
            let sq = self.squads.get(&squad_id)?;
            self.players
                .get(sq.owner as usize)
                .map(|p| (p.hq_x, p.hq_z))
        });
        let discs = self.structure_footprints();
        // Milestone 62 (BUG-190): each door's doorstep on open ground, not on a cell the
        // house itself blocks.
        let mut doors: Vec<(f32, f32)> = self
            .garrison_doorsteps(b, &discs)
            .into_iter()
            .flatten()
            .collect();
        if let Some((gx, gz)) = goal {
            doors.sort_by(|a, c| dist_sq(a.0, a.1, gx, gz).total_cmp(&dist_sq(c.0, c.1, gx, gz)));
        }
        doors.into_iter().next()
    }

    /// A squad can stand at `(x, z)` beside a house: on the map, on ground infantry walk,
    /// clear of every base structure (`discs`, [`Self::structure_footprints`]) and outside
    /// every standing house.
    pub(crate) fn garrison_spot_open(&self, x: f32, z: f32, discs: &[(f32, f32, f32)]) -> bool {
        self.playable_bounds_share(0.49).contains(x, z)
            // The house mask is skipped here: the exact footprints below decide.
            && !self.nav.is_blocked_world_for_ignoring_houses(x, z, NavAgent::Infantry)
            && !discs.iter().any(|&(cx, cz, r)| dist_sq(x, z, cx, cz) < (r + 0.5) * (r + 0.5))
            && !self
                .world_buildings
                .iter()
                .any(|wb| !wb.destroyed && wb.footprint_contains(x, z, 0.3))
    }

    /// Walk squad `squad_id` to the door of house `bid` nearest it that it can reach
    /// ([`Self::garrison_board_spot`]), around the walls when the straight line would
    /// cross the house.
    ///
    /// Returns `false`, leaving the squad as it is, when it can reach no ground at the
    /// house (Milestone 62: a set piece ringed by water or cliffs).
    pub(crate) fn path_to_garrison_door(&mut self, squad_id: SquadId, bid: u32) -> bool {
        let Some(b) = self.world_buildings.iter().find(|b| b.id == bid) else {
            return false;
        };
        let Some((sx, sz)) = self.squads.get(&squad_id).map(|s| (s.x, s.z)) else {
            return false;
        };
        // Milestone 62 (BUG-189): the nearest door the squad can walk up to, not the
        // nearest door in a straight line.
        let Some(door) = self.garrison_board_spot(bid, (sx, sz)) else {
            return false;
        };
        let mut path = self.nav.find_path(sx, sz, door.0, door.1);
        let short = |p: &[(f32, f32)], goal: (f32, f32)| {
            p.last()
                .is_none_or(|l| dist_sq(l.0, l.1, goal.0, goal.1) > 1.5 * 1.5)
        };
        if short(&path, door) {
            // BUG-467 (M82): a door point the planner cannot reach (no path, or one that
            // ends short of it) is walked to by the reachable ground beside the house, not
            // a straight line through the wall.
            if let Some(g) = self.m82_garrison_ground_from(bid, (sx, sz))
                && dist_sq(g.0, g.1, door.0, door.1) > 0.01
            {
                let to_ground = self.nav.find_path(sx, sz, g.0, g.1);
                if !to_ground.is_empty() && (path.is_empty() || !short(&to_ground, g)) {
                    path = to_ground;
                    path.push(door);
                }
            }
        }
        if path.is_empty() {
            path.push(door);
        }
        // The last leg into the doorway goes around the walls rather than through them.
        let before_last = if path.len() >= 2 {
            path[path.len() - 2]
        } else {
            (sx, sz)
        };
        let detour = b.detour_around(before_last, door);
        if !detour.is_empty() {
            let last = path.pop().unwrap_or(door);
            path.extend(detour);
            path.push(last);
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints = path;
            sq.target_pos = sq.waypoints.first().copied();
            sq.capturing_point = None;
            sq.desired_facing = None;
        }
        true
    }
}

/// Time a garrisoned HMG or AT gun takes to move to a window on another wall (s).
pub const GARRISON_WINDOW_REPOSITION_SECS: f32 = 2.0;
/// A new window more than this far round (rad, ~50 deg) from the current one means moving.
pub const GARRISON_WINDOW_SWITCH_RAD: f32 = 0.87;

/// Window a garrisoned crew weapon fires from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GarrisonAim {
    pub building_id: u32,
    pub window_yaw: f32,
    pub pending_yaw: Option<f32>,
    pub remaining_secs: f32,
}

impl SimWorld {
    /// The window a garrisoned HMG or AT gun fires from: `(window yaw, still moving to a
    /// new window)`.
    pub fn garrison_weapon_window(&self, squad_id: SquadId) -> Option<(f32, bool)> {
        self.m44
            .garrison_aim
            .get(&squad_id)
            .map(|a| (a.window_yaw, a.pending_yaw.is_some()))
    }

    pub(crate) fn step_garrison_windows(&mut self) {
        self.m44.garrison_aim.retain(|id, a| {
            self.squads
                .get(id)
                .is_some_and(|s| s.models > 0 && s.garrisoned_in == Some(a.building_id))
        });
        let guns: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.garrisoned_in.is_some()
                    && matches!(s.role, SquadRole::MachineGun | SquadRole::AtGun)
            })
            .map(|s| s.id)
            .collect();
        for id in guns {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            let Some(bid) = sq.garrisoned_in else {
                continue;
            };
            let Some(b) = self
                .world_buildings
                .iter()
                .find(|b| b.id == bid && !b.destroyed)
            else {
                continue;
            };
            let range = sq.weapon.range_far.max(35.0) + GARRISON_SIGHT_BONUS_M;
            let enemy = sq
                .focus_target
                .and_then(|t| self.squads.get(&t))
                .filter(|e| e.models > 0 && e.team != sq.team)
                // Milestone 55 (BUG-100): never swing onto a target lost in the fog.
                .filter(|e| self.is_squad_visible_to_team(e.id, sq.team))
                .map(|e| (e.x, e.z))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|e| {
                            e.team != sq.team && e.models > 0 && e.garrisoned_in != Some(bid)
                        })
                        .filter(|e| dist_sq(e.x, e.z, b.x, b.z) <= range * range)
                        .filter(|e| self.is_squad_visible_to_team(e.id, sq.team))
                        .min_by(|a, c| {
                            dist_sq(a.x, a.z, b.x, b.z).total_cmp(&dist_sq(c.x, c.z, b.x, b.z))
                        })
                        .map(|e| (e.x, e.z))
                });
            // Milestone 47: a direct-face order holds the gun on the windows looking that way
            // (an explicit attack order still swings it onto its target).
            let faced = if sq.focus_target.is_none() {
                self.m47_faced_window_yaw(id, bid)
            } else {
                None
            };
            let desired = faced.or_else(|| {
                enemy.and_then(|(ex, ez)| b.windows_facing(ex, ez).first().map(|w| w.yaw))
            });
            let entry = self.m44.garrison_aim.get(&id).cloned();
            let mut aim = match (entry, desired) {
                (Some(a), _) => a,
                (None, Some(yaw)) => GarrisonAim {
                    building_id: bid,
                    window_yaw: yaw,
                    pending_yaw: None,
                    remaining_secs: 0.0,
                },
                (None, None) => continue,
            };
            if let Some(want) = desired {
                let gap = angle_gap(want, aim.window_yaw);
                let pending_gap = aim.pending_yaw.map(|p| angle_gap(want, p));
                if gap > GARRISON_WINDOW_SWITCH_RAD
                    && pending_gap.is_none_or(|g| g > GARRISON_WINDOW_SWITCH_RAD)
                {
                    aim.pending_yaw = Some(want);
                    aim.remaining_secs = GARRISON_WINDOW_REPOSITION_SECS;
                }
            }
            if let Some(p) = aim.pending_yaw {
                aim.remaining_secs -= SIM_DT;
                if aim.remaining_secs <= 0.0 {
                    aim.window_yaw = p;
                    aim.pending_yaw = None;
                    aim.remaining_secs = 0.0;
                }
            }
            if let Some(sq) = self.squads.get_mut(&id) {
                if aim.pending_yaw.is_some() {
                    // Carrying the gun across the room: no shots until it is set up again.
                    sq.shot_cooldown = sq.shot_cooldown.max(aim.remaining_secs);
                } else {
                    sq.facing_yaw = aim.window_yaw;
                    sq.turret_yaw = aim.window_yaw;
                }
            }
            self.m44.garrison_aim.insert(id, aim);
        }
    }
}
