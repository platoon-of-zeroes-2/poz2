//! Where a hull's armour is, seen from each side.
//!
//! The sim knows a vehicle as a box, and a retail hull is up to a metre away from its box: a
//! Panther's glacis lies far behind its nose. So that a hit glows on the plate and not in the
//! air in front of it, each hull is measured once, when its model loads: a small grid of
//! points on its front, rear and sides, with the way the plate faces at each.

use bevy::math::{Vec2, Vec3};
use poz2_art::{MeshPartKind, RgmSubmesh};

/// A point on a hull's plating and the way the plate there faces, both in the hull's own
/// frame (`+Z` ahead, `+X` left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlatePoint {
    pub(crate) at: Vec3,
    pub(crate) normal: Vec3,
}

/// A side of a hull.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HullSide {
    Front,
    Rear,
    Left,
    Right,
}

impl HullSide {
    pub(crate) const ALL: [Self; 4] = [Self::Front, Self::Rear, Self::Left, Self::Right];

    /// The way it faces.
    pub(crate) fn faces(self) -> Vec3 {
        match self {
            Self::Front => Vec3::Z,
            Self::Rear => Vec3::NEG_Z,
            Self::Left => Vec3::X,
            Self::Right => Vec3::NEG_X,
        }
    }

    /// The level axis along it.
    fn along(self) -> Vec3 {
        match self {
            Self::Front | Self::Rear => Vec3::X,
            Self::Left | Self::Right => Vec3::Z,
        }
    }
}

const COLUMNS: usize = 7;
/// Heights measured (m): over the running gear, up to the deck.
const ROWS_M: [f32; 5] = [0.7, 0.95, 1.2, 1.45, 1.7];
/// Outermost column, as a share of the hull's half extent.
const EDGE: f32 = 0.72;
/// What lies further in than this share of the half extent is no plate of that side: the
/// view went over the deck or into an open bed.
const INMOST: f32 = 0.4;

/// The armour of one hull.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HullPlates {
    sides: [[[Option<PlatePoint>; COLUMNS]; ROWS_M.len()]; 4],
}

impl HullPlates {
    /// Measure a hull: its body without turret, gun, wheels and fittings that come and go.
    pub(crate) fn of(subs: &[RgmSubmesh]) -> Option<Self> {
        let body = || subs.iter().filter(|s| s.part_kind == MeshPartKind::Body && !s.name.contains(':'));
        let triangles = || {
            body().flat_map(|s| {
                let corner = |i: &u32| s.positions.get(*i as usize).map(|p| Vec3::from_array(*p));
                s.indices.as_chunks::<3>().0.iter().filter_map(move |[a, b, c]| Some([corner(a)?, corner(b)?, corner(c)?]))
            })
        };
        let half = triangles().flatten().fold(Vec3::ZERO, |far, p| far.max(p.abs()));
        if half.x < 0.2 || half.z < 0.2 {
            return None;
        }
        let mut sides = [[[None; COLUMNS]; ROWS_M.len()]; 4];
        for triangle in triangles() {
            for (side, grid) in HullSide::ALL.into_iter().zip(&mut sides) {
                measure(side, half, triangle, grid);
            }
        }
        for (side, grid) in HullSide::ALL.into_iter().zip(&mut sides) {
            let inmost = half.dot(side.faces().abs()) * INMOST;
            for cell in grid.iter_mut().flatten() {
                *cell = cell.filter(|p: &PlatePoint| p.at.dot(side.faces()) > inmost);
            }
        }
        sides.iter().flatten().flatten().any(Option::is_some).then_some(Self { sides })
    }

    /// The plate of `side` nearest to a place on it: `across` and `up` run `0..1`.
    pub(crate) fn near(&self, side: HullSide, across: f32, up: f32) -> Option<PlatePoint> {
        let want = Vec2::new(across * (COLUMNS - 1) as f32, up * (ROWS_M.len() - 1) as f32);
        let grid = &self.sides[side as usize];
        let cells = grid.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().map(move |(c, p)| (c, r, p)));
        cells
            .filter_map(|(c, r, p)| Some((Vec2::new(c as f32, r as f32).distance_squared(want), (*p)?)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p)
    }
}

/// Keep, for every grid point of `side` this triangle covers, the outermost surface.
fn measure(side: HullSide, half: Vec3, triangle: [Vec3; 3], grid: &mut [[Option<PlatePoint>; COLUMNS]; ROWS_M.len()]) {
    let (out, along) = (side.faces(), side.along());
    let [a, b, c] = triangle.map(|p| Vec2::new(p.dot(along), p.y));
    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
    let area = (b - a).perp_dot(c - a);
    if area.abs() < 1.0e-8 {
        return;
    }
    let reach = half.dot(along) * EDGE;
    for (r, &y) in ROWS_M.iter().enumerate() {
        if y < lo.y || y > hi.y {
            continue;
        }
        for (k, cell) in grid[r].iter_mut().enumerate() {
            let p = Vec2::new(reach * (2.0 * k as f32 / (COLUMNS - 1) as f32 - 1.0), y);
            let (u, v) = ((p - a).perp_dot(c - a) / area, (b - a).perp_dot(p - a) / area);
            if u < 0.0 || v < 0.0 || u + v > 1.0 {
                continue;
            }
            let at = triangle[0] + (triangle[1] - triangle[0]) * u + (triangle[2] - triangle[0]) * v;
            if cell.is_none_or(|held| at.dot(out) > held.at.dot(out)) {
                let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]).normalize_or(out);
                let normal = if normal.dot(out) < 0.0 { -normal } else { normal };
                *cell = Some(PlatePoint { at, normal });
            }
        }
    }
}
