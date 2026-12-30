//! The symbols of the maps: what stands for a squad, a capture point and a base building on
//! the corner minimap, the tactical map and the second monitor's.
//!
//! - On all three a squad wears the symbol its own blueprint names, the one on its banner over
//!   the battlefield, on a plate in its player's colour. On the corner minimap it is 10 to 20
//!   pixels across, where the thin lines of retail's art would fade to grey: there its white is
//!   drawn stronger ([`fitted`]).
//! - Where the game's art is missing, a symbol of its class stands in: a soldier, a machine gun,
//!   a mortar, a tank.
//! - The plate says the class once more: round for men on foot, square for a crew and its
//!   weapon, long for a vehicle, and larger the heavier it is.
//!
//! Every symbol is drawn once for the size it is needed in and kept ([`GlyphSheet`]).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use bevy::prelude::{Assets, Image};
use poz2_sim::protocol::{RetailUnitIdentity, UnitBody};
use poz2_sim::{BuildingKind, Faction, PointKind, SimWorld, Squad, SquadId, SquadRole};

use crate::gui::UiIconBank;

/// What a squad is, as far as the maps tell squads apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum UnitMark {
    Infantry,
    Engineer,
    Sniper,
    Medic,
    MachineGun,
    Mortar,
    AtGun,
    /// A gun that is laid by hand and fires over hills.
    Howitzer,
    LightVehicle,
    Halftrack,
    /// Rockets or a howitzer on wheels or tracks.
    ArtilleryVehicle,
    MediumTank,
    HeavyTank,
}

impl UnitMark {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 13] = [
        Self::Infantry,
        Self::Engineer,
        Self::Sniper,
        Self::Medic,
        Self::MachineGun,
        Self::Mortar,
        Self::AtGun,
        Self::Howitzer,
        Self::LightVehicle,
        Self::Halftrack,
        Self::ArtilleryVehicle,
        Self::MediumTank,
        Self::HeavyTank,
    ];

    /// By the types the squad's retail blueprint lists (`squad_type_ext`, and `type_ext` of its
    /// soldiers or its weapon). Retail sorts armour with them too: `heavy_vehicle_icon` picks
    /// the heavy tank's icon.
    pub(crate) fn of(sq: &Squad) -> Self {
        let stem = sq.retail_squad.rsplit(['/', '\\']).next().unwrap_or_default().trim_end_matches(".rgd");
        RetailUnitIdentity::by_sbps(stem).map_or_else(|| Self::of_role(sq.role), Self::of_blueprint)
    }

    fn of_blueprint(unit: &RetailUnitIdentity) -> Self {
        let squad = |t: &str| unit.squad_types.contains(&t);
        let has = |t: &str| squad(t) || unit.unit_types.contains(&t);
        match unit.body {
            UnitBody::TeamWeapon if squad("mortar") => Self::Mortar,
            UnitBody::TeamWeapon if squad("hmg") => Self::MachineGun,
            // An infantry gun is listed with the anti-tank guns, but lobs its shells.
            UnitBody::TeamWeapon if squad("at_gun") && !unit.indirect => Self::AtGun,
            UnitBody::TeamWeapon => Self::Howitzer,
            UnitBody::Vehicle if unit.indirect => Self::ArtilleryVehicle,
            UnitBody::Vehicle if squad("heavy_tank") || squad("heavy_vehicle_icon") => Self::HeavyTank,
            UnitBody::Vehicle if ["m5_halftrack", "251_halftrack", "250_mortar_halftrack"].into_iter().any(squad) => {
                Self::Halftrack
            }
            UnitBody::Vehicle if squad("light_vehicle") || !["medium_tank", "assault_gun"].into_iter().any(squad) => {
                Self::LightVehicle
            }
            UnitBody::Vehicle => Self::MediumTank,
            UnitBody::Infantry if has("medic") => Self::Medic,
            // Officers who mark a target are typed as snipers too.
            UnitBody::Infantry if has("snipers") && !has("assault_officer") && !has("officer") => Self::Sniper,
            UnitBody::Infantry if has("builder") && (squad("combat_engineer") || squad("pioneer")) => Self::Engineer,
            UnitBody::Infantry => Self::Infantry,
        }
    }

    /// For a squad of no known blueprint.
    fn of_role(role: SquadRole) -> Self {
        match role {
            SquadRole::Pioneer => Self::Engineer,
            SquadRole::LineInfantry | SquadRole::EliteInfantry => Self::Infantry,
            SquadRole::Sniper => Self::Sniper,
            SquadRole::MachineGun => Self::MachineGun,
            SquadRole::AtGun => Self::AtGun,
            SquadRole::Mortar => Self::Mortar,
            SquadRole::ScoutVehicle => Self::LightVehicle,
            SquadRole::Halftrack => Self::Halftrack,
            SquadRole::AssaultGun | SquadRole::LightTank | SquadRole::TankDestroyer => Self::MediumTank,
            SquadRole::RocketArtillery => Self::ArtilleryVehicle,
        }
    }

    /// Half the plate's width and height, in units of the corner minimap.
    pub(crate) fn half(self) -> (f32, f32) {
        match self {
            Self::Infantry | Self::Engineer | Self::Sniper | Self::Medic => (4.7, 4.7),
            Self::MachineGun | Self::Mortar | Self::AtGun | Self::Howitzer => (4.6, 4.6),
            Self::LightVehicle | Self::Halftrack | Self::ArtilleryVehicle => (5.7, 4.2),
            Self::MediumTank => (6.4, 4.5),
            Self::HeavyTank => (7.4, 5.1),
        }
    }

    fn plate(self) -> Shape {
        let (w, h) = self.half();
        match self {
            Self::Infantry | Self::Engineer | Self::Sniper | Self::Medic => Shape::Disc((0.0, 0.0), w),
            Self::MachineGun | Self::Mortar | Self::AtGun | Self::Howitzer => Shape::Slab((0.0, 0.0), (w, h), 0.9),
            _ => Shape::Slab((0.0, 0.0), (w, h), 0.6 * h),
        }
    }

    /// The drawn symbol, the barrel to the right.
    fn drawing(self) -> Drawing {
        use Shape::{Bar, Disc, Poly, Ring, Slab};
        match self {
            // Helmet, face and shoulders.
            Self::Infantry => Drawing::of(&[
                Disc((0.0, -1.5), 1.45),
                Bar((-2.0, -1.3), (2.0, -1.3), 0.35),
                Poly(&[(-2.9, 3.1), (-2.3, 1.1), (-1.0, 0.6), (1.0, 0.6), (2.3, 1.1), (2.9, 3.1)]),
            ]),
            // A spanner.
            Self::Engineer => Drawing {
                add: &[Bar((-2.3, 2.3), (0.9, -0.9), 0.85), Disc((1.3, -1.3), 2.0)],
                cut: &[Slab((2.4, -2.4), (1.0, 1.0), 0.5)],
            },
            // A telescopic sight.
            Self::Sniper => Drawing::of(&[
                Ring((0.0, 0.0), 2.4, 0.45),
                Bar((0.0, -3.4), (0.0, -1.4), 0.45),
                Bar((0.0, 3.4), (0.0, 1.4), 0.45),
                Bar((-3.4, 0.0), (-1.4, 0.0), 0.45),
                Bar((3.4, 0.0), (1.4, 0.0), 0.45),
            ]),
            Self::Medic => {
                Drawing::of(&[Slab((0.0, 0.0), (1.05, 3.0), 0.2), Slab((0.0, 0.0), (3.0, 1.05), 0.2)])
            }
            // A gun on its tripod.
            Self::MachineGun => Drawing::of(&[
                Bar((-0.6, -1.6), (3.5, -1.6), 0.55),
                Slab((-1.7, -1.5), (1.7, 1.1), 0.3),
                Bar((-0.9, -0.6), (-2.7, 3.0), 0.5),
                Bar((-0.9, -0.6), (1.5, 3.0), 0.5),
            ]),
            // A steep tube on its plate, held up by a leg.
            Self::Mortar => Drawing::of(&[
                Bar((-1.6, 2.0), (1.3, -2.9), 0.95),
                Bar((-3.2, 2.9), (-0.4, 2.9), 0.55),
                Bar((0.7, -0.9), (2.8, 3.0), 0.45),
            ]),
            // A long barrel through a shield, on a wheel.
            Self::AtGun => Drawing {
                add: &[
                    Bar((-1.0, -0.7), (3.7, -0.7), 0.5),
                    Bar((-0.7, -3.0), (-0.7, 0.9), 0.6),
                    Disc((-0.7, 1.7), 1.6),
                    Bar((-1.6, 1.6), (-3.6, 2.9), 0.45),
                ],
                cut: &[Disc((-0.7, 1.7), 0.6)],
            },
            // A thick barrel high in the air, on a wheel.
            Self::Howitzer => Drawing {
                add: &[
                    Bar((-1.4, 1.0), (2.6, -2.8), 0.85),
                    Disc((-0.4, 1.5), 1.8),
                    Bar((-1.4, 1.6), (-3.5, 2.9), 0.5),
                ],
                cut: &[Disc((-0.4, 1.5), 0.7)],
            },
            // A car.
            Self::LightVehicle => Drawing {
                add: &[
                    Poly(&[
                        (-4.0, 1.0),
                        (-4.0, -0.7),
                        (-2.3, -0.9),
                        (-1.4, -2.5),
                        (1.5, -2.5),
                        (2.3, -0.8),
                        (4.0, -0.4),
                        (4.0, 1.0),
                    ]),
                    Disc((-2.3, 1.4), 1.3),
                    Disc((2.3, 1.4), 1.3),
                ],
                cut: &[Slab((0.1, -1.5), (0.8, 0.35), 0.1)],
            },
            // An open box on a track, a wheel in front.
            Self::Halftrack => Drawing::of(&[
                Poly(&[(-4.4, 0.2), (-4.4, -2.3), (0.9, -2.3), (1.5, -1.0), (4.4, -0.7), (4.4, 0.2)]),
                Slab((-2.0, 1.7), (2.4, 0.95), 0.9),
                Disc((3.0, 1.4), 1.25),
            ]),
            // Rockets over a track.
            Self::ArtilleryVehicle => Drawing::of(&[
                Slab((-0.3, 2.0), (3.9, 0.95), 0.9),
                Bar((-3.4, 0.2), (-0.4, -2.8), 0.5),
                Bar((-1.2, 0.2), (1.8, -2.8), 0.5),
                Bar((1.0, 0.2), (4.0, -2.8), 0.5),
            ]),
            Self::MediumTank => Drawing::of(&[
                Slab((-0.3, 1.6), (4.3, 1.15), 1.1),
                Slab((-0.4, 0.1), (3.5, 0.7), 0.2),
                Slab((-1.0, -1.5), (1.9, 1.1), 0.4),
                Bar((0.8, -1.6), (4.8, -1.6), 0.45),
            ]),
            // The same with a longer, thicker gun and its muzzle brake.
            Self::HeavyTank => Drawing::of(&[
                Slab((-0.5, 1.8), (4.8, 1.3), 1.2),
                Slab((-0.6, 0.1), (4.1, 0.8), 0.2),
                Slab((-1.4, -1.8), (2.3, 1.3), 0.4),
                Bar((0.8, -1.8), (5.2, -1.8), 0.6),
                Slab((5.3, -1.8), (0.55, 1.05), 0.1),
            ]),
        }
    }
}

/// A shape of a drawing, in units: `y` runs down.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// Centre and radius.
    Disc((f32, f32), f32),
    /// Centre, radius of the line and half its width.
    Ring((f32, f32), f32, f32),
    /// Two ends and half the width; the ends are round.
    Bar((f32, f32), (f32, f32), f32),
    /// Centre, half the size and the radius of the corners.
    Slab((f32, f32), (f32, f32), f32),
    Poly(&'static [(f32, f32)]),
}

impl Shape {
    /// How far outside the shape `(x, y)` lies; negative inside.
    fn distance(self, (x, y): (f32, f32)) -> f32 {
        match self {
            Self::Disc((cx, cy), r) => (x - cx).hypot(y - cy) - r,
            Self::Ring((cx, cy), r, half) => ((x - cx).hypot(y - cy) - r).abs() - half,
            Self::Bar(a, b, half) => to_segment((x, y), a, b) - half,
            Self::Slab((cx, cy), (w, h), round) => {
                let (dx, dy) = ((x - cx).abs() - w + round, (y - cy).abs() - h + round);
                dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - round
            }
            Self::Poly(corners) => {
                let mut inside = false;
                let mut nearest = f32::MAX;
                let mut from = corners[corners.len() - 1];
                for &to in corners {
                    nearest = nearest.min(to_segment((x, y), from, to));
                    if (to.1 > y) != (from.1 > y) && x < (from.0 - to.0) * (y - to.1) / (from.1 - to.1) + to.0 {
                        inside = !inside;
                    }
                    from = to;
                }
                if inside { -nearest } else { nearest }
            }
        }
    }
}

fn to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Shapes laid together, less what is cut out of them.
#[derive(Debug, Clone, Copy)]
struct Drawing {
    add: &'static [Shape],
    cut: &'static [Shape],
}

impl Drawing {
    const fn of(add: &'static [Shape]) -> Self {
        Self { add, cut: &[] }
    }

    fn distance(self, at: (f32, f32)) -> f32 {
        let body = self.add.iter().map(|s| s.distance(at)).fold(f32::MAX, f32::min);
        self.cut.iter().map(|s| -s.distance(at)).fold(body, f32::max)
    }
}

const STAR: [(f32, f32); 10] = [
    (0.0, -7.4),
    (1.98, -2.72),
    (7.04, -2.29),
    (3.2, 1.04),
    (4.35, 5.99),
    (0.0, 3.36),
    (-4.35, 5.99),
    (-3.2, 1.04),
    (-7.04, -2.29),
    (-1.98, -2.72),
];

/// The icon of a capture point: it stands alone, without a plate.
fn point_drawing(kind: PointKind) -> Drawing {
    use Shape::{Bar, Poly, Slab};
    match kind {
        PointKind::Victory => Drawing::of(&[Poly(&STAR)]),
        // A jerrycan: the spout, the handle over the hole behind it, and the pressed cross.
        PointKind::Fuel => Drawing {
            add: &[
                Slab((0.0, 1.0), (4.0, 4.6), 0.9),
                Slab((1.3, -4.0), (2.2, 1.5), 0.5),
                Bar((-2.7, -5.0), (-1.0, -5.0), 0.7),
                Bar((-3.2, -4.6), (-3.2, -3.0), 0.7),
            ],
            cut: &[Bar((-1.9, -0.9), (1.9, 3.3), 0.45), Bar((1.9, -0.9), (-1.9, 3.3), 0.45)],
        },
        // Three rounds.
        PointKind::Munition => Drawing {
            add: &[
                Poly(&[(-5.5, 5.4), (-5.5, -1.7), (-4.0, -5.0), (-2.5, -1.7), (-2.5, 5.4)]),
                Poly(&[(-1.5, 5.4), (-1.5, -2.7), (0.0, -6.0), (1.5, -2.7), (1.5, 5.4)]),
                Poly(&[(2.5, 5.4), (2.5, -1.7), (4.0, -5.0), (5.5, -1.7), (5.5, 5.4)]),
            ],
            cut: &[Slab((0.0, 3.6), (7.0, 0.35), 0.0)],
        },
        // A small flag.
        PointKind::Strategic => Drawing::of(&[
            Bar((-2.6, -4.2), (-2.6, 4.6), 0.65),
            Poly(&[(-2.6, -4.8), (4.2, -2.4), (-2.6, 0.2)]),
        ]),
    }
}

/// How far a point's icon reaches from its middle, in units.
pub(crate) fn point_reach(kind: PointKind) -> f32 {
    match kind {
        PointKind::Victory => 7.4,
        PointKind::Fuel | PointKind::Munition => 6.4,
        PointKind::Strategic => 5.4,
    }
}

/// A base building: a plate and, on it, what it makes.
fn building_shapes(kind: BuildingKind) -> (Drawing, Drawing) {
    use Shape::{Bar, Disc, Poly, Slab};
    const SHED: Drawing = Drawing::of(&[Slab((0.0, 0.0), (4.0, 4.0), 0.4)]);
    match kind {
        // A house with a flag on it.
        BuildingKind::Hq => (
            Drawing::of(&[Poly(&[(-4.6, 4.2), (-4.6, -1.2), (0.0, -5.0), (4.6, -1.2), (4.6, 4.2)])]),
            Drawing::of(&[Bar((-1.5, -2.2), (-1.5, 3.0), 0.5), Poly(&[(-1.5, -2.7), (2.7, -1.1), (-1.5, 0.6)])]),
        ),
        // Crossed rifles.
        BuildingKind::Barracks => {
            (SHED, Drawing::of(&[Bar((-2.4, -2.4), (2.4, 2.4), 0.5), Bar((2.4, -2.4), (-2.4, 2.4), 0.5)]))
        }
        // A gun on its wheel.
        BuildingKind::SupportDepot => {
            (SHED, Drawing::of(&[Bar((-2.6, 0.9), (2.8, -1.8), 0.5), Disc((-0.8, 1.6), 1.2)]))
        }
        // A truck.
        BuildingKind::MotorPool => (
            SHED,
            Drawing::of(&[
                Slab((-1.0, -0.6), (1.9, 1.4), 0.2),
                Slab((1.9, 0.1), (0.9, 0.7), 0.2),
                Disc((-1.6, 1.6), 0.8),
                Disc((1.7, 1.6), 0.8),
            ]),
        ),
        // A tank.
        BuildingKind::TankDepot => (
            SHED,
            Drawing::of(&[
                Slab((0.0, 1.2), (3.0, 1.0), 0.8),
                Slab((-0.5, -0.9), (1.4, 0.9), 0.3),
                Bar((0.6, -1.0), (3.1, -1.0), 0.4),
            ]),
        ),
        // The maps leave it out (`building_on_map`).
        BuildingKind::BaseBunker => (SHED, Drawing::of(&[])),
    }
}

/// The width of the dark line round a symbol, in units.
const EDGE: f32 = 1.0;
/// How far outside its plate the rim of a squad in trouble ends.
const RIM: f32 = 1.9;
/// Where the ring of a selected squad starts and ends outside its plate.
const HALO: (f32, f32) = (2.3, 3.4);
/// How far everything round a plate reaches.
pub(crate) const CLEAR: f32 = HALO.1;

/// A retail symbol: white lines with a black outline on nothing.
struct SymbolArt {
    width: usize,
    height: usize,
    /// How much of a texel is white, and how much of it black.
    ink: Vec<f32>,
    dark: Vec<f32>,
    /// What is drawn on: left, top, right, bottom.
    content: [usize; 4],
}

/// Symbols whose middling opaque texel is darker than this are thin lines, more outline than
/// white: they are drawn one texel bolder. The vehicles' silhouettes are not.
const THIN_ART_LIGHT: f32 = 0.8;

impl SymbolArt {
    /// From the first `width` × `height` texels of `rgba`.
    fn of(width: usize, height: usize, rgba: &[u8]) -> Option<Self> {
        let texels = rgba.get(..width * height * 4)?.as_chunks::<4>().0;
        let share = |v: u8| f32::from(v) / 255.0;
        let light = |t: &[u8; 4]| (share(t[0]) + share(t[1]) + share(t[2])) / 3.0;
        let mut opaque: Vec<f32> = texels.iter().filter(|t| t[3] > 200).map(light).collect();
        let on = |x: usize, y: usize| texels[y * width + x][3] > 60;
        let columns: Vec<usize> = (0..width).filter(|x| (0..height).any(|y| on(*x, y))).collect();
        let rows: Vec<usize> = (0..height).filter(|y| (0..width).any(|x| on(x, *y))).collect();
        let content = [*columns.first()?, *rows.first()?, columns.last()? + 1, rows.last()? + 1];
        if opaque.is_empty() {
            return None;
        }
        opaque.sort_unstable_by(f32::total_cmp);
        let white: Vec<f32> = texels.iter().map(|t| light(t) * share(t[3])).collect();
        let ink = if opaque[opaque.len() / 2] < THIN_ART_LIGHT {
            let at = |x: usize, y: usize, dx: isize, dy: isize| {
                let (x, y) = (x.checked_add_signed(dx), y.checked_add_signed(dy));
                x.zip(y).filter(|(x, y)| *x < width && *y < height).map_or(0.0, |(x, y)| white[y * width + x])
            };
            let bolder = |i: usize| {
                let (x, y) = (i % width, i / width);
                let beside = [(-1, 0), (1, 0), (0, -1), (0, 1)].map(|(dx, dy)| at(x, y, dx, dy));
                white[i].max(beside.into_iter().fold(0.0, f32::max) * share(texels[i][3]))
            };
            (0..white.len()).map(bolder).collect()
        } else {
            white
        };
        let dark = texels.iter().zip(&ink).map(|(t, ink)| (share(t[3]) - ink).max(0.0)).collect();
        Some(Self { width, height, ink, dark, content })
    }

    /// `(dark, ink)` at `(x, y)` of the art, between its texels.
    fn sample(&self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let mut sum = (0.0, 0.0);
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let part = (1.0 - (x - left - dx).abs()) * (1.0 - (y - top - dy).abs());
            let (tx, ty) = (left + dx, top + dy);
            if tx >= 0.0 && ty >= 0.0 && (tx as usize) < self.width && (ty as usize) < self.height {
                let i = ty as usize * self.width + tx as usize;
                sum = (sum.0 + part * self.dark[i], sum.1 + part * self.ink[i]);
            }
        }
        sum
    }
}

/// A symbol of the maps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// A squad by its class.
    Unit(UnitMark),
    /// A squad by the retail symbol its blueprint names, on the plate of its class.
    Symbol(UnitMark, &'static str),
    /// A line of its own colour round the dark one of a squad. The dark one parts it from the
    /// plate, so it can be told on every player's colour.
    Rim(UnitMark),
    /// The ring round a selected squad.
    Halo(UnitMark),
    Point(PointKind),
    Building(BuildingKind),
}

impl Hash for Glyph {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Unit(mark) | Self::Rim(mark) | Self::Halo(mark) => mark.hash(state),
            Self::Symbol(mark, name) => (mark, name).hash(state),
            // The simulation's point kinds have no hash of their own.
            Self::Point(kind) => (*kind as u8).hash(state),
            Self::Building(kind) => kind.hash(state),
        }
    }
}

/// Round every symbol, whatever lies under it.
pub(crate) const DARK: [u8; 3] = [8, 10, 16];
const LIGHT: [u8; 3] = [250, 252, 255];

/// How bright a colour is to the eye, 0 to 1.
fn luminance(rgb: [u8; 3]) -> f32 {
    let [r, g, b] = rgb.map(|v| (f32::from(v) / 255.0).powf(2.2));
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The ink that reads on a plate: white as long as that stands out three to one, else dark.
fn ink_on(plate: [u8; 3]) -> [u8; 3] {
    if luminance(plate) > 0.27 { DARK } else { LIGHT }
}

/// A glyph at one size: how much of each texel the edge, the plate, the ink's outline and the
/// ink cover, in the order they lie on each other.
pub(crate) struct Sprite {
    /// Texels a side, odd: the glyph's middle is the middle of a texel.
    side: usize,
    texels: Vec<[u8; 4]>,
}

impl Sprite {
    fn draw(glyph: Glyph, k: f32, arts: &HashMap<&'static str, SymbolArt>) -> Self {
        let reach = match glyph {
            Glyph::Unit(mark) | Glyph::Symbol(mark, _) | Glyph::Rim(mark) | Glyph::Halo(mark) => mark.half().0 + CLEAR,
            Glyph::Point(_) => 8.6,
            Glyph::Building(_) => 7.0,
        };
        let half = (reach * k).ceil() as usize + 1;
        let side = 2 * half + 1;
        let cover = |distance: f32| (0.5 - distance * k).clamp(0.0, 1.0);
        let art = match glyph {
            Glyph::Symbol(_, name) => arts.get(name),
            _ => None,
        };
        let mut texels = Vec::with_capacity(side * side);
        for i in 0..side * side {
            let (px, py) = ((i % side) as f32 - half as f32, (i / side) as f32 - half as f32);
            let at = (px / k, py / k);
            let [edge, plate, dark, ink] = match glyph {
                Glyph::Unit(mark) | Glyph::Symbol(mark, _) => {
                    let d = mark.plate().distance(at);
                    // A second line inside the plate of a heavy tank.
                    let rim = if mark == UnitMark::HeavyTank { cover((d + 0.75).abs() - 0.3) } else { 0.0 };
                    let (dark, ink) = match art {
                        Some(art) => fitted(art, mark, k, (px, py)),
                        None => (0.0, cover(mark.drawing().distance(at))),
                    };
                    [cover(d - EDGE), cover(d), dark, ink.max(rim) * cover(d)]
                }
                Glyph::Rim(mark) => [0.0, cover(mark.plate().distance(at) - RIM), 0.0, 0.0],
                Glyph::Halo(mark) => {
                    let d = mark.plate().distance(at);
                    [0.0, cover(d - HALO.1) - cover(d - HALO.0), 0.0, 0.0]
                }
                Glyph::Point(kind) => {
                    let d = point_drawing(kind).distance(at);
                    [cover(d - EDGE), cover(d), 0.0, 0.0]
                }
                Glyph::Building(kind) => {
                    let (plate, mark) = building_shapes(kind);
                    let d = plate.distance(at);
                    [cover(d - EDGE), cover(d), 0.0, cover(mark.distance(at))]
                }
            };
            texels.push([edge, plate, dark, ink].map(|v| (v * 255.0).round() as u8));
        }
        Self { side, texels }
    }

    /// Lay the glyph on the `size` × `size` picture `buf` with its middle at `at`, turned by
    /// `turn` (rad, clockwise). `rgb` is the colour of the plate, or of all of a symbol that
    /// has none.
    pub(crate) fn stamp(&self, buf: &mut [u8], size: usize, at: (f32, f32), turn: f32, rgb: [u8; 3]) {
        let half = (self.side / 2) as i32;
        let (cx, cy) = (at.0.round() as i32, at.1.round() as i32);
        // Turned, the corners reach further than the sides.
        let reach = if turn == 0.0 { half } else { (half as f32 * std::f32::consts::SQRT_2).ceil() as i32 };
        let (sin, cos) = turn.sin_cos();
        let layers = [DARK, rgb, DARK, ink_on(rgb)];
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x as usize >= size || y as usize >= size {
                    continue;
                }
                let cover = if turn == 0.0 {
                    self.texels[(dy + half) as usize * self.side + (dx + half) as usize]
                } else {
                    let (fx, fy) = (dx as f32, dy as f32);
                    self.between(fx * cos + fy * sin + half as f32, fy * cos - fx * sin + half as f32)
                };
                if cover == [0; 4] {
                    continue;
                }
                let texel = &mut buf[(y as usize * size + x as usize) * 4..][..3];
                for (share, rgb) in cover.into_iter().zip(layers).filter(|(share, _)| *share > 0) {
                    for (c, v) in texel.iter_mut().zip(rgb) {
                        let mixed = u32::from(*c) * u32::from(255 - share) + u32::from(v) * u32::from(share);
                        *c = ((mixed + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    /// The cover at a place between texels.
    fn between(&self, x: f32, y: f32) -> [u8; 4] {
        let (left, top) = (x.floor(), y.floor());
        let mut sum = [0.0f32; 4];
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (tx, ty) = (left + dx, top + dy);
            if tx < 0.0 || ty < 0.0 || tx as usize >= self.side || ty as usize >= self.side {
                continue;
            }
            let part = (1.0 - (x - tx).abs()) * (1.0 - (y - ty).abs());
            let texel = self.texels[ty as usize * self.side + tx as usize];
            (0..4).for_each(|i| sum[i] += part * f32::from(texel[i]));
        }
        sum.map(|v| v.round() as u8)
    }
}

/// How many times stronger the white of retail's art is drawn at most where it is made smaller. A
/// line at half its width covers half of a texel and would be half as white; much more than this
/// and the gaps in an insignia fill up.
const MOST_STRONGER: f32 = 1.6;

/// `(dark, ink)` of `art` at `(px, py)` texels from the middle of the plate of `mark`. What is
/// drawn on the art sits in the middle, texel for texel where the plate has room for it. Made
/// smaller, a line that is thinner than a texel keeps its white ([`MOST_STRONGER`]).
fn fitted(art: &SymbolArt, mark: UnitMark, k: f32, (px, py): (f32, f32)) -> (f32, f32) {
    let [left, top, right, bottom] = art.content.map(|v| v as f32);
    let (w, h) = mark.half();
    // A square in a circle reaches the line sooner than one in a square.
    let room = if matches!(mark.plate(), Shape::Disc(..)) { 0.80 } else { 0.93 };
    let scale = (2.0 * w * k * room / (right - left)).min(2.0 * h * k * room / (bottom - top)).min(4.0);
    let scale = if (0.9..1.25).contains(&scale) { 1.0 } else { scale };
    let on = |px: f32, py: f32| {
        // Whole texels off the middle, so that a copy to scale stays as sharp as the art.
        let middle = (((left + right) * 0.5).floor() + 0.5, ((top + bottom) * 0.5).floor() + 0.5);
        art.sample(middle.0 + px / scale, middle.1 + py / scale)
    };
    if scale >= 1.0 {
        return on(px, py);
    }
    let steps = [-1.0 / 3.0, 0.0, 1.0 / 3.0];
    let all = steps.iter().flat_map(|dy| steps.iter().map(move |dx| (dx, dy)));
    let sum = all.map(|(dx, dy)| on(px + dx, py + dy)).fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    let ink = (sum.1 / 9.0 * (1.0 / scale).min(MOST_STRONGER)).min(1.0);
    ((sum.0 / 9.0).min(1.0 - ink), ink)
}

/// What a squad wears, and what it was looked up by.
struct SquadLook {
    retail_squad: String,
    role: SquadRole,
    army: Faction,
    mark: UnitMark,
    symbol: &'static str,
}

/// The drawn symbols, each in every size it was asked for.
#[derive(Default)]
pub(crate) struct GlyphSheet {
    sprites: HashMap<(Glyph, u32), Sprite>,
    arts: HashMap<&'static str, SymbolArt>,
    looks: HashMap<SquadId, SquadLook>,
}

impl GlyphSheet {
    /// `glyph` at `k` texels a unit.
    pub(crate) fn get(&mut self, glyph: Glyph, k: f32) -> &Sprite {
        let arts = &self.arts;
        self.sprites.entry((glyph, k.to_bits())).or_insert_with(|| Sprite::draw(glyph, k, arts))
    }

    fn look(&mut self, world: &SimWorld, sq: &Squad) -> &SquadLook {
        let army = world.players.get(usize::from(sq.owner)).map_or(Faction::Soviet, |p| p.faction);
        let same = |l: &SquadLook| (l.army, l.role) == (army, sq.role) && l.retail_squad == sq.retail_squad;
        if !self.looks.get(&sq.id).is_some_and(same) {
            let look = SquadLook {
                retail_squad: sq.retail_squad.clone(),
                role: sq.role,
                army,
                mark: UnitMark::of(sq),
                symbol: crate::unit_banner::banner_symbol(sq, army),
            };
            self.looks.insert(sq.id, look);
        }
        &self.looks[&sq.id]
    }

    /// The class of `sq`.
    pub(crate) fn mark(&mut self, world: &SimWorld, sq: &Squad) -> UnitMark {
        self.look(world, sq).mark
    }

    /// The symbol on the banner of `sq` where the game's art is there ([`Self::learn`]), else
    /// that of its class.
    pub(crate) fn banner(&mut self, world: &SimWorld, sq: &Squad) -> Glyph {
        let &SquadLook { mark, symbol, .. } = self.look(world, sq);
        if self.arts.contains_key(symbol) { Glyph::Symbol(mark, symbol) } else { Glyph::Unit(mark) }
    }

    /// Squads come and go all match.
    pub(crate) fn forget_the_gone(&mut self, world: &SimWorld) {
        if self.looks.len() > 2 * world.squads.len() + 32 {
            self.looks.retain(|id, _| world.squads.contains_key(id));
        }
    }

    /// Take over the retail symbols of these squads, each the first time it is seen.
    pub(crate) fn learn<'a>(
        &mut self,
        world: &SimWorld,
        squads: impl Iterator<Item = &'a Squad>,
        icons: &UiIconBank,
        images: &Assets<Image>,
    ) {
        for sq in squads {
            let symbol = self.look(world, sq).symbol;
            if self.arts.contains_key(symbol) {
                continue;
            }
            let art = icons.handles.get(symbol).and_then(|handle| images.get(handle));
            let art = art.and_then(|art| SymbolArt::of(art.width() as usize, art.height() as usize, crate::engine_helpers::pixels(art)));
            if let Some(art) = art {
                self.arts.insert(symbol, art);
            }
        }
    }
}

#[cfg(test)]
#[path = "map_glyphs_tests.rs"]
mod tests;
