//! Milestone 85: structures are built the way retail builds them.
//!
//! What was being built used to be drawn finished but flat, and grew to its height with the
//! work. Retail's models hold the whole building site: the number `build` of a structure's
//! animator goes from 0 to 1, and at each of up to ten stages a clip of a few seconds carries in
//! what comes next. Sandbags are laid row by row, and poles lift the marquee of a British
//! Platoon Post corner by corner.
//!
//! [`read`] finds the stages of a structure by asking its animator, [`Draft::upload`] puts its
//! parts on the graphics card with the bones they hang on, and [`go_on`] moves those of every
//! structure that is being built.

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::transform::TransformSystems;
use poz2_art::{RgaChannel, RgmBone, RgmModel, RgmSubmesh, RgoAnimator, RgoDefaultStrips, RgoRest, normalize_clip_name};
use poz2_vfs::Vfs;

use crate::anim::SkeletonJoint;
use crate::scouted::Known;
use crate::structure_looks::{self, Look, StandsFor, StructurePart};
use crate::units::{UnitArtKind, UnitRenderLibrary, add_tangents};
use crate::{SimPoseInterpolation, SimResource, seated};

pub(crate) struct ConstructionPlugin;

impl Plugin for ConstructionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            go_on.after(structure_looks::keep_up).before(TransformSystems::Propagate),
        );
    }
}

/// How finely the stages are told apart. Retail sets them at hundredths and their halves.
const STEPS: u16 = 200;
/// The graphics card takes no more joints for one mesh.
const MOST_JOINTS: usize = 256;

/// A clip that moves a bone during a stage.
struct Move {
    channel: RgaChannel,
    /// How long the clip takes (s).
    secs: f32,
    /// Where in it the bone comes to rest, 0 to 1; where it starts from, if the work itself
    /// moves it.
    at: f32,
    /// How far the clip goes on with all of the work, if the work itself moves it.
    by_work: Option<f32>,
}

impl Move {
    /// Where in the clip the bone is, `clock` seconds into the stage, when `since` of all the
    /// work and `share` of the stage's have been done in it. A clip runs at its own pace, but
    /// never ends later than its stage.
    fn along(&self, clock: f32, since: f32, share: f32) -> f32 {
        match self.by_work {
            Some(rate) => (self.at + rate * since).clamp(0.0, 1.0),
            None => self.at * (clock / self.secs).max(share).min(1.0),
        }
    }
}

/// One of the stages of the work.
struct Stage {
    /// How much of the work is done when it begins, 0 to 1.
    from: f32,
    /// What moves each bone of the model.
    moves: Vec<Option<Move>>,
}

impl Stage {
    /// Seconds until everything in it has come to rest.
    fn secs(&self) -> f32 {
        let moves = self.moves.iter().flatten();
        moves.map(|m| if m.by_work.is_some() { f32::INFINITY } else { m.secs }).fold(0.0, f32::max)
    }
}

/// How the work goes: the stages, and what they do to the bones of the model.
struct Course {
    bones: Vec<RgmBone>,
    stages: Vec<Stage>,
}

impl Course {
    /// The stage in which `done` of the work is done.
    fn stage_at(&self, done: f32) -> usize {
        self.stages.iter().rposition(|s| s.from <= done).unwrap_or(0)
    }

    /// How much of its own work `stage` is through when `done` of all is done.
    fn share(&self, stage: usize, done: f32) -> f32 {
        let from = self.stages[stage].from;
        let to = self.stages.get(stage + 1).map_or(1.0, |next| next.from);
        ((done - from) / (to - from).max(1e-3)).clamp(0.0, 1.0)
    }

    /// Where each bone is in the model, `clock` seconds into `stage`, when `done` of the work
    /// is done.
    fn pose(&self, stage: usize, clock: f32, done: f32) -> Vec<Mat4> {
        let its = &self.stages[stage];
        let (since, share) = ((done - its.from).max(0.0), self.share(stage, done));
        structure_looks::posed(&self.bones, |i| {
            its.moves[i].as_ref().map(|m| m.channel.sample(m.along(clock, since, share)))
        })
    }
}

/// A submesh whose points hang on bones of the model.
struct Hung {
    /// Its joint indices point into `palette`.
    sub: RgmSubmesh,
    /// The bones, with what takes a point into the frame of each. What hangs on none stays
    /// where it is.
    palette: Vec<(Option<usize>, Mat4)>,
    /// The stages that draw it: bit `i` for the i-th.
    stages: u32,
}

impl Hung {
    fn new(mut sub: RgmSubmesh, stages: u32, bones: &HashMap<String, usize>) -> Self {
        let mut palette: Vec<(Option<usize>, Mat4)> = std::mem::take(&mut sub.bone_palette)
            .iter()
            .map(|b| match bones.get(&b.name.to_ascii_lowercase()) {
                Some(&bone) if !b.name.eq_ignore_ascii_case("identity") => {
                    (Some(bone), Mat4::from_cols_array_2d(&b.inv_bind_cols))
                }
                _ => (None, Mat4::IDENTITY),
            })
            .collect();
        let none = palette.len() as u16;
        palette.push((None, Mat4::IDENTITY));
        let pivot = std::mem::take(&mut sub.pivot);
        for p in &mut sub.positions {
            *p = [0, 1, 2].map(|k| p[k] + pivot[k]);
        }
        let points = sub.positions.len();
        sub.joint_indices.resize(points, [none; 4]);
        sub.joint_weights.resize(points, [1.0, 0.0, 0.0, 0.0]);
        for (joints, weights) in sub.joint_indices.iter_mut().zip(&mut sub.joint_weights) {
            let all: f32 = weights.iter().sum();
            *joints = joints.map(|j| j.min(none));
            *weights = if all > 1e-5 { weights.map(|w| w / all) } else { [1.0, 0.0, 0.0, 0.0] };
        }
        Self { sub, palette, stages }
    }

    /// Takes `other` in if both are drawn alike and hang on few enough bones.
    fn takes(&self, other: &Self) -> bool {
        self.stages == other.stages
            && self.sub.material_name.eq_ignore_ascii_case(&other.sub.material_name)
            && self.sub.own_share.is_empty() == other.sub.own_share.is_empty()
            && self.sub.uvs1.is_empty() == other.sub.uvs1.is_empty()
            && self.palette.len() + other.palette.len() <= MOST_JOINTS
    }

    fn take(&mut self, mut other: Self) {
        let now: Vec<u16> = other
            .palette
            .iter()
            .map(|bone| {
                let i = self.palette.iter().position(|b| b == bone).unwrap_or_else(|| {
                    self.palette.push(*bone);
                    self.palette.len() - 1
                });
                i as u16
            })
            .collect();
        for joints in &mut other.sub.joint_indices {
            *joints = joints.map(|j| now[j as usize]);
        }
        structure_looks::append(&mut self.sub, other.sub);
    }
}

/// How a structure is built, as read from retail's files.
pub(crate) struct Draft {
    course: Course,
    parts: Vec<Hung>,
}

/// A stage as the animator shows it.
struct Found {
    from: f32,
    plays: Vec<RgoRest>,
    /// How much further each clip stands with all of the work.
    rates: Option<Vec<f32>>,
    strips: RgoDefaultStrips,
}

impl Found {
    /// Whether it still goes on when `done` of the work shows these clips and `strips`.
    fn goes_on(&mut self, done: f32, plays: &[RgoRest], strips: &RgoDefaultStrips) -> bool {
        if self.strips != *strips {
            return false;
        }
        // Between two stages there may be a hair's breadth in which nothing plays.
        if plays.is_empty() {
            return true;
        }
        if !self.plays.iter().map(|p| &p.clip).eq(plays.iter().map(|p| &p.clip)) {
            return false;
        }
        let since = done - self.from;
        let both = || self.plays.iter().zip(plays);
        let rates = self.rates.get_or_insert_with(|| both().map(|(was, now)| (now.at - was.at) / since).collect());
        both().zip(rates).all(|((was, now), rate)| (was.at + *rate * since - now.at).abs() < 1e-3)
    }
}

/// How retail builds the structure `kind`, whose files begin with `stem`. `None` for one that
/// looks the same from the first stroke of the work to the last.
pub(crate) fn read(vfs: &Vfs, kind: UnitArtKind, stem: &str, model: &[u8], animator: &RgoAnimator) -> Option<Draft> {
    // Nobody builds a headquarters.
    if matches!(kind, UnitArtKind::SovietHq) {
        return None;
    }
    let mut animator = animator.clone();
    structure_looks::put(&mut animator, kind, Look::default());
    if crate::structure_flak::has_flak(kind) {
        // The crew pulls the tarpaulin off its gun in the last stage.
        animator.set("_hide_main_tarp", "visible");
    }
    let mut at = |done: f32| {
        let known = animator.set_number("build", done);
        known.then(|| Some((animator.plays(), animator.strips()?)))?
    };
    let mut found: Vec<Found> = Vec::new();
    for step in 1..STEPS {
        let done = f32::from(step) / f32::from(STEPS);
        let (plays, strips) = at(done)?;
        if !found.last_mut().is_some_and(|stage| stage.goes_on(done, &plays, &strips)) {
            found.push(Found { from: done, plays, rates: None, strips });
        }
    }
    let (plays, strips) = at(1.0)?;
    let shows = found.len() > 1 || found.iter().any(|f| f.plays != plays || f.strips != strips);
    if !shows || found.len() > 32 {
        return None;
    }

    let strips: Vec<RgoDefaultStrips> = found.iter().map(|f| f.strips.clone()).collect();
    let (mut model, masks) = RgmModel::parse_looks(model, &strips).ok()?;
    let plays: Vec<Vec<RgoRest>> = found.iter().map(|f| f.plays.clone()).collect();
    let clips = structure_looks::clips(vfs, &format!("{stem}.rga"), &plays);
    let names: Vec<String> = model.bones.iter().map(|b| b.name.to_ascii_lowercase()).collect();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        by_name.entry(name.clone()).or_insert(i);
    }

    let mut parts: Vec<Hung> = Vec::new();
    for (sub, stages) in std::mem::take(&mut model.submeshes).into_iter().zip(masks) {
        let part = Hung::new(sub, stages, &by_name);
        match parts.iter_mut().find(|whole| whole.takes(&part)) {
            Some(whole) => whole.take(part),
            None => parts.push(part),
        }
    }

    let stages = found.iter().enumerate().map(|(i, stage)| {
        // The first begins with the work.
        let from = if i == 0 { 0.0 } else { stage.from };
        let moves = names.iter().map(|name| {
            stage.plays.iter().enumerate().find_map(|(k, play)| {
                let clip = clips.get(&normalize_clip_name(&play.clip))?;
                let channel = still(clip.channels.get(name)?);
                let rate = stage.rates.as_ref().map_or(0.0, |r| r[k]);
                let by_work = (rate.abs() > 1e-4).then_some(rate);
                Some(Move { channel, secs: clip.duration.max(0.01), at: play.at - rate * (stage.from - from), by_work })
            })
        });
        Stage { from, moves: moves.collect() }
    });
    Some(Draft { course: Course { stages: stages.collect(), bones: model.bones }, parts })
}

/// `channel` with a single key if it holds its bone still.
fn still(channel: &RgaChannel) -> RgaChannel {
    let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    let holds = channel.rotations.iter().all(|r| near(r, &channel.rotations[0]))
        && channel.translations.iter().flatten().all(|t| near(t, &channel.translations.as_ref().unwrap()[0]));
    if !holds || channel.rotations.is_empty() {
        return channel.clone();
    }
    RgaChannel {
        times: channel.times[..1.min(channel.times.len())].to_vec(),
        rotations: channel.rotations[..1].to_vec(),
        translations: channel.translations.as_ref().map(|t| t[..1.min(t.len())].to_vec()),
    }
}

/// A part of a building site on the graphics card.
struct Piece {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    binds: Handle<SkinnedMeshInverseBindposes>,
    /// What its points hang on: a place in [`Plan::joints`], or none for what stays put.
    hangs_on: Vec<Option<usize>>,
    /// The stages that draw it: bit `i` for the i-th.
    stages: u32,
}

/// How a structure is built, ready to be shown.
pub(crate) struct Plan {
    course: Course,
    /// The bones something hangs on.
    joints: Vec<usize>,
    pieces: Vec<Piece>,
    /// How much higher than the model has it the structure is drawn (m).
    lift: f32,
}

impl Draft {
    /// Puts the parts on the graphics card. `dress` knows the material of each by its name,
    /// and whether that one is normal-mapped.
    pub fn upload(
        self,
        lift: f32,
        meshes: &mut Assets<Mesh>,
        binds: &mut Assets<SkinnedMeshInverseBindposes>,
        skirts: &mut HashMap<AssetId<Mesh>, Handle<Mesh>>,
        dress: impl Fn(&str) -> (Handle<StandardMaterial>, bool),
    ) -> Plan {
        let used: BTreeSet<usize> = self.parts.iter().flat_map(|p| p.palette.iter().filter_map(|b| b.0)).collect();
        let joints: Vec<usize> = used.into_iter().collect();
        let mut pieces = Vec::with_capacity(self.parts.len());
        for Hung { mut sub, palette, stages } in self.parts {
            let (material, normal_mapped) = dress(&sub.material_name);
            let mut on_bones = |mut mesh: Mesh, joints: Vec<[u16; 4]>, weights: Vec<[f32; 4]>| {
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joints));
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
                if normal_mapped {
                    add_tangents(&mut mesh);
                }
                meshes.add(crate::on_first_use::mesh(mesh))
            };
            let skirt = seated::take_skirt(&mut sub).map(|mut skirt| {
                let hung = (std::mem::take(&mut skirt.joint_indices), std::mem::take(&mut skirt.joint_weights));
                on_bones(seated::skirt_mesh(skirt), hung.0, hung.1)
            });
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, sub.positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, sub.normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sub.uvs);
            mesh.insert_indices(Indices::U32(sub.indices));
            let mesh = on_bones(mesh, sub.joint_indices, sub.joint_weights);
            if let Some(skirt) = skirt {
                skirts.insert(mesh.id(), skirt);
            }
            let hangs_on = palette.iter().map(|(bone, _)| bone.and_then(|b| joints.binary_search(&b).ok())).collect();
            let to_bones: Vec<Mat4> = palette.iter().map(|(_, bind)| *bind).collect();
            pieces.push(Piece { mesh, material, binds: binds.add(SkinnedMeshInverseBindposes::from(to_bones)), hangs_on, stages });
        }
        Plan { course: self.course, joints, pieces, lift }
    }
}

impl Plan {
    /// Starts work under `root` on what `stands_for` something in the simulation, the model's
    /// origin at `offset`.
    pub fn begin(&self, commands: &mut Commands, root: Entity, stands_for: StandsFor, art: UnitArtKind, offset: Vec3) {
        let at = Transform::from_translation(offset + Vec3::Y * self.lift);
        let site = commands.spawn((StructurePart, at, Visibility::Inherited)).id();
        let joints: Vec<Entity> =
            self.joints.iter().map(|_| commands.spawn((Transform::default(), SkeletonJoint)).id()).collect();
        commands.entity(site).add_children(&joints);
        let mut pieces = Vec::with_capacity(self.pieces.len());
        for piece in &self.pieces {
            let hangs_on = piece.hangs_on.iter().map(|on| on.map_or(site, |i| joints[i])).collect();
            let entity = commands
                .spawn((
                    Mesh3d(piece.mesh.clone()),
                    MeshMaterial3d(piece.material.clone()),
                    SkinnedMesh { inverse_bindposes: piece.binds.clone(), joints: hangs_on },
                    // Its points are far from where the mesh by itself has them.
                    NoFrustumCulling,
                    OfASite,
                ))
                .id();
            pieces.push((entity, piece.stages));
        }
        let entities: Vec<Entity> = pieces.iter().map(|p| p.0).collect();
        commands.entity(site).add_children(&entities).insert(Site {
            stands_for,
            art,
            joints,
            pieces,
            stage: None,
            clock: 0.0,
            tick: 0,
            done: [0.0; 2],
        });
        commands.entity(root).add_child(site);
    }
}

/// The work on a structure, a child of what draws that.
#[derive(Component)]
pub(crate) struct Site {
    stands_for: StandsFor,
    art: UnitArtKind,
    /// One for each of [`Plan::joints`].
    joints: Vec<Entity>,
    /// What is drawn, and at which stages.
    pieces: Vec<(Entity, u32)>,
    stage: Option<usize>,
    /// Seconds since the stage began.
    clock: f32,
    /// How much was done before the last tick of the match and after it.
    tick: u64,
    done: [f32; 2],
}

/// A part of a building site.
#[derive(Component)]
struct OfASite;

/// Goes on with the work on everything that is being built, in the match's own time.
fn go_on(
    time: Res<Time>,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    lib: Option<Res<UnitRenderLibrary>>,
    mut sites: Query<&mut Site>,
    mut joints: Query<&mut Transform, With<SkeletonJoint>>,
    mut pieces: Query<&mut Visibility, With<OfASite>>,
) {
    let Some(lib) = lib else { return };
    let secs = time.delta_secs().min(0.1) * interp.as_ref().and_then(|i| i.pace).unwrap_or(1.0);
    let between = interp.map_or(1.0, |i| i.alpha);
    for mut site in &mut sites {
        let site = &mut *site;
        let (Some(plan), Some(now)) = (lib.plan(site.art), site.stands_for.done(Known::of(&sim))) else { continue };
        if site.stage.is_none() || site.tick != sim.world.tick {
            let next = site.stage.is_some() && sim.world.tick == site.tick + 1;
            site.done = [if next { site.done[1] } else { now }, now];
            site.tick = sim.world.tick;
        }
        let done = site.done[0].lerp(site.done[1], between);

        let course = &plan.course;
        let stage = course.stage_at(done);
        let rests_after = course.stages[stage].secs();
        if site.stage != Some(stage) {
            // What comes to sight halfway through a stage has gone through half of it.
            let gone = if site.stage.is_none() { course.share(stage, done) } else { 0.0 };
            site.clock = if gone > 0.0 { rests_after.min(60.0) * gone } else { 0.0 };
            site.stage = Some(stage);
            for (piece, stages) in &site.pieces {
                if let Ok(mut shown) = pieces.get_mut(*piece) {
                    let shows = stages >> stage & 1 == 1;
                    shown.set_if_neq(if shows { Visibility::Inherited } else { Visibility::Hidden });
                }
            }
        } else if site.clock > rests_after {
            continue;
        } else {
            site.clock += secs;
        }
        let pose = course.pose(stage, site.clock, done);
        for (joint, bone) in site.joints.iter().zip(&plan.joints) {
            if let Ok(mut at) = joints.get_mut(*joint) {
                *at = Transform::from_matrix(pose[*bone]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::time::TimeUpdateStrategy;
    use poz2_sim::{ArmyStatsDb, BaseModuleState, BunkerUpgrade, Faction, FieldDefense, FieldDefenseKind, MatchSetup, SimWorld};

    use super::*;
    use crate::base_layout_tests::{client_with, raise, show};
    use crate::test_pictures::{Picture, Stage as Scene};
    use crate::structure_looks::{Dressed, Fit, Looks, Rises, Wear};
    use crate::units::PreloadedUnitArt;
    use crate::{FogPov, m21_render_clarity_tests};

    const KIT: Look = Look { wear: Wear::Whole, fit: Fit::Unbuilt };
    /// The command posts that the British put up in their base.
    const POSTS: [UnitArtKind; 2] = [UnitArtKind::BritishBuilding1, UnitArtKind::BritishBuilding2];

    fn retail() -> Option<Vfs> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        Some(Vfs::mount(&dir, "english").expect("mount"))
    }

    /// Every structure that is built in stages.
    fn all(vfs: &Vfs) -> Vec<(UnitArtKind, RgmModel, Looks, Draft)> {
        PreloadedUnitArt::retail_targets()
            .into_iter()
            .filter_map(|(kind, path)| {
                let (model, mut looks) = structure_looks::read(vfs, kind, path, &vfs.read(path).ok()?)?;
                let plan = looks.plan.take()?;
                Some((kind, model, looks, plan))
            })
            .collect()
    }

    type Triangle = [Vec3; 3];

    impl Draft {
        /// Everything drawn over the ground, `clock` seconds into `stage`.
        fn seen(&self, stage: usize, clock: f32, done: f32) -> Vec<Triangle> {
            let pose = self.course.pose(stage, clock, done);
            let mut out = Vec::new();
            for part in self.parts.iter().filter(|p| p.stages >> stage & 1 == 1) {
                let skin: Vec<Mat4> =
                    part.palette.iter().map(|(bone, bind)| bone.map_or(Mat4::IDENTITY, |b| pose[b]) * *bind).collect();
                let at = |&i: &u32| {
                    let i = i as usize;
                    let (joints, weights) = (part.sub.joint_indices[i], part.sub.joint_weights[i]);
                    let on = (0..4).fold(Mat4::ZERO, |on, k| on + skin[joints[k] as usize] * weights[k]);
                    on.transform_point3(Vec3::from(part.sub.positions[i]))
                };
                out.extend(part.sub.indices.as_chunks::<3>().0.iter().map(|t| [at(&t[0]), at(&t[1]), at(&t[2])]));
            }
            out.retain(over_ground);
            out
        }
    }

    fn over_ground(t: &Triangle) -> bool {
        t.iter().any(|p| p.y > 0.05)
    }

    /// What `look` draws over the ground.
    fn look_of(model: &RgmModel, looks: &Looks, look: Look) -> Vec<Triangle> {
        let i = looks.looks.iter().position(|l| *l == look).expect("it has the look");
        let gun = looks.flak.iter().flat_map(|flak| flak.turns.iter().chain(&flak.rises));
        let all = model.submeshes.iter().zip(&looks.stock).chain(looks.others.iter().chain(gun).map(|(s, m)| (s, m)));
        all.filter(|(_, mask)| **mask >> i & 1 == 1)
            .flat_map(|(sub, _)| {
                sub.indices.as_chunks::<3>().0.iter().map(|t| t.map(|v| Vec3::from(sub.positions[v as usize])))
            })
            .filter(over_ground)
            .collect()
    }

    /// How many of `these` are not among `those`, to a centimetre.
    fn missing(these: &[Triangle], those: &[Triangle]) -> usize {
        let cell = |t: &Triangle| ((t[0] + t[1] + t[2]) * 100.0 / 3.0).round().as_ivec3();
        let there: std::collections::HashSet<IVec3> = those.iter().map(cell).collect();
        let near = |c: IVec3| (-1..=1).any(|x| (-1..=1).any(|y| (-1..=1).any(|z| there.contains(&(c + IVec3::new(x, y, z))))));
        these.iter().filter(|t| !near(cell(t))).count()
    }

    /// Retail shows 31 kinds of structure being built, and each of them ends as what stands
    /// there afterwards.
    #[test]
    fn m85_structures_are_built_in_retails_own_stages() {
        use UnitArtKind as K;
        let Some(vfs) = retail() else { return };
        let all = all(&vfs);
        let kinds: Vec<K> = all.iter().map(|(kind, ..)| *kind).collect();
        assert_eq!(kinds.len(), 31, "{kinds:?}");
        // Nobody builds a headquarters, and what the US Forces have in their base stands there
        // from the start.
        let never = [
            K::SovietHq, K::GermanHq, K::OkwHq, K::BritishHq, K::UsfBuilding1, K::UsfBuilding2, K::UsfBuilding3,
            K::UsfTankDepot, K::UsfWeaponRack, K::BritishWeaponRackBren, K::BritishWeaponRackPiat,
        ];
        assert!(never.iter().all(|kind| !kinds.contains(kind)), "{kinds:?}");
        for (kind, model, looks, plan) in &all {
            let stages = &plan.course.stages;
            let from: Vec<f32> = stages.iter().map(|s| s.from).collect();
            assert!(from[0] == 0.0 && from.is_sorted_by(|a, b| a < b) && from[from.len() - 1] < 1.0, "{kind:?}: {from:?}");
            // Barbed wire is unrolled and a tank trap put together stroke by stroke.
            let by_work = stages.iter().flat_map(|s| s.moves.iter().flatten()).any(|m| m.by_work.is_some());
            assert_eq!(by_work, matches!(kind, K::BarbedWire | K::OkwReinforcedWire | K::TankTrap), "{kind:?}");

            let whole = look_of(model, looks, Look::default());
            let end = plan.seen(stages.len() - 1, 1e3, 1.0);
            let (elsewhere, lacks) = (missing(&end, &whole), missing(&whole, &end));
            // What a kind lacks until it is done, in hundredths. The pits get their mortars then.
            let late = match kind {
                K::MortarPit => 47,
                K::BritishMortarPit => 17,
                // Its wall panels only drop into place once the work is done (`pannels_drop`).
                K::GermanConcreteBunker => 24,
                _ => 6,
            };
            assert!(
                elsewhere * 20 < whole.len() && lacks * 100 < whole.len() * late,
                "{kind:?}: of {} triangles {elsewhere} end elsewhere and {lacks} are missing", whole.len(),
            );
            // The work never starts with what stands there in the end.
            let start = plan.seen(0, 0.0, 0.0);
            let done = whole.len() - missing(&whole, &start);
            assert!(done * 100 < whole.len() * 85, "{kind:?}: {done} of {} are there from the start", whole.len());
        }
    }

    /// The two command posts of the British are put up from the very kit that lies in the
    /// yard, and from one stage to the next nothing jumps.
    #[test]
    fn m85_a_post_is_put_up_from_its_kit_without_a_jump() {
        let Some(vfs) = retail() else { return };
        let all = all(&vfs);
        for post in POSTS {
            let (_, model, looks, plan) = all.iter().find(|(kind, ..)| *kind == post).expect("it is built");
            let same = |a: &[Triangle], b: &[Triangle], what: &str| {
                let off = (missing(a, b), missing(b, a));
                assert_eq!(off, (0, 0), "{post:?}, {what}: {} and {} triangles", a.len(), b.len());
            };
            let (kit, whole) = (look_of(model, looks, KIT), look_of(model, looks, Look::default()));
            assert!(kit.len() > 9_000, "{post:?}: a kit of {} triangles", kit.len());
            // It lies about: most of it is no higher than a man's knee, and the post is not.
            let low = |t: &[Triangle]| t.iter().filter(|t| t.iter().all(|p| p.y < 0.6)).count() * 100 / t.len();
            println!("{post:?}: {}% of the kit and {}% of the post are under 0.6 m", low(&kit), low(&whole));
            assert!(low(&kit) > low(&whole) + 15, "{post:?}: {}% and {}% are low", low(&kit), low(&whole));

            same(&plan.seen(0, 0.0, 0.0), &kit, "the start");
            let stages = &plan.course.stages;
            for (i, next) in stages.iter().enumerate().skip(1) {
                let what = format!("stage {i}");
                same(&plan.seen(i - 1, 1e3, next.from), &plan.seen(i, 0.0, next.from), &what);
                // However fast the work goes, a stage has come to its end when the next begins.
                same(&plan.seen(i - 1, 0.0, next.from), &plan.seen(i - 1, 1e3, next.from), &what);
            }
        }
    }

    const FRAMES_A_TICK: u32 = 8;

    /// The client with the bases of a US and a British player on level ground, nothing bought
    /// yet, that draws eight frames to every tick of the match.
    fn yard(vfs: &Vfs, kinds: &[UnitArtKind]) -> App {
        let mut app = client_with(vfs, kinds);
        let frame = std::time::Duration::from_secs_f32(poz2_sim::SIM_DT / FRAMES_A_TICK as f32);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(frame));
        app.insert_resource(SimPoseInterpolation { alpha: 1.0, pace: Some(1.0), ..default() });
        let setup = MatchSetup { seed: 7, players: vec![(0, Faction::UsForces), (1, Faction::British)] };
        show(&mut app, SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup));
        app
    }

    /// A tick of the match in which `change` happens, and the frames until the next.
    fn tick(app: &mut App, change: impl FnOnce(&mut SimWorld), mut each: impl FnMut(&mut App)) {
        let sim = &mut app.world_mut().resource_mut::<SimResource>().world;
        sim.tick += 1;
        change(sim);
        for frame in 1..=FRAMES_A_TICK {
            app.world_mut().resource_mut::<SimPoseInterpolation>().alpha = frame as f32 / FRAMES_A_TICK as f32;
            app.update();
            each(app);
        }
    }

    /// How each structure `art` is drawn: its look, its place, how many meshes of its own it
    /// has and the building sites on it.
    fn drawn(app: &mut App, art: UnitArtKind) -> Vec<(Look, GlobalTransform, usize, Vec<Entity>)> {
        let world = app.world_mut();
        let mut roots = world.query::<(&Dressed, &GlobalTransform, Option<&Children>)>();
        let roots: Vec<_> = roots
            .iter(world)
            .filter(|(d, ..)| d.art == art)
            .map(|(d, at, children)| (d.look, *at, children.map(|c| c.to_vec()).unwrap_or_default()))
            .collect();
        let has = |e: &&Entity, site: bool| if site { world.get::<Site>(**e).is_some() } else { world.get::<Mesh3d>(**e).is_some() };
        roots
            .into_iter()
            .map(|(look, at, children)| {
                let sites = children.iter().filter(|e| has(e, true)).copied().collect();
                (look, at, children.iter().filter(|e| has(e, false)).count(), sites)
            })
            .collect()
    }

    /// The stage that a building site shows, checked against what it draws and where its
    /// joints are, and the seconds since it began.
    #[track_caller]
    fn checked(app: &App, site: Entity, done: f32) -> (usize, f32) {
        let world = app.world();
        let its = world.get::<Site>(site).unwrap();
        let plan = world.resource::<UnitRenderLibrary>().plan(its.art).unwrap();
        let stage = its.stage.expect("it has begun");
        assert_eq!(stage, plan.course.stage_at(done), "{:?} at {done}", its.art);
        assert_eq!(its.pieces.len(), plan.pieces.len());
        for (piece, stages) in &its.pieces {
            let shown = *world.get::<Visibility>(*piece).unwrap() != Visibility::Hidden;
            assert_eq!(shown, stages >> stage & 1 == 1, "a part of {:?} in stage {stage}", its.art);
        }
        let clock = its.clock.min(plan.course.stages[stage].secs());
        let pose = plan.course.pose(stage, clock, done);
        for (joint, bone) in its.joints.iter().zip(&plan.joints) {
            let at = world.get::<Transform>(*joint).unwrap().to_matrix();
            let off = (at.w_axis - pose[*bone].w_axis).length();
            assert!(off < 0.02, "{:?} at {done}: bone {bone} is {off} m from its place", its.art);
        }
        (stage, its.clock)
    }

    /// The kit of a British command post lies in its yard until the research for it starts.
    /// The post is put up from there in the match's own time, and stands as every other when
    /// it is done.
    #[test]
    fn m85_a_post_is_put_up_where_its_kit_lay() {
        // As the research of the sim goes, a little faster.
        const TICKS: u16 = 160;
        let Some(vfs) = retail() else { return };
        let mut app = yard(&vfs, &POSTS);
        let mut lay = Vec::new();
        for post in POSTS {
            let [(look, at, meshes, sites)] = &drawn(&mut app, post)[..] else { panic!("one {post:?}") };
            assert!(*look == KIT && *meshes > 0 && sites.is_empty(), "{post:?}: {look:?}, {meshes} meshes");
            lay.push(*at);
        }

        let research = |done: f32| {
            move |sim: &mut SimWorld| {
                for m in sim.base_modules.iter_mut().filter(|m| m.kind.building().is_some() && m.owner == 1) {
                    (m.state, m.progress) = (BaseModuleState::Constructing, done);
                }
            }
        };
        let share = |step: u16| f32::from(step) / f32::from(TICKS);
        let mut stages = [const { BTreeSet::new() }; 2];
        for step in 1..TICKS {
            let mut frame = 0;
            tick(&mut app, research(share(step)), |app| {
                frame += 1;
                let between = frame as f32 / FRAMES_A_TICK as f32;
                // What is new is shown as it is at the end of its first tick.
                let done = if step == 1 { share(1) } else { share(step - 1).lerp(share(step), between) };
                for (i, post) in POSTS.into_iter().enumerate() {
                    let [(look, at, meshes, sites)] = &drawn(app, post)[..] else { panic!("one {post:?}") };
                    assert!(look.fit == Fit::Rising && *meshes == 0 && sites.len() == 1, "{post:?}: {look:?}, {meshes} meshes");
                    assert!(at.to_matrix().abs_diff_eq(lay[i].to_matrix(), 1e-4), "{post:?}: it stays, and nothing stretches it");
                    stages[i].insert(checked(app, sites[0], done).0);
                }
            });
        }
        assert_eq!(stages.map(|s| s.len()), [6, 6], "every stage was seen");

        // While the match is paused the work stands still, and goes on afterwards.
        let site = |app: &mut App| drawn(app, POSTS[1])[0].3[0];
        let clock = |app: &mut App| {
            let site = site(app);
            app.world().get::<Site>(site).unwrap().clock
        };
        tick(&mut app, research(0.1), |_| {});
        let running = clock(&mut app);
        app.world_mut().resource_mut::<SimPoseInterpolation>().pace = Some(0.0);
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(clock(&mut app), running, "it goes on in the pause");
        app.world_mut().resource_mut::<SimPoseInterpolation>().pace = Some(1.0);
        app.update();
        assert!(clock(&mut app) > running, "it does not go on after the pause");

        tick(&mut app, raise, |_| {});
        for (i, post) in POSTS.into_iter().enumerate() {
            let [(look, at, meshes, sites)] = &drawn(&mut app, post)[..] else { panic!("one {post:?}") };
            assert!(*look == Look::default() && *meshes > 0 && sites.is_empty(), "{post:?}: {look:?}, {meshes} meshes");
            assert!(at.to_matrix().abs_diff_eq(lay[i].to_matrix(), 1e-3), "{post:?} stands where its kit lay");
        }
        let world = app.world_mut();
        assert_eq!(world.query::<&Site>().iter(world).count(), 0);
        assert_eq!(world.query::<&OfASite>().iter(world).count(), 0, "nothing of the work is left behind");
    }

    /// The gun of an emplacement comes when its pit is dug, and a wall that is being laid is
    /// as high as retail has it.
    #[test]
    fn m85_a_gun_comes_into_a_finished_pit() {
        use UnitArtKind as K;
        let Some(vfs) = retail() else { return };
        let mut app = yard(&vfs, &[K::BritishPitSmall, K::BritishBofors, K::BritishPitLarge, K::BritishSeventeenPounder]);
        let build = |progress: f32| {
            move |sim: &mut SimWorld| {
                sim.field_defenses.clear();
                for (id, kind, x) in [(901, FieldDefenseKind::Bofors, -14.0), (902, FieldDefenseKind::SeventeenPounder, 14.0)] {
                    sim.field_defenses.push(FieldDefense {
                        id,
                        owner: 1,
                        team: 1,
                        faction: Faction::British,
                        kind,
                        x,
                        z: 0.0,
                        yaw: 0.7,
                        hp: 500.0,
                        max_hp: 500.0,
                        build_progress: progress,
                        build_time_secs: 30.0,
                        fire_cd: 0.0,
                        destroyed: false,
                        bunker_upgrade: BunkerUpgrade::None,
                        point_index: None,
                        squares_built: 0,
                        squares_target: 0,
                        square_mines: Vec::new(),
                    });
                }
            }
        };
        let (pits, guns) = ([K::BritishPitSmall, K::BritishPitLarge], [K::BritishBofors, K::BritishSeventeenPounder]);
        for progress in [0.02, 0.3, 0.62, 0.99] {
            tick(&mut app, build(progress), |_| {});
            for (pit, gun) in pits.into_iter().zip(guns) {
                let [(look, at, meshes, sites)] = &drawn(&mut app, pit)[..] else { panic!("one {pit:?}") };
                assert!(look.fit == Fit::Rising && *meshes == 0 && sites.len() == 1, "{pit:?} at {progress}: {look:?}");
                assert!(at.compute_transform().scale.abs_diff_eq(Vec3::ONE, 0.02), "{pit:?} is stretched");
                let [(_, _, meshes, sites)] = &drawn(&mut app, gun)[..] else { panic!("one {gun:?}") };
                assert!(*meshes == 0 && sites.is_empty(), "{gun:?} at {progress}");
            }
        }
        tick(&mut app, build(1.0), |_| {});
        for art in pits.into_iter().chain(guns) {
            let [(look, _, meshes, sites)] = &drawn(&mut app, art)[..] else { panic!("one {art:?}") };
            assert!(look.fit == Fit::Stock && *meshes > 0 && sites.is_empty(), "{art:?}: {look:?}, {meshes} meshes");
        }
        let world = app.world_mut();
        let last = world.query::<&Dressed>().iter(world).filter(|d| d.rises == Rises::Last).count();
        assert_eq!(last, 2, "the two guns");
    }

    /// Drawn by the graphics card, the work on a post starts with the picture of its kit and
    /// ends with that of the finished post.
    #[test]
    fn m85_a_building_site_looks_like_its_kit_and_then_like_the_post() {
        const PX: u32 = 512;
        const VIEW_M: f32 = 28.0;
        let Some(vfs) = retail() else { return };
        let Some((mut scene, map)) = seated::tests::real_ground(&vfs, "langres", PX, PX, |app| {
            app.add_plugins(ConstructionPlugin);
        }) else {
            return;
        };
        let (lib, _) = seated::tests::upload(scene.app.world_mut(), &vfs, &POSTS);
        let setup = MatchSetup { seed: 7, players: vec![(0, Faction::UsForces), (1, Faction::British)] };
        let sim = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup);
        let module = |art: UnitArtKind| {
            let its = |m: &&poz2_sim::BaseModule| {
                m.kind.building().is_some_and(|b| UnitArtKind::for_faction_building(m.kind.faction().code(), b) == art)
            };
            sim.base_modules.iter().find(its).expect("a post in the base").id
        };
        let modules = POSTS.map(module);
        let world = scene.app.world_mut();
        world.resource_mut::<seated::SkirtMeshes>().0.extend(lib.skirts.clone());
        world.insert_resource(lib);
        world.insert_resource(m21_render_clarity_tests::sim_with(sim, FogPov::ObserverAll));
        // The match stands still: the pictures show one moment of it.
        world.insert_resource(SimPoseInterpolation { alpha: 1.0, pace: Some(0.0), ..default() });
        let [x, z] = <[f32; 2]>::from(map.starting_positions()[0]);
        let y = map.heightfield.sample_world(x, z);
        scene.look(Transform::from_xyz(x + 60.0, y + 70.0, z + 50.0).looking_at(Vec3::new(x, y, z), Vec3::Y), VIEW_M, VIEW_M);

        let bare = scene.shoot();
        // How many points of two pictures differ.
        let differ = |a: &Picture, b: &Picture| {
            let points = (0..PX).flat_map(|y| (0..PX).map(move |x| (x, y)));
            points.filter(|&(x, y)| (0..3).any(|c| (a.at(x, y)[c] - b.at(x, y)[c]).abs() > 16)).count()
        };
        let still = |scene: &mut Scene, art: UnitArtKind, look: Look| {
            let world = scene.app.world_mut();
            let parts: Vec<_> = world.resource::<UnitRenderLibrary>().parts_in(art, look).into_iter().cloned().collect();
            let root = seated::tests::stand(world, &parts, &map, [x, z], 0.6);
            let seen = scene.shoot();
            scene.app.world_mut().entity_mut(root).despawn();
            seen
        };
        let site = |scene: &mut Scene, art: UnitArtKind, module: u32, done: f32| {
            let world = scene.app.world_mut();
            let its = &mut world.resource_mut::<SimResource>().world;
            its.base_modules.iter_mut().find(|m| m.id == module).unwrap().progress = done;
            let root = seated::tests::stand(world, &[], &map, [x, z], 0.6);
            world.resource_scope(|world, lib: Mut<UnitRenderLibrary>| {
                let plan = lib.plan(art).expect("retail shows how it is built");
                plan.begin(&mut world.commands(), root, StandsFor::Module(module), art, Vec3::ZERO);
            });
            world.flush();
            let seen = scene.shoot();
            scene.app.world_mut().entity_mut(root).despawn();
            seen
        };
        for (art, module) in POSTS.into_iter().zip(modules) {
            let (kit, post) = (still(&mut scene, art, KIT), still(&mut scene, art, Look::default()));
            let (start, half, end) =
                (site(&mut scene, art, module, 0.0), site(&mut scene, art, module, 0.5), site(&mut scene, art, module, 1.0));
            let (kit_px, post_px) = (differ(&kit, &bare), differ(&post, &bare));
            let (at_first, at_last) = (differ(&start, &kit), differ(&end, &post));
            println!(
                "{art:?}: the kit covers {kit_px} points, the work starts {at_first} off it; the post {post_px}, the work ends {at_last} off it; halfway {} off the kit and {} off the post",
                differ(&half, &kit), differ(&half, &post),
            );
            assert!(kit_px > 8_000 && post_px > 8_000, "{art:?}: {kit_px} and {post_px} points");
            assert!(at_first * 100 < kit_px, "{art:?}: the work starts {at_first} of {kit_px} points off its kit");
            assert!(at_last * 20 < post_px, "{art:?}: the work ends {at_last} of {post_px} points off the post");
            for (what, other) in [("the kit", &kit), ("the post", &post)] {
                let off = differ(&half, other);
                assert!(off * 10 > kit_px, "{art:?}: halfway it is {off} points off {what}");
            }
        }
    }

    /// What is known of how each structure is built.
    #[test]
    #[ignore = "printer"]
    fn m85_print_plans() {
        let Some(vfs) = retail() else { return };
        for (kind, model, looks, plan) in all(&vfs) {
            let whole = look_of(&model, &looks, Look::default());
            let last = plan.course.stages.len() - 1;
            let end = plan.seen(last, 1e3, 1.0);
            let keys: usize = plan
                .course
                .stages
                .iter()
                .flat_map(|s| s.moves.iter().flatten())
                .map(|m| m.channel.times.len())
                .sum();
            let points: usize = plan.parts.iter().map(|p| p.sub.positions.len()).sum();
            println!(
                "{kind:?}: {} bones, {} parts, {points} points, {} KB of clips; finished {} triangles, the last stage {}, {} of them elsewhere, {} missing",
                plan.course.bones.len(),
                plan.parts.len(),
                keys * 32 / 1024,
                whole.len(),
                end.len(),
                missing(&end, &whole),
                missing(&whole, &end),
            );
            for (i, stage) in plan.course.stages.iter().enumerate() {
                let to = plan.course.stages.get(i + 1).map_or(1.0, |s| s.from);
                let (first, end) = (plan.seen(i, 0.0, stage.from), plan.seen(i, 1e3, to));
                println!(
                    "  from {:.3}: {:5.1} s, {:3} bones held, {:5} triangles at first, {:5} at its end, {:5} of those elsewhere{}",
                    stage.from,
                    stage.secs(),
                    stage.moves.iter().flatten().count(),
                    first.len(),
                    end.len(),
                    missing(&end, &first),
                    if stage.moves.iter().flatten().any(|m| m.by_work.is_some()) { ", moved by the work" } else { "" }
                );
            }
        }
    }
}
