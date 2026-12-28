//! Houses as obstacles: their boxes, foot discs and pushing squads out.
//!
//! Map houses are hard obstacles on the nav grid.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{SimWorld, Squad, WorldBuilding};

// ---------------------------------------------------------------------------------------
// 10. Houses block everyone on foot
// ---------------------------------------------------------------------------------------

/// Share of a house's half-width its foot-blocking discs cover, so men can still stand in
/// the cover along its walls.
pub const HOUSE_FOOT_DISC_FRAC: f32 = 0.85;

/// Base-structure discs plus every house's foot discs except those of house `open_house`
/// (the one the squad is walking in to garrison).
pub fn foot_discs(
    structures: &[(f32, f32, f32)],
    houses: &[(u32, f32, f32, f32)],
    open_house: Option<u32>,
) -> Vec<(f32, f32, f32)> {
    let mut out = structures.to_vec();
    out.extend(
        houses
            .iter()
            .filter(|h| Some(h.0) != open_house)
            .map(|&(_, x, z, r)| (x, z, r)),
    );
    out
}

impl SimWorld {
    /// Discs `(house id, x, z, radius)` that keep squads on foot out of every intact map
    /// house: a row of discs as wide as the house's short side runs along its long axis, so
    /// a long house blocks end to end without spilling past its long walls.
    pub(crate) fn house_foot_discs(&self) -> Vec<(u32, f32, f32, f32)> {
        let mut out = Vec::new();
        for wb in &self.world_buildings {
            if wb.destroyed || wb.radius <= 0.0 {
                continue;
            }
            let (hw, hd) = wb.footprint_half_extents();
            let (short, long, along_x) = if hw >= hd {
                (hd, hw, true)
            } else {
                (hw, hd, false)
            };
            let r = short * HOUSE_FOOT_DISC_FRAC;
            if r < 0.5 {
                continue;
            }
            let span = (long - short).max(0.0);
            let n = ((2.0 * span) / short.max(0.5)).ceil() as usize + 1;
            let (s, c) = wb.footprint_yaw.psin_cos();
            for i in 0..n {
                let t = if n == 1 {
                    0.0
                } else {
                    -span + 2.0 * span * i as f32 / (n - 1) as f32
                };
                let (lx, lz) = if along_x { (t, 0.0) } else { (0.0, t) };
                // Local x axis = (cos, sin) in world (x, z); local z axis = (-sin, cos).
                out.push((wb.id, wb.x + lx * c - lz * s, wb.z + lx * s + lz * c, r));
            }
        }
        out
    }
}

/// Extra metres baked around a house footprint so a soldier's body does not clip the wall.
pub const HOUSE_NAV_MARGIN_M: f32 = 0.35;

impl crate::SimWorld {
    /// Stamp every intact map house onto the nav grid as a hard footprint (the rotated
    /// footprint plus [`HOUSE_NAV_MARGIN_M`]). Replaces the previous house mask, so a
    /// destroyed house opens again. Doors are not cut: a garrison order walks to the door
    /// outside the wall and [`eject_squad_from_houses`] lets that squad in. Cheap when
    /// nothing changed: the mask is rebaked only when the set of intact houses differs
    /// from the last bake.
    pub fn bake_house_nav(&mut self) {
        let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.world_buildings.iter().filter(|b| !b.destroyed) {
            let (hw, hd) = b.footprint_half_extents();
            for word in [
                b.id,
                b.x.to_bits(),
                b.z.to_bits(),
                b.footprint_yaw.to_bits(),
                hw.to_bits(),
                hd.to_bits(),
            ] {
                sig = (sig ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        sig ^= self.world_buildings.len() as u64;
        if self.m56_house_nav_sig == Some(sig) && self.nav.house_mask_len() == self.nav.cell_count()
        {
            return;
        }
        let obbs: Vec<(f32, f32, f32, f32, f32)> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(|b| {
                let (hw, hd) = b.footprint_half_extents();
                (
                    b.x,
                    b.z,
                    hw + HOUSE_NAV_MARGIN_M,
                    hd + HOUSE_NAV_MARGIN_M,
                    b.footprint_yaw,
                )
            })
            .collect();
        self.nav.set_house_obbs(&obbs);
        self.m56_house_nav_sig = Some(sig);
    }
}

/// The ground a house keeps men on foot off: its footprint and [`HOUSE_NAV_MARGIN_M`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HouseBox {
    pub id: u32,
    pub at: (f32, f32),
    /// Sine and cosine of its yaw.
    turn: (f32, f32),
    pub half: (f32, f32),
}

impl HouseBox {
    pub(crate) fn of(b: &WorldBuilding) -> Self {
        let (hw, hd) = b.footprint_half_extents();
        Self {
            id: b.id,
            at: (b.x, b.z),
            turn: b.footprint_yaw.psin_cos(),
            half: (hw + HOUSE_NAV_MARGIN_M, hd + HOUSE_NAV_MARGIN_M),
        }
    }

    fn local(&self, p: (f32, f32)) -> (f32, f32) {
        let (dx, dz) = (p.0 - self.at.0, p.1 - self.at.1);
        let (s, c) = self.turn;
        (dx * c + dz * s, dz * c - dx * s)
    }

    pub(crate) fn world(&self, p: (f32, f32)) -> (f32, f32) {
        let (s, c) = self.turn;
        (self.at.0 + p.0 * c - p.1 * s, self.at.1 + p.0 * s + p.1 * c)
    }

    pub(crate) fn holds(&self, p: (f32, f32)) -> bool {
        let (x, z) = self.local(p);
        x.abs() <= self.half.0 && z.abs() <= self.half.1
    }

    /// How far (m) `p` is from its walls; negative within them.
    pub(crate) fn gap(&self, p: (f32, f32)) -> f32 {
        let (x, z) = self.local(p);
        let (ox, oz) = (
            x.abs() - self.half.0 + HOUSE_NAV_MARGIN_M,
            z.abs() - self.half.1 + HOUSE_NAV_MARGIN_M,
        );
        if ox.max(oz) <= 0.0 {
            ox.max(oz)
        } else {
            ox.max(0.0).phypot(oz.max(0.0))
        }
    }

    /// The direction from the nearest spot of its walls to `p`, or out through it.
    pub(crate) fn away(&self, p: (f32, f32)) -> (f32, f32) {
        let (x, z) = self.local(p);
        let (ox, oz) = (
            x.abs() - self.half.0 + HOUSE_NAV_MARGIN_M,
            z.abs() - self.half.1 + HOUSE_NAV_MARGIN_M,
        );
        let (dx, dz) = if ox.max(oz) > 0.0 {
            (ox.max(0.0), oz.max(0.0))
        } else if ox > oz {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let far = dx.phypot(dz).max(1e-6);
        let (dx, dz) = (dx.copysign(x) / far, dz.copysign(z) / far);
        let (s, c) = self.turn;
        (dx * c - dz * s, dx * s + dz * c)
    }

    /// It lies within `reach` metres of `p`, or a little farther.
    pub(crate) fn near(&self, p: (f32, f32), reach: f32) -> bool {
        (self.at.0 - p.0).phypot(self.at.1 - p.1) < reach + self.half.0.phypot(self.half.1)
    }

    /// The straight way `a → b` leads through it.
    pub(crate) fn hit_by(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        crate::pathing::segment_in_box(self.local(a), self.local(b), self.half)
    }

    /// The corners of its walls.
    pub(crate) fn walls(&self) -> [(f32, f32); 4] {
        self.corners(-HOUSE_NAV_MARGIN_M)
    }

    /// The corners of its walls, `out` metres farther out.
    pub(crate) fn walls_out(&self, out: f32) -> [(f32, f32); 4] {
        self.corners(out - HOUSE_NAV_MARGIN_M)
    }

    /// Its corners, `out` metres farther out.
    pub(crate) fn corners(&self, out: f32) -> [(f32, f32); 4] {
        let (x, z) = (self.half.0 + out, self.half.1 + out);
        [(x, z), (x, -z), (-x, -z), (-x, z)].map(|p| self.world(p))
    }

    /// Where the house puts a man who stands at `p`: out by the nearest wall.
    pub(crate) fn outside(&self, p: (f32, f32)) -> (f32, f32) {
        if !self.holds(p) {
            return p;
        }
        let (x, z) = self.local(p);
        let (hx, hz) = (
            self.half.0 + HOUSE_PUSH_EPS_M,
            self.half.1 + HOUSE_PUSH_EPS_M,
        );
        let exits = [(hx - x, 0.0), (-hx - x, 0.0), (0.0, hz - z), (0.0, -hz - z)];
        let far = |e: &(f32, f32)| e.0 * e.0 + e.1 * e.1;
        let by = exits
            .into_iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or((0.0, 0.0));
        self.world((x + by.0, z + by.1))
    }
}

/// A house puts a man this far (m) outside the ground it keeps him off.
const HOUSE_PUSH_EPS_M: f32 = 0.05;

/// Push a squad centre and its soldier slots out of every intact house footprint.
/// `skip_house` is the house the squad is walking in to garrison.
pub(crate) fn eject_squad_from_houses(
    sq: &mut Squad,
    houses: &[WorldBuilding],
    skip_house: Option<u32>,
) {
    if sq.garrisoned_in.is_some() || sq.models == 0 {
        return;
    }
    for _ in 0..4 {
        let mut moved = false;
        for b in houses {
            if b.destroyed || skip_house == Some(b.id) {
                continue;
            }
            if push_out_of_house(&mut sq.x, &mut sq.z, b) {
                moved = true;
            }
            let mut clear = |(cx, cz): (f32, f32), slots: &mut [(f32, f32)]| {
                for slot in slots {
                    let mut wx = cx + slot.0;
                    let mut wz = cz + slot.1;
                    if push_out_of_house(&mut wx, &mut wz, b) {
                        *slot = (wx - cx, wz - cz);
                        moved = true;
                    }
                }
            };
            clear((sq.x, sq.z), &mut sq.slot_offsets);
            if let Some(round) = crate::movement::infantry_gait::places_lie_round(sq) {
                clear(round, &mut sq.slot_goal_offsets);
            }
        }
        if !moved {
            break;
        }
    }
}

fn push_out_of_house(x: &mut f32, z: &mut f32, b: &WorldBuilding) -> bool {
    let (ground, at) = (HouseBox::of(b), (*x, *z));
    if !ground.holds(at) {
        return false;
    }
    (*x, *z) = ground.outside(at);
    true
}
