//! Milestone 85: structures sit on the ground they are given.
//!
//! A structure stood upright at the height of the ground under its middle. On most maps the
//! ground of a base is not level, and at one base in five the earth came through a tenth of
//! the floor of a tent while the walls on its other side hung in the air. Retail digs the
//! ground out under every base building it places and levels the yard of a British base
//! (`simulation/deformdata`). Here the ground belongs to the simulation and stays as the map
//! has it: a structure leans with it instead, a house a few degrees at most, and stands at
//! the height that leaves the least of a gap under its walls and of earth on its floor
//! ([`Sole::seat`]). What gap is left where the ground drops away is filled: earth is banked
//! up under it, in the ground's own colours ([`Sole::bank`]).

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::math::Mat3;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::transform::TransformSystem;
use poz2_art::RgmSubmesh;
use poz2_sim::SimWorld;

use crate::seated::{Skirt, dress_skirts};
use crate::structure_looks::Dressed;
use crate::units::{UnitArtKind, UnitRenderLibrary};
use crate::{BasePerimeterVisual, SimResource};

pub(crate) struct FootingPlugin;

impl Plugin for FootingPlugin {
    fn build(&self, app: &mut App) {
        // A bank wears the ground as any skirt does. One that goes is gone before it is dressed.
        app.add_systems(PostUpdate, bank_up.after(TransformSystem::TransformPropagate).before(dress_skirts));
    }
}

/// What of a model meets the ground, in its own frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sole {
    /// The lowest points along its outline, down in the ground or on it.
    rim: Vec<Vec3>,
    /// Its floors, unless they are dug in deep: retail digs those free, here the ground
    /// covers them.
    floor: Vec<Vec3>,
    heap: Heap,
}

/// The earth that would carry a model if there were no ground under it, as a grid of points
/// [`CELL_M`] apart in its own frame: up to its rim, and falling away outside of that.
#[derive(Clone, Debug, Default)]
struct Heap {
    /// The first point.
    corner: Vec2,
    /// Points along x.
    across: usize,
    heights: Vec<f32>,
}

/// Side of the cells a model is looked at in, metres.
const CELL_M: f32 = 0.25;
/// Above this nothing touches the ground: a soldier sees under it.
const LOW_M: f32 = 0.6;
/// How deep in level ground a floor may lie that still wants to be seen, metres.
const SUNK_M: f32 = 0.05;
/// How far a floor stands clear of the ground, metres: a map's roads and paint lie up to 6 cm
/// over it, and would lie on the floor.
const CLEAR_M: f32 = 0.07;
/// Points kept of a rim or a floor.
const POINTS: usize = 64;
/// How far a bank of earth goes out from a structure, metres.
const BANK_REACH_M: f32 = 1.5;
/// How steeply it falls.
const BANK_SLOPE: f32 = 1.2;
/// It lies this far under the floors it carries, metres.
const BANK_UNDER_M: f32 = 0.03;
/// It covers this much of a rim that goes deeper, metres.
const BANK_LAP_M: f32 = 0.05;
/// A gap up to this is left alone, metres.
const NO_GAP_M: f32 = 0.04;

impl Sole {
    /// The sole of the model `subs`, which is drawn `shift` higher than it was made and cut
    /// off `cut` under the ground. `None` if it touches the ground nowhere.
    pub fn of(subs: &[RgmSubmesh], shift: f32, cut: f32) -> Option<Self> {
        let mut lowest: HashMap<[i32; 2], Vec3> = HashMap::new();
        let mut floor: HashMap<[i32; 2], Vec3> = HashMap::new();
        for sub in subs {
            for t in sub.indices.as_chunks::<3>().0 {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(sub.positions[i as usize]) + Vec3::Y * shift);
                if a.y.min(b.y).min(c.y) > LOW_M {
                    continue;
                }
                // What goes over into the ground is no floor.
                let own = t.iter().all(|&i| sub.own_share.get(i as usize).is_none_or(|share| *share > 200));
                let level = own && (b - a).cross(c - a).normalize_or_zero().y.abs() > 0.97;
                let long = a.distance(b).max(b.distance(c)).max(c.distance(a));
                let steps = (long / (CELL_M * 0.8)).ceil().clamp(1.0, 200.0) as usize;
                for i in 0..=steps {
                    for j in 0..=steps - i {
                        let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
                        let mut p = a + (b - a) * u + (c - a) * v;
                        p.y = p.y.max(-cut);
                        let cell = [p.x, p.z].map(|v| (v / CELL_M).floor() as i32);
                        let low = lowest.entry(cell).or_insert(p);
                        if p.y < low.y {
                            *low = p;
                        }
                        if level && (-SUNK_M..0.4).contains(&p.y) {
                            let high = floor.entry(cell).or_insert(p);
                            if p.y > high.y {
                                *high = p;
                            }
                        }
                    }
                }
            }
        }
        // The outline: something low with nothing low beside it for half a metre.
        let open = |[x, z]: [i32; 2], [dx, dz]: [i32; 2]| {
            (1..=2).all(|k| lowest.get(&[x + dx * k, z + dz * k]).is_none_or(|p| p.y > LOW_M))
        };
        let on_rim = |cell: [i32; 2]| [[1, 0], [-1, 0], [0, 1], [0, -1]].iter().any(|way| open(cell, *way));
        let rim = lowest.iter().filter(|(cell, p)| p.y < 0.05 && on_rim(**cell)).map(|(c, p)| (*c, *p));
        let (rim, floor) = (thinned(rim.collect()), thinned(floor.into_iter().collect()));
        if rim.is_empty() {
            return None;
        }
        // Under its floors, those that lie a little deeper than the ground too.
        let mut floors: Vec<f32> = floor.iter().map(|p| p.y).collect();
        floors.sort_unstable_by(f32::total_cmp);
        let top = floors.get(floors.len() / 20).map_or(0.0, |y| y.min(0.0)) - BANK_UNDER_M;
        let touches = lowest.iter().filter(|(_, p)| p.y < 0.05).map(|(cell, p)| (*cell, top.min(p.y + BANK_LAP_M)));
        let heap = Heap::under(&touches.collect(), top);
        Some(Self { rim, floor, heap })
    }

    /// Where the structure sits that would stand at `flat` on level ground, its model at
    /// `offset` in that frame: as high as shows the least gap and the least earth, and
    /// leaning with the ground under it by up to `lean` (radians).
    pub fn seat(&self, flat: Transform, offset: Vec3, lean: f32, ground: impl Fn(f32, f32) -> f32) -> Transform {
        let base = ground(flat.translation.x, flat.translation.z);
        let own = |p: &Vec3| flat.scale * (*p + offset);
        let under = |p: Vec3| ground(flat.translation.x + p.x, flat.translation.z + p.z) - base;
        // The plane through the ground under it.
        let points: Vec<(Vec3, f32)> = self
            .rim
            .iter()
            .chain(&self.floor)
            .map(|p| flat.rotation * own(p))
            .map(|p| (p, under(p)))
            .collect();
        let slope = slope_of(&points);
        let slope = slope.clamp_length_max(lean.tan());
        let up = Vec3::new(-slope.x, 1.0, -slope.y).normalize();
        let rotation = Quat::from_rotation_arc(Vec3::Y, up) * flat.rotation;
        // How far each point of it lies over the ground when its middle lies on it.
        let over = |points: &[Vec3]| -> Vec<f32> {
            points.iter().map(|p| rotation * own(p)).map(|p| p.y - under(p)).collect()
        };
        let (rim, floor) = (over(&self.rim), over(&self.floor));
        /// As much as it ever shows at a hand's breadth.
        fn shows(over: f32) -> f32 {
            (over / 0.10).clamp(0.0, 1.0)
        }
        let mean = |sum: f32, n: usize| sum / n.max(1) as f32;
        let looks = |lift: f32| {
            // Nobody sees a gap of 2 cm.
            let gaps = mean(rim.iter().map(|o| shows(o + lift - 0.02)).sum(), rim.len());
            let earth = mean(floor.iter().map(|o| shows(CLEAR_M - (o + lift))).sum(), floor.len());
            // Earth on a floor is the worse sight of the two.
            gaps + earth * 2.0 + lift.abs() * 0.05
        };
        let lifts = (-40..=80).map(|i| i as f32 * 0.01);
        let lift = lifts.min_by(|a, b| looks(*a).total_cmp(&looks(*b))).unwrap_or(0.0);
        Transform { translation: Vec3::new(flat.translation.x, base + lift, flat.translation.z), rotation, ..flat }
    }

    /// The earth that has to be banked up under the structure where it sits (`at`, its model
    /// at `offset` in that frame), around `at.translation`. `None` where the ground reaches
    /// up to its rim everywhere.
    pub fn bank(&self, at: Transform, offset: Vec3, ground: impl Fn(f32, f32) -> f32) -> Option<Mesh> {
        let from_middle = |p: Vec3| at.rotation * (at.scale * (p + offset));
        let over = |p: Vec3| at.translation.y + p.y - ground(at.translation.x + p.x, at.translation.z + p.z);
        if self.rim.iter().all(|p| over(from_middle(*p)) < NO_GAP_M) {
            return None;
        }
        let Heap { corner, across, ref heights } = self.heap;
        let along = heights.len() / across.max(1);
        let height = |i: usize, j: usize| heights[j.min(along - 1) * across + i.min(across - 1)];
        let points = (0..along).flat_map(|j| (0..across).map(move |i| (i, j)));
        let positions: Vec<Vec3> = points
            .clone()
            .map(|(i, j)| from_middle(Vec3::new(corner.x + i as f32 * CELL_M, height(i, j), corner.y + j as f32 * CELL_M)))
            .collect();
        let normals: Vec<[f32; 3]> = points
            .map(|(i, j)| {
                let fall = |a: f32, b: f32| (a - b) / (2.0 * CELL_M);
                let x = fall(height(i.saturating_sub(1), j), height(i + 1, j));
                let z = fall(height(i, j.saturating_sub(1)), height(i, j + 1));
                (at.rotation * Vec3::new(x, 1.0, z).normalize()).into()
            })
            .collect();
        let shows: Vec<bool> = positions.iter().map(|p| over(*p) > 0.0).collect();
        let mut indices: Vec<u32> = Vec::new();
        for j in 0..along - 1 {
            for i in 0..across - 1 {
                let a = j * across + i;
                let quad = [a, a + 1, a + across, a + across + 1];
                if quad.iter().any(|&v| shows[v]) {
                    let [a, b, c, d] = quad.map(|v| v as u32);
                    indices.extend([a, c, b, c, d, b]);
                }
            }
        }
        if indices.is_empty() {
            return None;
        }
        let count = positions.len();
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; count]);
        // All of it is the ground's, nothing the structure's (`seated.rs`).
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0f32; 2]; count]);
        mesh.insert_indices(Indices::U32(indices));
        Some(mesh)
    }
}

impl Heap {
    /// The earth under a model that touches the ground in the cells `touches`, each with the
    /// height the earth has there; `top` is its height wherever the model encloses it.
    fn under(touches: &HashMap<[i32; 2], f32>, top: f32) -> Self {
        let Some(&first) = touches.keys().next() else { return Self::default() };
        let (lo, hi) = touches
            .keys()
            .fold((first, first), |(lo, hi), c| ([0, 1].map(|k| lo[k].min(c[k])), [0, 1].map(|k| hi[k].max(c[k]))));
        let reach = (BANK_REACH_M / CELL_M).ceil() as i32;
        let lo = lo.map(|v| v - reach);
        let [across, along] = [0, 1].map(|k| hi[k] + reach - lo[k] + 1);
        let at = |[x, z]: [i32; 2]| (z * across + x) as usize;
        let inside = |[x, z]: [i32; 2]| (0..across).contains(&x) && (0..along).contains(&z);
        let mut carries: Vec<Option<f32>> = vec![Some(top); (across * along) as usize];
        for (cell, height) in touches {
            carries[at([cell[0] - lo[0], cell[1] - lo[1]])] = Some(*height);
        }
        // Everything one gets to from outside without crossing its outline is open ground.
        let mut next = vec![[0, 0]];
        while let Some(cell) = next.pop() {
            if inside(cell) && carries[at(cell)].is_some() && !touches.contains_key(&[cell[0] + lo[0], cell[1] + lo[1]]) {
                carries[at(cell)] = None;
                next.extend([[1, 0], [-1, 0], [0, 1], [0, -1]].map(|[dx, dz]| [cell[0] + dx, cell[1] + dz]));
            }
        }
        // There it falls away from all that it carries, rounded off at the edge. Right beside
        // that it is as high: nothing hangs between two points of the grid.
        let fall = |cells: f32| {
            let (out, round) = ((cells - 1.5).max(0.0) * CELL_M, 0.2);
            BANK_SLOPE * if out < round { out * out / (2.0 * round) } else { out - round * 0.5 }
        };
        let falls: Vec<([i32; 2], f32)> = (-reach..=reach)
            .flat_map(|dz| (-reach..=reach).map(move |dx| [dx, dz]))
            .map(|step| (step, fall((step[0] as f32).hypot(step[1] as f32))))
            .collect();
        let height = |[x, z]: [i32; 2]| {
            let beside = |step: [i32; 2]| step[0].abs().max(step[1].abs()) <= 1;
            let from = |(step, fall): &([i32; 2], f32)| {
                let cell = [x + step[0], z + step[1]];
                Some(if inside(cell) { carries[at(cell)]? } else { return None } - fall)
            };
            let open = carries[at([x, z])].is_none();
            falls.iter().filter(|(step, _)| open || beside(*step)).filter_map(from).fold(top - fall(reach as f32), f32::max)
        };
        let heights = (0..along).flat_map(|z| (0..across).map(move |x| [x, z])).map(height).collect();
        let corner = Vec2::new(lo[0] as f32 + 0.5, lo[1] as f32 + 0.5) * CELL_M;
        Self { corner, across: across as usize, heights }
    }
}

/// At most [`POINTS`] of `cells`, spread over all of them, in an order that does not change.
fn thinned(mut cells: Vec<([i32; 2], Vec3)>) -> Vec<Vec3> {
    cells.sort_unstable_by_key(|(cell, _)| *cell);
    let every = cells.len().div_ceil(POINTS).max(1);
    cells.iter().step_by(every).map(|(_, p)| *p).collect()
}

/// How steeply the plane that comes nearest to `points` (a place and the height there) rises
/// toward +X and +Z.
fn slope_of(points: &[(Vec3, f32)]) -> Vec2 {
    let n = points.len().max(1) as f32;
    let middle = points.iter().map(|(p, h)| Vec3::new(p.x, *h, p.z)).sum::<Vec3>() / n;
    let (mut xx, mut xz, mut zz, mut xh, mut zh) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (p, h) in points {
        let (x, z, h) = (p.x - middle.x, p.z - middle.z, h - middle.y);
        (xx, xz, zz) = (xx + x * x, xz + x * z, zz + z * z);
        (xh, zh) = (xh + x * h, zh + z * h);
    }
    // A fence is a line: across it there is no telling, and it does not lean that way.
    let stiff = n * 0.02;
    let m = Mat3::from_cols(Vec3::new(xx + stiff, xz, 0.0), Vec3::new(xz, zz + stiff, 0.0), Vec3::Z);
    if m.determinant().abs() < 1e-6 {
        return Vec2::ZERO;
    }
    (m.inverse() * Vec3::new(xh, zh, 0.0)).truncate()
}

/// How far `art` may lean (radians). Sandbags lie as the ground does; a house or a tent
/// stands upright to the eye.
pub(crate) fn may_lean(art: UnitArtKind) -> f32 {
    use UnitArtKind as K;
    let house = matches!(
        art,
        K::SovietHq
            | K::SovietBuilding1
            | K::SovietBuilding2
            | K::SovietMotorPool
            | K::SovietTankDepot
            | K::GermanHq
            | K::GermanBuilding1
            | K::GermanBuilding2
            | K::GermanMotorPool
            | K::GermanTankDepot
            | K::UsfBuilding1
            | K::UsfBuilding2
            | K::UsfBuilding3
            | K::UsfTankDepot
            | K::OkwHq
            | K::OkwBuilding1
            | K::OkwBuilding2
            | K::OkwTankDepot
            | K::BritishHq
            | K::BritishBuilding1
            | K::BritishBuilding2
            | K::BritishTankDepot
            | K::BritishForwardAssembly
    );
    let degrees: f32 = if house { 4.0 } else { 8.0 };
    degrees.to_radians()
}

/// Where a structure drawn as `art` sits that would stand at `flat` on level ground, its
/// model at `offset` in that frame.
pub(crate) fn on_ground(
    world: &SimWorld,
    lib: &UnitRenderLibrary,
    art: UnitArtKind,
    flat: Transform,
    offset: Vec3,
) -> Transform {
    let ground = |x: f32, z: f32| world.height_at(x, z);
    if let Some(sole) = lib.soles.get(&art) {
        return sole.seat(flat, offset, may_lean(art), ground);
    }
    let Vec3 { x, z, .. } = flat.translation;
    Transform { translation: Vec3::new(x, ground(x, z), z), ..flat }
}

/// How a drawn structure leans, for those whose heading is set anew every frame.
#[derive(Component)]
pub(crate) struct Lean(pub Quat);

/// The earth banked up under a drawn structure.
#[derive(Component)]
pub(crate) struct Bank(Entity);

/// Everything that is drawn standing on the ground and did not a frame ago.
type New = Or<(Added<Dressed>, Added<BasePerimeterVisual>)>;

/// Banks up earth under every new structure that needs it, and takes it away with it.
#[allow(clippy::too_many_arguments)]
fn bank_up(
    mut commands: Commands,
    sim: Option<Res<SimResource>>,
    lib: Option<Res<UnitRenderLibrary>>,
    new: Query<(Entity, &GlobalTransform, Option<&Dressed>, Option<&BasePerimeterVisual>), New>,
    banks: Query<(Entity, &Bank)>,
    standing: Query<(), Or<(With<Dressed>, With<BasePerimeterVisual>)>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut earth: Local<Option<Handle<StandardMaterial>>>,
) {
    for (bank, of) in &banks {
        if !standing.contains(of.0) {
            commands.entity(bank).despawn_recursive();
        }
    }
    let (Some(sim), Some(lib)) = (sim, lib) else { return };
    for (structure, place, dressed, perimeter) in &new {
        // A mine is no structure, and nothing gives it away.
        let of_structure = dressed.filter(|d| lib.looks.contains_key(&d.art)).map(|d| (d.art, d.offset));
        let Some((art, offset)) = of_structure.or(perimeter.map(|p| (p.art, Vec3::ZERO))) else { continue };
        let Some(sole) = lib.soles.get(&art) else { continue };
        let place = place.compute_transform();
        // One that is still rising has its whole ground from the start.
        let at = Transform { scale: Vec3::new(place.scale.x, 1.0, place.scale.z), ..place };
        let Some(mesh) = sole.bank(at, offset, |x, z| sim.world.height_at(x, z)) else { continue };
        // On a map without ground layers it is plain earth.
        let earth = earth.get_or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(0.30, 0.25, 0.18),
                perceptual_roughness: 1.0,
                reflectance: 0.2,
                ..default()
            })
        });
        let at = Transform::from_translation(at.translation);
        commands.spawn((
            Bank(structure),
            Skirt::of(earth.clone()),
            Mesh3d(meshes.add(mesh)),
            at,
            GlobalTransform::from(at),
            Visibility::Visible,
        ));
    }
}

#[cfg(test)]
mod tests {
    use bevy::render::mesh::VertexAttributeValues;
    use poz2_art::MeshPartKind;

    use super::*;

    /// Another map: every structure goes, and every skirt is dressed anew in the same frame.
    /// A bank that went with its structure was dressed all the same, and the client crashed.
    #[test]
    fn a_bank_that_goes_is_not_dressed_any_more() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin, FootingPlugin))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_asset::<crate::seated::SeatedMaterial>();
        crate::seated::hang_skirts(&mut app);
        let world = app.world_mut();
        let earth = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let structure = world.spawn(BasePerimeterVisual { building_id: 1, art: UnitArtKind::SovietHq }).id();
        let bank = world.spawn((Bank(structure), Skirt::of(earth.clone()), Transform::IDENTITY)).id();
        app.update();
        assert!(app.world().get::<MeshMaterial3d<StandardMaterial>>(bank).is_some(), "it is dressed");
        let world = app.world_mut();
        world.despawn(structure);
        world.entity_mut(bank).insert(Skirt::of(earth));
        app.update();
        assert!(app.world().get_entity(bank).is_err(), "it goes with its structure");
    }

    /// A floor of `size` metres, `floor` over the ground, in walls that go down to `foot`.
    fn hut(size: Vec2, floor: f32, foot: f32) -> Vec<RgmSubmesh> {
        let (x, z) = (size.x * 0.5, size.y * 0.5);
        let corners = [[-x, -z], [x, -z], [x, z], [-x, z]];
        let mut positions: Vec<[f32; 3]> = corners.iter().map(|[x, z]| [*x, floor, *z]).collect();
        let mut indices = vec![0, 2, 1, 0, 3, 2];
        for i in 0..4 {
            let ([ax, az], [bx, bz]) = (corners[i], corners[(i + 1) % 4]);
            let first = positions.len() as u32;
            positions.extend([[ax, foot, az], [bx, foot, bz], [bx, 2.5, bz], [ax, 2.5, az]]);
            indices.extend([0, 1, 2, 0, 2, 3].map(|v| first + v));
        }
        let points = positions.len();
        vec![RgmSubmesh {
            name: "hut".into(),
            group_name: "hut".into(),
            material_name: "hut".into(),
            part_kind: MeshPartKind::Body,
            pivot: [0.0; 3],
            positions,
            normals: vec![[0.0, 1.0, 0.0]; points],
            uvs: vec![[0.0; 2]; points],
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices,
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        }]
    }

    fn sole(subs: &[RgmSubmesh]) -> Sole {
        Sole::of(subs, 0.0, 0.15).expect("it meets the ground")
    }

    /// The highest gap under the rim of a structure on `ground`, and the most earth on its floor.
    fn shows(sole: &Sole, at: Transform, ground: impl Fn(f32, f32) -> f32) -> (f32, f32) {
        let over = |p: &Vec3| {
            let p = at.transform_point(*p);
            p.y - ground(p.x, p.z)
        };
        (sole.rim.iter().map(over).fold(0.0, f32::max), sole.floor.iter().map(|p| -over(p)).fold(0.0, f32::max))
    }

    #[test]
    fn m85_on_level_ground_a_structure_stands_upright_with_its_floor_clear() {
        let turned = Transform::from_xyz(30.0, 0.0, -12.0).with_rotation(Quat::from_rotation_y(0.8));
        for floor in [-0.04, 0.0, 0.01, 0.04, 0.2] {
            let sole = sole(&hut(Vec2::new(8.0, 6.0), floor, -1.0));
            let at = sole.seat(turned, Vec3::ZERO, 4.0f32.to_radians(), |_, _| 3.0);
            assert!(at.rotation.angle_between(turned.rotation) < 1e-3, "it does not lean");
            let clear = at.translation.y + floor - 3.0;
            assert!((CLEAR_M - 0.011..=CLEAR_M.max(floor) + 0.011).contains(&clear), "a floor at {floor} lies {clear} over the ground");
        }
        // Nothing lifts a structure that has no floor.
        let mut walls = hut(Vec2::new(8.0, 6.0), 0.3, -0.1);
        walls[0].indices.drain(..6);
        let at = sole(&walls).seat(turned, Vec3::ZERO, 0.0, |_, _| 3.0);
        assert!((at.translation.y - 3.0).abs() < 0.011, "stands at {}", at.translation.y);
    }

    #[test]
    fn m85_a_structure_leans_with_its_ground_as_far_as_it_may() {
        let sole = sole(&hut(Vec2::new(8.0, 6.0), 0.05, -0.1));
        for degrees in [1.0f32, 3.0, 9.0] {
            for heading in [0.0f32, 1.1, 4.0] {
                let rise = Vec2::from_angle(heading) * degrees.to_radians().tan();
                let ground = |x: f32, z: f32| 2.0 + rise.x * x + rise.y * z;
                let flat = Transform::from_xyz(5.0, 0.0, 9.0).with_rotation(Quat::from_rotation_y(2.0));
                let at = sole.seat(flat, Vec3::ZERO, 4.0f32.to_radians(), ground);
                let up = at.rotation * Vec3::Y;
                let normal = Vec3::new(-rise.x, 1.0, -rise.y).normalize();
                let (lean, off) = (up.angle_between(Vec3::Y).to_degrees(), up.angle_between(normal).to_degrees());
                assert!((lean - degrees.min(4.0)).abs() < 0.1, "leans {lean} on a slope of {degrees}");
                assert!((off - (degrees - 4.0).max(0.0)).abs() < 0.1, "the wrong way, by {off}");
                // Its door still looks the way it did.
                let (door, was) = (at.rotation * Vec3::Z, flat.rotation * Vec3::Z);
                assert!(door.xz().normalize().distance(was.xz()) < 0.02, "{door} for {was}");
                if degrees <= 4.0 {
                    let (gap, earth) = shows(&sole, at, ground);
                    assert!(gap < 0.03 && earth <= 0.0, "a gap of {gap}, earth of {earth}");
                }
            }
        }
    }

    #[test]
    fn m85_a_fence_does_not_lean_across_itself() {
        let sole = sole(&hut(Vec2::new(6.0, 0.3), 0.3, -0.1));
        let lean = |slope: Vec2| {
            let at = sole.seat(Transform::IDENTITY, Vec3::ZERO, 12.0f32.to_radians(), |x, z| slope.x * x + slope.y * z);
            let up = at.rotation * Vec3::Y;
            Vec2::new(-up.x / up.y, -up.z / up.y)
        };
        let along = lean(Vec2::new(0.15, 0.0));
        assert!((along - Vec2::new(0.15, 0.0)).length() < 0.005, "it goes up the hill: {along}");
        let across = lean(Vec2::new(0.0, 0.15));
        assert!(across.length() < 0.11, "it stands on the hill: {across}");
    }

    #[test]
    fn m85_a_structure_finds_the_height_that_shows_the_least() {
        // A tent over a hump: at the height of its middle its walls would hang.
        let sole = sole(&hut(Vec2::new(8.0, 6.0), 0.05, -0.1));
        let hump = |x: f32, z: f32| 0.35 * (-(x * x + z * z) / 6.0).exp();
        let at = sole.seat(Transform::IDENTITY, Vec3::ZERO, 4.0f32.to_radians(), hump);
        let upright = Transform::from_xyz(0.0, hump(0.0, 0.0), 0.0);
        let (gap, _) = shows(&sole, at, hump);
        assert!(gap < shows(&sole, upright, hump).0 - 0.1, "a gap of {gap}");
        // Over a hollow it would sink in up to its floor.
        let hollow = |x: f32, z: f32| -hump(x, z);
        let at = sole.seat(Transform::IDENTITY, Vec3::ZERO, 4.0f32.to_radians(), hollow);
        let upright = Transform::from_xyz(0.0, hollow(0.0, 0.0), 0.0);
        let (gap, earth) = shows(&sole, at, hollow);
        assert!(earth < 0.02 && shows(&sole, upright, hollow).1 > 0.2, "{earth} of earth");
        assert!(gap < 0.1, "a gap of {gap}");
    }

    /// The height of the surface `mesh` over (x, z), its origin at `at`.
    fn surface(mesh: &Mesh, at: Vec3, x: f32, z: f32) -> Option<f32> {
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
        let q = Vec2::new(x - at.x, z - at.z);
        let over = indices.as_chunks::<3>().0.iter().filter_map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(points[i]));
            let (ab, ac, aq) = (b.xz() - a.xz(), c.xz() - a.xz(), q - a.xz());
            let d = ab.perp_dot(ac);
            let (u, v) = (aq.perp_dot(ac) / d, ab.perp_dot(aq) / d);
            (u >= -1e-4 && v >= -1e-4 && u + v <= 1.0001).then_some(at.y + a.y + (b.y - a.y) * u + (c.y - a.y) * v)
        });
        over.reduce(f32::max)
    }

    #[test]
    fn m85_earth_is_banked_up_where_the_ground_drops_away() {
        let sole = sole(&hut(Vec2::new(8.0, 6.0), 0.05, -0.1));
        let flat = Transform::from_xyz(20.0, 0.0, 7.0).with_rotation(Quat::from_rotation_y(0.4));
        let lean = 4.0f32.to_radians();
        let seat = |ground: &dyn Fn(f32, f32) -> f32| {
            let at = sole.seat(flat, Vec3::ZERO, lean, ground);
            (at, sole.bank(at, Vec3::ZERO, ground))
        };
        assert!(seat(&|_, _| 4.0).1.is_none(), "level ground needs none");
        assert!(seat(&|x, z| 0.04 * x - 0.03 * z).1.is_none(), "nor does a slope it leans with");

        // The edge of a terrace runs under one end of it.
        let terrace = |x: f32, z: f32| 4.0 - 0.6 * ((flat.rotation.inverse() * Vec3::new(x - 20.0, 0.0, z - 7.0)).x - 2.0).clamp(0.0, 1.0);
        let (at, bank) = seat(&terrace);
        let bank = bank.expect("its end hangs in the air");
        let (gap, _) = shows(&sole, at, terrace);
        assert!(gap > 0.3, "by {gap}");
        let earth = |x: f32, z: f32| surface(&bank, at.translation, x, z).map_or(terrace(x, z), |y| y.max(terrace(x, z)));
        let (gap, on_floor) = shows(&sole, at, earth);
        assert!(gap < 0.05 && on_floor <= 0.0, "a gap of {gap}, earth of {on_floor} on the floor");
        // It comes down to the ground close to the wall and does not go up it.
        for (out, most) in [(0.0, 0.12), (0.3, 0.0), (0.9, -0.55)] {
            for along in [-2.5, 0.0, 2.5] {
                let p = at.transform_point(Vec3::new(4.0 + out, 0.0, along));
                let up = earth(p.x, p.z) - at.translation.y;
                assert!(up < most + 0.05, "{out} m out from the wall the earth lies at {up}");
            }
        }
        let far = at.transform_point(Vec3::new(4.0 + BANK_REACH_M, 0.0, 0.0));
        assert_eq!(earth(far.x, far.z), terrace(far.x, far.z), "the bank has come down");
        // It is lit by its own shape and shows nothing but the ground.
        let normals = bank.attribute(Mesh::ATTRIBUTE_NORMAL).and_then(|n| n.as_float3()).unwrap();
        assert!(normals.iter().all(|n| n[1] > 0.5 && (Vec3::from(*n).length() - 1.0).abs() < 1e-3));
        let Some(VertexAttributeValues::Float32x2(shares)) = bank.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!() };
        assert!(shares.iter().all(|s| s[0] == 0.0));
    }

    /// From straight above, a bank of earth cannot be told from the ground it lies on.
    #[test]
    fn m85_a_bank_has_the_colours_of_the_ground() {
        const PX: u32 = 512;
        const VIEW_M: f32 = 16.0;
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mount");
        let Some((mut stage, map)) = crate::seated::tests::real_ground(&vfs, "langres", PX, PX, |_| {}) else { return };
        let (x, z) = map.starting_positions()[0];
        stage.look(Transform::from_xyz(x, 200.0, z).looking_at(Vec3::new(x, 0.0, z), Vec3::NEG_Z), VIEW_M, VIEW_M);
        // It is lit by its own slope: light from everywhere leaves the colours alone.
        let world = stage.app.world_mut();
        let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world);
        world.despawn(sun);
        world.resource_mut::<AmbientLight>().brightness = 5_000.0;
        let bare = stage.shoot();

        // Half a metre too high for the ground there, with nothing standing on it.
        let ground = |x: f32, z: f32| map.heightfield.sample_world(x, z);
        let sole = sole(&hut(Vec2::new(8.0, 6.0), 0.05, -0.1));
        let at = Transform::from_xyz(x, ground(x, z) + 0.5, z).with_rotation(Quat::from_rotation_y(0.7));
        let bank = sole.bank(at, Vec3::ZERO, ground).expect("it hangs in the air");
        let world = stage.app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(bank.clone());
        let pink = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from(Color::srgb(1.0, 0.0, 1.0)));
        world.spawn((Skirt::of(pink), Mesh3d(mesh), Transform::from_translation(at.translation), Visibility::Visible));
        let banked = stage.shoot();
        let mut off: Vec<i32> = Vec::new();
        for (px, py) in (4..PX - 4).step_by(6).flat_map(|y| (4..PX - 4).step_by(6).map(move |x| (x, y))) {
            let [wx, wz] = [(px, x), (py, z)].map(|(p, c)| c + ((p as f32 + 0.5) / PX as f32 - 0.5) * VIEW_M);
            if surface(&bank, at.translation, wx, wz).is_some_and(|y| y > ground(wx, wz) + 0.03) {
                off.push((0..3).map(|c| (bare.at(px, py)[c] - banked.at(px, py)[c]).abs()).max().unwrap());
            }
        }
        off.sort_unstable();
        assert!(off.len() > 1000, "{} points of the bank show", off.len());
        let (middle, most) = (off[off.len() / 2], off[off.len() * 9 / 10]);
        println!("a bank is {middle} and {most} of 255 off");
        assert!(middle <= 4 && most <= 10, "it is {middle} and {most} of 255 off the ground's colour");
    }

    /// What a ring of sandbags encloses is not open ground: no earth falls away into it.
    #[test]
    fn m85_earth_fills_what_a_wall_encloses() {
        let ring = |gap: bool| -> HashMap<[i32; 2], f32> {
            let cells = (-8..=8).flat_map(|x| (-8..=8).map(move |z| [x, z]));
            cells
                .filter(|[x, z]: &[i32; 2]| x.abs().max(z.abs()) == 8 && !(gap && *z == 8 && x.abs() < 3))
                .map(|c| (c, -0.05))
                .collect()
        };
        let middle = |heap: &Heap| {
            let i = ((0.125 - heap.corner) / CELL_M).round().as_uvec2();
            heap.heights[i.y as usize * heap.across + i.x as usize]
        };
        assert_eq!(middle(&Heap::under(&ring(false), -0.03)), -0.03);
        assert!(middle(&Heap::under(&ring(true), -0.03)) < -1.0, "through a gate it lies open");
    }

    #[test]
    fn m85_a_scaled_structure_sits_as_the_whole_one() {
        let sole = sole(&hut(Vec2::new(8.0, 6.0), 0.05, -0.1));
        let slope = |x: f32, z: f32| 0.05 * x - 0.02 * z;
        let small = Transform::from_scale(Vec3::new(0.7, 1.0, 0.7));
        let at = sole.seat(small, Vec3::new(0.5, 0.0, 0.0), 4.0f32.to_radians(), slope);
        assert_eq!(at.scale, small.scale);
        let mut moved = sole.clone();
        for p in moved.rim.iter_mut().chain(&mut moved.floor) {
            p.x += 0.5;
        }
        let (gap, earth) = shows(&moved, at, slope);
        assert!(gap < 0.03 && earth <= 0.0, "a gap of {gap}, earth of {earth}");
    }
}
