//! Milestone 85: the machine-gun nests are manned.
//!
//! In retail every nest, pit and bunker with a machine gun has a soldier at it. The gun turns
//! on a pintle which hangs on a bone of the structure's model, and the gun's own clips pose the
//! man: he keeps his feet where they are and leans with it as far as it swings. Here those
//! posts stood empty, and their fire came out of the sandbags.
//!
//! [`read`] puts a gun and the body of its gunner together on the gun's rig, [`man_posts`]
//! stands them in every structure that has one, and [`lay_guns`] turns them to what it fires
//! at. [`Muzzles`] knows where that fire leaves from.

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_4;

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::transform::TransformSystems;
use poz2_art::{MeshPartKind, RgaArchive, RgaChannel, RgaClip, RgmModel, RgmPaletteBone, normalize_clip_name};
use poz2_sim::ShotEvent;
use poz2_vfs::Vfs;

use crate::anim::{self, SkeletonJoint};
use crate::scouted::Known;
use crate::structure_looks::{self, Dressed};
use crate::units::{self, UnitArtKind, UnitRenderLibrary};
use crate::{HmgMuzzle, SimPoseInterpolation, SimResource};

pub(crate) struct GunnersPlugin;

/// The machine guns are laid and [`Muzzles`] is told anew.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GunsLaid;

impl Plugin for GunnersPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Muzzles>().add_systems(
            PostUpdate,
            (man_posts, lay_guns)
                .chain()
                .in_set(GunsLaid)
                .after(structure_looks::keep_up)
                .before(TransformSystems::Propagate),
        );
    }
}

/// The bone of a structure its machine gun hangs on, and the root of the gun's rig. There the
/// gun points along −Y, up is +Z, and the man stands at +Y.
pub(crate) const PINTLE: &str = "pintle_base_gunner";
/// What the bones of the man are called more in the gun's rig than in his own skeleton.
const HIS: &str = "pintle_gunner_";
/// What a model's palette calls the lack of a bone.
const NO_BONE: &str = "identity";

/// A machine gun on its pintle and the man at it, as retail's blueprints put them together.
struct Post {
    crew: UnitArtKind,
    structure: UnitArtKind,
    gun: &'static str,
    /// The soldier whose body he has.
    man: UnitArtKind,
}

const POSTS: [Post; 5] = [
    Post {
        crew: UnitArtKind::UsfNestGunner,
        structure: UnitArtKind::UsfMgNest,
        gun: "data/art/armies/common/vehicles/crew/pintle_aef_m2hb50cal/pintle_aef_m2hb50cal.rgm",
        man: UnitArtKind::UsfRearEchelon,
    },
    Post {
        crew: UnitArtKind::UsfPositionGunner,
        structure: UnitArtKind::FightingPosition,
        gun: "data/art/armies/common/vehicles/crew/pintle_aef_m2hb50cal/pintle_aef_m2hb50cal.rgm",
        man: UnitArtKind::UsfMgCrew,
    },
    Post {
        crew: UnitArtKind::BritishPitGunner,
        structure: UnitArtKind::BritishMgPit,
        gun: "data/art/armies/common/vehicles/crew/pintle_vickers_k_lmg/pintle_vickers_k_lmg.rgm",
        man: UnitArtKind::BritishInfantry,
    },
    Post {
        crew: UnitArtKind::GermanBunkerGunner,
        structure: UnitArtKind::GermanBunker,
        gun: "data/art/armies/common/vehicles/crew/gunner_pintle/gunner_pintle.rgm",
        man: UnitArtKind::GermanHmgCrew,
    },
    Post {
        crew: UnitArtKind::SovietNestGunner,
        structure: UnitArtKind::SovietMgNest,
        gun: "data/art/armies/common/vehicles/crew/pintle_dshk38/pintle_dshk38.rgm",
        man: UnitArtKind::SovietMgCrew,
    },
];

pub(crate) fn is_crew(kind: UnitArtKind) -> bool {
    POSTS.iter().any(|p| p.crew == kind)
}

/// Every gun with its man, and the model it is read from.
pub(crate) fn targets() -> impl Iterator<Item = (UnitArtKind, &'static str)> {
    POSTS.iter().map(|p| (p.crew, p.gun))
}

// --- The gun and the man -----------------------------------------------------------------------

/// How far the clips swing a gun to each side, up and down.
const REACH: f32 = FRAC_PI_4;
/// What the clips are called in a matrix of three rows, the gun down, level and up, and three
/// columns, to the left, ahead and to the right.
const ROWS: [&str; 3] = ["down_", "", "up_"];
const COLUMNS: [&str; 3] = ["left", "center", "right"];
/// The man at ease behind his gun: the first of these that a gun has.
const AT_EASE: [&str; 2] = ["ready/idles/calm/01", "ready/idles/calm/hub_a/01"];
/// In the last part of that clip he goes over into its beginning.
const LAPS: f32 = 0.1;

type Joint = (Quat, Vec3);

fn between(a: Joint, b: Joint, t: f32) -> Joint {
    (a.0.slerp(b.0, t), a.1.lerp(b.1, t))
}

/// A clip with its channels in the order of the rig's bones.
struct Film {
    secs: f32,
    bones: Vec<Option<RgaChannel>>,
}

impl Film {
    fn of(clip: &RgaClip, bones: &[String]) -> Self {
        Self { secs: clip.duration.max(0.05), bones: bones.iter().map(|b| clip.channels.get(b).cloned()).collect() }
    }

    /// Bone `i`, `u` of the way through; what the clip leaves out is where `still` has it.
    fn joint(&self, i: usize, u: f32, still: Joint) -> Joint {
        let Some(channel) = &self.bones[i] else { return still };
        let (turn, at) = channel.sample(u);
        (Quat::from_array(turn).normalize(), at.map_or(still.1, Vec3::from))
    }
}

/// How a gun is worked.
pub(crate) struct Drill {
    parents: Vec<Option<usize>>,
    /// Which of the bones are the man's.
    his: Vec<bool>,
    /// Laid on something, row by row ([`ROWS`], [`COLUMNS`]), and the same while it fires.
    aim: Vec<Film>,
    fire: Vec<Film>,
    at_ease: Film,
    /// Every bone with the gun straight ahead.
    ahead: Vec<Joint>,
    /// The bone the muzzle is on, and where.
    muzzle: (usize, Vec3),
}

/// What a man is doing at his gun.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bearing {
    /// How far the gun is swung to the left and up, in parts of [`REACH`].
    laid: Vec2,
    /// From 0, at ease, to 1, behind his sights.
    alert: f32,
    /// How far through the kicks of its fire the gun is.
    fires: Option<f32>,
    /// How far through the clip he is at ease in.
    eases: f32,
}

impl Drill {
    fn film(films: &[Film], row: usize, column: usize) -> &Film {
        &films[row * COLUMNS.len() + column]
    }

    /// Bone `i` in its parent.
    fn joint(&self, i: usize, b: Bearing) -> Joint {
        let still = self.ahead[i];
        let (films, u) = b.fires.map_or((&self.aim, 0.0), |u| (&self.fire, u));
        let (column, aside) = (if b.laid.x > 0.0 { 0 } else { 2 }, b.laid.x.abs().min(1.0));
        let (row, tilt) = (if b.laid.y > 0.0 { 2 } else { 0 }, b.laid.y.abs().min(1.0));
        let across = |row: usize| {
            let ahead = Self::film(films, row, 1).joint(i, u, still);
            if aside < 1.0e-4 { ahead } else { between(ahead, Self::film(films, row, column).joint(i, u, still), aside) }
        };
        let aims = || if tilt < 1.0e-4 { across(1) } else { between(across(1), across(row), tilt) };
        if b.alert >= 1.0 || !self.his[i] {
            return aims();
        }
        let mut eases = self.at_ease.joint(i, b.eases, still);
        let lap = (b.eases - (1.0 - LAPS)) / LAPS;
        if lap > 0.0 {
            eases = between(eases, self.at_ease.joint(i, 0.0, still), lap);
        }
        if b.alert <= 0.0 { eases } else { between(eases, aims(), b.alert) }
    }

    /// The muzzle in the frame of the rig's root.
    fn muzzle(&self, b: Bearing) -> Vec3 {
        let (mut bone, mut at) = (Some(self.muzzle.0), self.muzzle.1);
        while let Some(i) = bone.filter(|&i| self.parents[i].is_some()) {
            let (turn, place) = self.joint(i, b);
            at = turn * at + place;
            bone = self.parents[i];
        }
        at
    }
}

/// The gun `kind` from `bytes`, its `.rgm`, with its man at it, both on the gun's rig. `None`
/// for a gun that is not worked as the others are.
pub(crate) fn read(
    vfs: &Vfs,
    kind: UnitArtKind,
    bytes: &[u8],
    basehead: Option<&[u8]>,
) -> Option<(RgmModel, Drill)> {
    let post = POSTS.iter().find(|p| p.crew == kind)?;
    let mut rig = units::parse_deployed_rgm(post.gun, bytes).ok()?;
    let names: Vec<String> = rig.bones.iter().map(|b| b.name.to_ascii_lowercase()).collect();
    let parents: Vec<Option<usize>> = rig.bones.iter().map(|b| usize::try_from(b.parent).ok()).collect();
    if names.first()? != PINTLE || parents[1..].iter().zip(1..).any(|(p, i)| p.is_none_or(|p| p >= i)) {
        return None;
    }

    let cells = |matrix: &str| -> Vec<String> {
        ROWS.iter().flat_map(|row| COLUMNS.map(|column| format!("aim/{matrix}/{row}{column}"))).collect()
    };
    let (aim, fire) = (cells("aim_matrix"), cells("fire_matrix"));
    let wanted: Vec<&str> = aim.iter().chain(&fire).map(String::as_str).chain(AT_EASE).collect();
    let clips = RgaArchive::parse_filtered(&vfs.read(&format!("{}rga", post.gun.strip_suffix("rgm")?)).ok()?, &wanted).ok()?;
    let film = |name: &str| clips.get(&normalize_clip_name(name)).map(|clip| Film::of(clip, &names));
    let films = |cells: &[String]| cells.iter().map(|name| film(name)).collect::<Option<Vec<Film>>>();
    let (aim, fire) = (films(&aim)?, films(&fire)?);
    let ahead = Drill::film(&aim, 1, 1);
    let ahead: Vec<Joint> = (rig.bones.iter().enumerate())
        .map(|(i, b)| ahead.joint(i, 0.0, (Quat::from_array(b.local_rot).normalize(), Vec3::from(b.local_pos))))
        .collect();

    // A gun in one piece turns with the last of its own bones.
    let last = names.iter().rposition(|name| !name.starts_with(HIS))?;
    let (mut held, mut at) = (Mat4::IDENTITY, Some(last));
    while let Some(i) = at {
        let b = &rig.bones[i];
        held = Mat4::from_rotation_translation(Quat::from_array(b.local_rot).normalize(), Vec3::from(b.local_pos)) * held;
        at = parents[i];
    }
    for sub in &mut rig.submeshes {
        if sub.bone_palette.is_empty() || sub.joint_indices.len() != sub.positions.len() {
            sub.bone_palette =
                vec![RgmPaletteBone { name: names[last].clone(), inv_bind_cols: held.inverse().to_cols_array_2d() }];
            sub.joint_indices = vec![[0; 4]; sub.positions.len()];
            sub.joint_weights.clear();
        }
    }
    let guns = rig.submeshes.len();

    let mut man = RgmModel::parse(&vfs.read(units::retail_rgm_of(post.man)?).ok()?).ok()?;
    if let Some(basehead) = basehead {
        units::attach_basehead(post.man, &mut man, basehead);
    }
    for mut sub in man.submeshes {
        for bone in sub.bone_palette.iter_mut().filter(|b| !b.name.eq_ignore_ascii_case(NO_BONE)) {
            bone.name = format!("{HIS}{}", bone.name);
        }
        rig.submeshes.push(sub);
    }
    for (name, material) in man.materials {
        rig.materials.entry(name).or_insert(material);
    }
    for sub in &mut rig.submeshes {
        let pivot = Vec3::from(std::mem::take(&mut sub.pivot));
        for p in &mut sub.positions {
            *p = (Vec3::from(*p) + pivot).to_array();
        }
        sub.part_kind = MeshPartKind::Body;
        for bone in sub.bone_palette.iter_mut().filter(|b| b.name.eq_ignore_ascii_case(NO_BONE)) {
            // Every palette has it and nothing hangs on it.
            bone.name = PINTLE.into();
        }
        if sub.joint_weights.len() != sub.positions.len() {
            sub.joint_weights = vec![[1.0, 0.0, 0.0, 0.0]; sub.positions.len()];
        }
    }

    let at_ease = AT_EASE.into_iter().find_map(film)?;
    let his = names.iter().map(|name| name.starts_with(HIS)).collect();
    let mut drill = Drill { parents, his, aim, fire, at_ease, ahead, muzzle: (0, Vec3::ZERO) };
    drill.muzzle = muzzle_of(&rig, guns, &drill)?;
    Some((rig, drill))
}

/// The front of the first `guns` submeshes of `rig`, on the bone that carries it.
fn muzzle_of(rig: &RgmModel, guns: usize, drill: &Drill) -> Option<(usize, Vec3)> {
    let mut stand = vec![Mat4::IDENTITY; rig.bones.len()];
    for i in 1..stand.len() {
        let (turn, at) = drill.ahead[i];
        stand[i] = stand[drill.parents[i]?] * Mat4::from_rotation_translation(turn, at);
    }
    let bones: HashMap<String, usize> =
        rig.bones.iter().enumerate().map(|(i, b)| (b.name.to_ascii_lowercase(), i)).collect();
    let mut points: Vec<(usize, Vec3)> = Vec::new();
    for sub in &rig.submeshes[..guns] {
        let skin: Vec<Option<(usize, Mat4)>> = (sub.bone_palette.iter())
            .map(|b| {
                let i = *bones.get(&b.name.to_ascii_lowercase())?;
                Some((i, stand[i] * Mat4::from_cols_array_2d(&b.inv_bind_cols)))
            })
            .collect();
        for (p, on) in sub.positions.iter().zip(&sub.joint_indices) {
            if let Some((i, at)) = skin.get(on[0] as usize).copied().flatten() {
                points.push((i, at.transform_point3(Vec3::from(*p))));
            }
        }
    }
    let front = points.iter().map(|p| p.1.y).fold(f32::MAX, f32::min);
    points.retain(|p| p.1.y < front + 0.03);
    let (bone, _) = *points.first()?;
    let middle = points.iter().map(|p| p.1).sum::<Vec3>() / points.len() as f32;
    Some((bone, stand[bone].inverse().transform_point3(middle)))
}

// --- In the match ------------------------------------------------------------------------------

/// The fastest a man swings his gun, at a target and back again (rad/s), and how eagerly (1/s).
const SWINGS: (f32, f32) = (4.0, 16.0);
const SWINGS_BACK: (f32, f32) = (0.9, 3.0);
/// Without a shot for so long (s) he stands at ease again.
const WATCHES_SECS: f32 = 4.0;
/// How long (s) he takes to get behind his sights, and to stand up from them.
const ALERT_SECS: f32 = 0.35;
/// Half the box, about the pintle, that he and his gun never leave.
const ROOM_M: f32 = 2.0;

/// A machine gun and its gunner, a child of the structure they are in.
#[derive(Component)]
pub(crate) struct Gunner {
    crew: UnitArtKind,
    joints: Vec<Entity>,
    /// One of his parts, to know whether he is on the screen.
    part: Entity,
    /// The pintle in the structure.
    pintle: Transform,
    /// Where the simulation has the gun, and for which team it fires.
    fires_from: (f32, f32),
    team: u8,
    /// What it fired at last and how long ago (s).
    target: Option<(Vec3, f32)>,
    /// How far the gun is swung to the left and up (rad) and how fast it swings.
    laid: Vec2,
    swings: Vec2,
    clock: f32,
    shown: Option<Bearing>,
}

/// The gunner who stands in a structure.
#[derive(Component)]
struct Manned(Entity);

fn fired(from: (f32, f32), team: u8, shot: &ShotEvent) -> bool {
    !shot.is_cannon
        && shot.team == team
        && shot.weapon_stem.is_empty()
        && (shot.from.0 - from.0).hypot(shot.from.1 - from.1) < 0.1
}

/// Where a gun that a structure carries itself fires from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CannonMuzzle {
    pub pos: Vec3,
    /// The plane it fires at.
    pub plane: Option<Vec3>,
}

/// Where the guns of the structures fire from, as they are drawn.
#[derive(Resource, Default)]
pub(crate) struct Muzzles {
    nests: Vec<((f32, f32), u8, Vec3)>,
    /// Of [`crate::structure_flak`].
    pub cannons: Vec<((f32, f32), u8, CannonMuzzle)>,
}

impl Muzzles {
    /// The muzzle that `shot` left, if the gun of a structure fired it.
    pub fn of(&self, shot: &ShotEvent) -> Option<HmgMuzzle> {
        let (.., pos) = *self.nests.iter().find(|(from, team, _)| fired(*from, *team, shot))?;
        Some(HmgMuzzle { pos, yaw: (shot.to.0 - pos.x).atan2(shot.to.1 - pos.z), window: false })
    }
}

/// Every structure whose machine gun can fire has its gunner, and no other.
fn man_posts(
    mut commands: Commands,
    sim: Res<SimResource>,
    lib: Option<Res<UnitRenderLibrary>>,
    structures: Query<(Entity, &Dressed, Option<&Manned>)>,
) {
    let Some(lib) = lib else { return };
    for (root, dressed, manned) in &structures {
        let gun = dressed.machine_gun(Known::of(&sim));
        match (gun, manned) {
            (None, Some(&Manned(gunner))) => {
                commands.entity(gunner).despawn();
                commands.entity(root).remove::<Manned>();
            }
            (Some((fires_from, team)), None) => {
                let Some(post) = POSTS.iter().find(|p| p.structure == dressed.art) else { continue };
                let Some(pintle) = lib.looks.get(&dressed.art).and_then(|l| l.pintle) else { continue };
                if !lib.drills.contains_key(&post.crew) {
                    continue;
                }
                let pintle = Transform::from_translation(dressed.offset) * pintle;
                let gunner = commands.spawn((pintle, Visibility::Inherited)).id();
                let Some(rigged) = anim::stand_on_joints(&mut commands, gunner, post.crew, &lib, None) else {
                    commands.entity(gunner).despawn();
                    continue;
                };
                // The root of the rig is where the gun hangs.
                commands.entity(rigged.joints[0]).insert(Transform::IDENTITY);
                for &part in &rigged.parts {
                    let room = Aabb { center: Vec3::ZERO.into(), half_extents: Vec3::splat(ROOM_M).into() };
                    commands.entity(part).insert((room, NoAutoAabb));
                }
                commands.entity(gunner).insert(Gunner {
                    crew: post.crew,
                    part: rigged.parts[0],
                    joints: rigged.joints,
                    pintle,
                    fires_from,
                    team,
                    target: None,
                    laid: Vec2::ZERO,
                    swings: Vec2::ZERO,
                    // No two of them breathe alike.
                    clock: (fires_from.0 * 0.37 + fires_from.1 * 0.71).rem_euclid(9.0),
                    shown: None,
                });
                commands.entity(root).add_child(gunner).insert(Manned(gunner));
            }
            _ => {}
        }
    }
}

/// Turns every gun to what its structure fires at, its man with it.
#[allow(clippy::type_complexity)]
fn lay_guns(
    time: Res<Time>,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    lib: Option<Res<UnitRenderLibrary>>,
    mut gunners: Query<(&mut Gunner, &mut Transform, &ChildOf), Without<SkeletonJoint>>,
    structures: Query<(&GlobalTransform, Option<&Dressed>)>,
    seen: Query<&ViewVisibility>,
    mut joints: Query<&mut Transform, With<SkeletonJoint>>,
    mut muzzles: ResMut<Muzzles>,
    mut last_tick: Local<Option<u64>>,
) {
    muzzles.bypass_change_detection().nests.clear();
    let Some(lib) = lib else { return };
    let world = &sim.world;
    let news = last_tick.replace(world.tick) != Some(world.tick);
    // In the match's own time: a paused match stops them, a fast replay hurries them along.
    let secs = time.delta_secs().min(0.1) * interp.and_then(|i| i.pace).unwrap_or(1.0);
    for (mut gunner, mut root, structure) in &mut gunners {
        let gunner = &mut *gunner;
        let Some(drill) = lib.drills.get(&gunner.crew) else { continue };
        gunner.clock += secs;
        if let Some((_, ago)) = &mut gunner.target {
            *ago += secs;
        }
        let Ok((stands, dressed)) = structures.get(structure.parent()) else { continue };
        // What a gun does in the fog nobody sees.
        let in_sight = dressed.is_none_or(|d| !d.stands_for.is_ghost(Known::of(&sim)));
        if news && in_sight && let Some(shot) = world.last_shots.iter().find(|s| fired(gunner.fires_from, gunner.team, s)) {
            let (x, z) = shot.to;
            gunner.target = Some((Vec3::new(x, world.surface_at(x, z) + 1.0, z), 0.0));
        }
        let target = gunner.target.filter(|(_, ago)| *ago < WATCHES_SECS);

        // Where the target is from the pintle.
        let place = stands.affine() * gunner.pintle.compute_affine();
        let want = target.map_or(Vec2::ZERO, |(at, _)| {
            let to = place.inverse().transform_point3(at);
            Vec2::new(to.x.atan2(-to.y), to.z.atan2(to.xy().length()).clamp(-REACH, REACH))
        });
        let (fastest, eager) = if target.is_some() { SWINGS } else { SWINGS_BACK };
        let (left, swings) =
            crate::soldier_pose::damp((gunner.laid - want).extend(0.0), gunner.swings.extend(0.0), eager, secs);
        let step = (want + left.xy() - gunner.laid).clamp_length_max(fastest * secs);
        gunner.swings = if secs > 0.0 { swings.xy().clamp_length_max(fastest) } else { gunner.swings };
        gunner.laid += step;

        let alert = gunner.shown.map_or(0.0, |b| b.alert);
        let toward = if target.is_some() { secs / ALERT_SECS } else { -secs / ALERT_SECS };
        let fire_secs = drill.fire[4].secs;
        let bearing = Bearing {
            laid: Vec2::new(gunner.laid.x.clamp(-REACH, REACH), gunner.laid.y) / REACH,
            alert: (alert + toward).clamp(0.0, 1.0),
            fires: target.filter(|(_, ago)| *ago < fire_secs).map(|(_, ago)| ago / fire_secs),
            eases: (gunner.clock / drill.at_ease.secs).fract(),
        };
        // Further round than his clips take him he goes with the gun.
        let round = gunner.laid.x - bearing.laid.x * REACH;
        root.set_if_neq(gunner.pintle * Transform::from_rotation(Quat::from_rotation_z(round)));
        let muzzle = Quat::from_rotation_z(round) * drill.muzzle(bearing);
        muzzles.bypass_change_detection().nests.push((gunner.fires_from, gunner.team, place.transform_point3(muzzle)));

        // Nobody sees a man breathe who is not on the screen.
        let only_breathes = gunner.shown.is_some_and(|b| Bearing { eases: bearing.eases, ..b } == bearing);
        gunner.shown = Some(bearing);
        if only_breathes && !seen.get(gunner.part).is_ok_and(|part| part.get()) {
            continue;
        }
        for (i, &joint) in gunner.joints.iter().enumerate().skip(1) {
            if let Ok(mut joint) = joints.get_mut(joint) {
                let (turn, at) = drill.joint(i, bearing);
                *joint = Transform::from_translation(at).with_rotation(turn);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use poz2_sim::{ArmyStatsDb, BuildingKind, BunkerUpgrade, Faction, FieldDefense, FieldDefenseKind, MatchSetup, SimWorld};

    use super::*;
    use crate::structure_looks::Looks;

    fn retail() -> Option<Vfs> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        Some(Vfs::mount(&dir, "english").expect("mount"))
    }

    fn drilled(vfs: &Vfs, post: &Post) -> (RgmModel, Drill) {
        let basehead = vfs.read(units::BASEHEAD_RGM).ok();
        read(vfs, post.crew, &vfs.read(post.gun).unwrap(), basehead.as_deref()).expect("a gun with its man")
    }

    fn structure(vfs: &Vfs, post: &Post) -> (RgmModel, Looks) {
        let path = units::retail_rgm_of(post.structure).unwrap();
        structure_looks::read(vfs, post.structure, path, &vfs.read(path).unwrap()).unwrap()
    }

    /// Every bone of the rig in the frame of its root.
    fn stand(drill: &Drill, b: Bearing) -> Vec<Mat4> {
        let mut out = vec![Mat4::IDENTITY; drill.parents.len()];
        for i in 1..out.len() {
            let (turn, at) = drill.joint(i, b);
            out[i] = out[drill.parents[i].unwrap()] * Mat4::from_rotation_translation(turn, at);
        }
        out
    }

    /// The points of the gun and of the man, in the frame of the rig's root.
    fn points_of(rig: &RgmModel, stand: &[Mat4]) -> (Vec<Vec3>, Vec<Vec3>) {
        let bones: HashMap<String, usize> =
            rig.bones.iter().enumerate().map(|(i, b)| (b.name.to_ascii_lowercase(), i)).collect();
        let (mut gun, mut man) = (Vec::new(), Vec::new());
        for sub in &rig.submeshes {
            let skin: Vec<Mat4> = (sub.bone_palette.iter())
                .map(|b| {
                    let i = bones.get(&b.name.to_ascii_lowercase());
                    stand[*i.unwrap_or_else(|| panic!("{} is no bone", b.name))] * Mat4::from_cols_array_2d(&b.inv_bind_cols)
                })
                .collect();
            let his = sub.bone_palette.iter().any(|b| b.name.starts_with(HIS));
            let mut used = vec![false; sub.positions.len()];
            sub.indices.iter().for_each(|&i| used[i as usize] = true);
            for (i, p) in sub.positions.iter().enumerate().filter(|(i, _)| used[*i]) {
                let at = units::blended_skin_matrix(&skin, sub.joint_indices[i], sub.joint_weights.get(i));
                (if his { &mut man } else { &mut gun }).push(at.transform_point3(Vec3::from(*p)));
            }
        }
        (gun, man)
    }

    fn bounds(points: &[Vec3]) -> (Vec3, Vec3) {
        points.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    /// Every way a gun can be swung, and the man at ease.
    fn bearings() -> Vec<Bearing> {
        let mut out: Vec<Bearing> = (0..20).map(|i| Bearing { eases: i as f32 / 20.0, ..default() }).collect();
        for x in -4..=4i16 {
            for y in -4..=4i16 {
                let laid = Vec2::new(x.into(), y.into()) / 4.0;
                out.extend([None, Some(0.3), Some(0.6)].map(|fires| Bearing { laid, alert: 1.0, fires, eases: 0.0 }));
            }
        }
        out
    }

    /// A gun points where it is laid, the man keeps his hands on it and his feet on the ground.
    #[test]
    fn m85_a_gunner_goes_with_his_gun() {
        let Some(vfs) = retail() else { return };
        for post in &POSTS {
            let (rig, drill) = drilled(&vfs, post);
            let bone = |name: &str| {
                rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(&format!("{HIS}metarig_{name}"))).unwrap()
            };
            let feet = ["llegankle", "rlegankle"].map(bone);
            let hands = ["larmpalm", "rarmpalm"].map(bone);
            let ahead = Bearing { alert: 1.0, ..default() };
            let stood = stand(&drill, ahead);
            // The way the gun points when it is straight ahead, on the bone it turns with.
            let bore = stood[drill.muzzle.0].inverse().transform_vector3(Vec3::NEG_Y);
            for b in bearings() {
                let now = stand(&drill, b);
                let points = now[drill.muzzle.0].transform_vector3(bore).normalize();
                let laid = Vec2::new(points.x.atan2(-points.y), points.z.asin()) / REACH;
                assert!(laid.distance(b.laid) < 0.08, "{:?} at {b:?} points {laid}", post.crew);
                for foot in feet {
                    // With the gun far up or down he shifts his weight.
                    let gone = (now[foot].w_axis - stood[foot].w_axis).truncate().length();
                    assert!(gone < 0.11 + 0.14 * b.laid.y.abs(), "{:?} at {b:?}: a foot moves {gone:.3} m", post.crew);
                }
                let (gun, man) = points_of(&rig, &now);
                for p in gun.iter().chain(&man) {
                    assert!(p.is_finite() && p.abs().max_element() < ROOM_M, "{:?} at {b:?}: {p}", post.crew);
                }
                let front = gun.iter().map(|p| p.dot(points)).fold(f32::MIN, f32::max);
                let muzzle = drill.muzzle(b);
                assert!((muzzle.dot(points) - front).abs() < 0.04, "{:?} at {b:?}: the muzzle is not in front", post.crew);
                if b.alert > 0.0 {
                    let off = hands.map(|hand| {
                        let hand = now[hand].w_axis.truncate();
                        gun.iter().map(|p| p.distance(hand)).fold(f32::MAX, f32::min)
                    });
                    assert!(off[0].max(off[1]) < 0.12, "{:?} at {b:?}: hands {off:?}", post.crew);
                }
            }
        }
    }

    /// Nothing of a structure is in front of its gun, level and up to 45 degrees to the side.
    #[test]
    fn m85_a_nest_does_not_shoot_into_its_sandbags() {
        let Some(vfs) = retail() else { return };
        for post in &POSTS {
            let (_, drill) = drilled(&vfs, post);
            let (model, looks) = structure(&vfs, post);
            let pintle = looks.pintle.unwrap();
            assert!(pintle.transform_vector3(Vec3::Z).y > 0.99, "{:?}: the pintle stands up", post.structure);
            assert!(pintle.transform_vector3(Vec3::NEG_Y).z > 0.99, "{:?}: the gun points out", post.structure);
            for step in -9..=9i16 {
                let b = Bearing { laid: Vec2::X * f32::from(step) / 9.0, alert: 1.0, ..default() };
                let from = pintle.transform_point3(drill.muzzle(b));
                let out = pintle.transform_vector3(Quat::from_rotation_z(b.laid.x * REACH) * Vec3::NEG_Y);
                for sub in &model.submeshes {
                    for t in sub.indices.as_chunks::<3>().0 {
                        let [a, b, c] = t.map(|i| Vec3::from(sub.positions[i as usize]));
                        let hit = crosses(from, out, [a, b, c]);
                        assert!(
                            hit.is_none_or(|far| far > 4.0),
                            "{:?}: {} is {:.2} m before the muzzle at {} degrees",
                            post.structure, sub.material_name, hit.unwrap(), step * 5
                        );
                    }
                }
            }
        }
    }

    const FRAME_SECS: f32 = 1.0 / 60.0;

    /// The client with everything that stands in a base, and a match of the three armies whose
    /// bases have such guns on level ground.
    fn bases(vfs: &Vfs) -> App {
        let kinds: Vec<UnitArtKind> = POSTS.iter().flat_map(|p| [p.crew, p.structure]).collect();
        let mut app = crate::base_layout_tests::client_with(vfs, &kinds);
        let step = std::time::Duration::from_secs_f32(FRAME_SECS);
        app.add_plugins(GunnersPlugin).insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(step));
        let players = vec![(0, Faction::UsForces), (1, Faction::British), (0, Faction::UsForces), (1, Faction::Wehrmacht)];
        let setup = MatchSetup { seed: 7, players };
        let sim = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup);
        crate::base_layout_tests::show(&mut app, sim);
        app
    }

    fn sim(app: &mut App) -> &mut SimWorld {
        &mut app.world_mut().resource_mut::<SimResource>().into_inner().world
    }

    /// The complete base defences: where, which way they face and for whom.
    fn nests(app: &mut App) -> Vec<((f32, f32), f32, u8)> {
        let sim = sim(app);
        let base = sim.buildings.iter().filter(|b| b.kind == BuildingKind::BaseBunker && b.is_complete() && b.hp > 0.0);
        base.map(|b| ((b.x, b.z), b.yaw, b.team)).collect()
    }

    /// Where the gun at `from` hangs and where its muzzle is, as its joints are drawn.
    fn gun_at(app: &mut App, from: (f32, f32)) -> Option<(Vec3, Vec3)> {
        let world = app.world_mut();
        let mut all = world.query::<(&Gunner, &GlobalTransform)>();
        let (crew, joints, place) = (all.iter(world).find(|(g, _)| g.fires_from == from))
            .map(|(g, at)| (g.crew, g.joints.clone(), at.translation()))?;
        let (bone, at) = world.resource::<UnitRenderLibrary>().drills[&crew].muzzle;
        Some((place, world.get::<GlobalTransform>(joints[bone])?.transform_point(at)))
    }

    /// The bearing from `a` to `b`, in degrees off `yaw`.
    fn off(a: Vec3, b: Vec3, yaw: f32) -> f32 {
        crate::wrap_pi((b.x - a.x).atan2(b.z - a.z) - yaw).to_degrees()
    }

    fn shot(from: (f32, f32), team: u8, at: Vec2) -> ShotEvent {
        ShotEvent {
            from,
            to: (at.x, at.y),
            team,
            is_cannon: false,
            hit: true,
            penetrated: true,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            ..Default::default()
        }
    }

    /// Every machine gun of a base is manned and points out of it. It swings to what it fires
    /// at, no faster than a man can, and its fire leaves its muzzle; then it swings back.
    #[test]
    fn m85_the_guns_of_a_base_are_manned_and_swing_to_their_targets() {
        let Some(vfs) = retail() else { return };
        let mut app = bases(&vfs);
        let nests = nests(&mut app);
        assert!(nests.len() >= 8, "{} guns in four bases", nests.len());
        assert_eq!(app.world_mut().query::<&Gunner>().iter(app.world()).count(), nests.len());
        for &(from, yaw, _) in &nests {
            let (pintle, muzzle) = gun_at(&mut app, from).expect("a gunner");
            assert!(off(pintle, muzzle, yaw).abs() < 1.5, "at {from:?} the gun points {} degrees off", off(pintle, muzzle, yaw));
            assert!((0.5..1.6).contains(&(muzzle.y - sim(&mut app).height_at(muzzle.x, muzzle.z))), "{muzzle} is no height for it");
        }

        for (i, aside) in [40.0f32, -44.0, 12.0, 68.0, -30.0].into_iter().enumerate() {
            let (from, yaw, team) = nests[(i * 3) % nests.len()];
            let (s, c) = (yaw + aside.to_radians()).sin_cos();
            let target = Vec2::from(from) + Vec2::new(s, c) * 32.0;
            let shot = shot(from, team, target);
            let fire = |app: &mut App, fires: bool| {
                let sim = sim(app);
                sim.tick += 1;
                sim.last_shots = if fires { vec![shot] } else { Vec::new() };
            };
            let mut was = gun_at(&mut app, from).unwrap().1;
            let mut round = 0.0f32;
            for frame in 0..90 {
                if frame % 8 == 0 {
                    fire(&mut app, frame % 32 == 0);
                }
                app.update();
                let (pintle, muzzle) = gun_at(&mut app, from).unwrap();
                let turned = off(pintle, muzzle, yaw) - off(pintle, was, yaw);
                assert!(turned.abs() < 1.1 * (SWINGS.0 * FRAME_SECS).to_degrees() + 0.8, "{turned} degrees in a frame");
                round = off(pintle, muzzle, (target.x - pintle.x).atan2(target.y - pintle.z));
                was = muzzle;
                let told = app.world().resource::<Muzzles>().of(&shot).expect("its muzzle").pos;
                assert!(told.distance(muzzle) < 0.03, "the fire leaves {told}, the muzzle is at {muzzle}");
            }
            assert!(round.abs() < 1.5, "aimed {aside} degrees aside, it points {round} degrees off");
            let strangers = [ShotEvent { team: 1 - team, ..shot }, ShotEvent { is_cannon: true, ..shot }];
            assert!(strangers.iter().all(|s| app.world().resource::<Muzzles>().of(s).is_none()));

            fire(&mut app, false);
            for _ in 0..((WATCHES_SECS + 5.0) / FRAME_SECS) as usize {
                app.update();
            }
            let (pintle, muzzle) = gun_at(&mut app, from).unwrap();
            assert!(off(pintle, muzzle, yaw).abs() < 2.0, "it stays {} degrees aside", off(pintle, muzzle, yaw));
        }
    }

    /// A gunner lives in the match's own time: he stands still while it is paused, and in a
    /// fast replay he is as quick as its fire.
    #[test]
    fn m85_a_gunner_keeps_the_time_of_the_match() {
        let Some(vfs) = retail() else { return };
        let mut app = bases(&vfs);
        let (from, yaw, team) = nests(&mut app)[0];
        let (s, c) = (yaw + 40.0f32.to_radians()).sin_cos();
        let sim = sim(&mut app);
        sim.tick += 1;
        sim.last_shots = vec![shot(from, team, Vec2::from(from) + Vec2::new(s, c) * 32.0)];
        let mut after = |frames: usize, pace: f32| {
            app.insert_resource(SimPoseInterpolation { pace: Some(pace), ..default() });
            (0..frames).for_each(|_| app.update());
            let world = app.world_mut();
            let gunner = world.query::<&Gunner>().iter(world).find(|g| g.fires_from == from).unwrap();
            (gunner.laid.x.abs().to_degrees(), gunner.clock)
        };
        let (still, clock) = after(1, 0.0);
        assert!(still < 0.01);
        assert_eq!(after(60, 0.0), (still, clock), "the match is paused");
        assert!(after(15, 4.0).0 > 38.0, "a second of the match has passed");
    }

    /// A gunner is there as long as his gun can fire, and gone with it.
    #[test]
    fn m85_a_gunner_is_there_while_his_gun_can_fire() {
        let Some(vfs) = retail() else { return };
        let mut app = bases(&vfs);
        let after = |app: &mut App, change: &dyn Fn(&mut SimWorld)| {
            let sim = sim(app);
            sim.tick += 1;
            change(sim);
            (0..3).for_each(|_| app.update());
            app.world_mut().query::<&Gunner>().iter(app.world()).count()
        };
        let all = nests(&mut app).len();
        let base = |sim: &SimWorld| -> Vec<usize> {
            (0..sim.buildings.len()).filter(|&i| sim.buildings[i].kind == BuildingKind::BaseBunker).collect()
        };
        let health = |share: f32| {
            move |sim: &mut SimWorld| {
                for i in base(sim) {
                    sim.buildings[i].hp = sim.buildings[i].max_hp * share;
                }
            }
        };
        assert_eq!(after(&mut app, &health(0.2)), all, "he stays when it is shot up");
        assert_eq!(after(&mut app, &health(0.0)), 0, "he goes down with it");
        assert_eq!(after(&mut app, &health(1.0)), all, "he is back when it is repaired");
        assert_eq!(after(&mut app, &|sim| base(sim).into_iter().for_each(|i| sim.buildings[i].build_progress = 0.5)), 0);

        // Bunkers a squad has built have a gun once it is paid for.
        let bunker = |upgrade: BunkerUpgrade, progress: f32| {
            move |sim: &mut SimWorld| {
                sim.field_defenses.clear();
                for (id, x, faction) in [(901, -8.0, Faction::Wehrmacht), (902, 8.0, Faction::UsForces)] {
                    sim.field_defenses.push(FieldDefense {
                        id,
                        owner: 0,
                        team: 0,
                        faction,
                        kind: FieldDefenseKind::Bunker,
                        x,
                        z: 40.0,
                        yaw: 0.4,
                        hp: 300.0,
                        max_hp: 300.0,
                        build_progress: progress,
                        build_time_secs: 10.0,
                        fire_cd: 0.0,
                        destroyed: false,
                        bunker_upgrade: upgrade,
                        point_index: None,
                        squares_built: 0,
                        squares_target: 0,
                        square_mines: Vec::new(),
                    });
                }
            }
        };
        assert_eq!(after(&mut app, &bunker(BunkerUpgrade::None, 1.0)), 0);
        assert_eq!(after(&mut app, &bunker(BunkerUpgrade::Mg, 1.0)), 2);
        assert_eq!(after(&mut app, &bunker(BunkerUpgrade::Medic, 1.0)), 0);
    }

    /// How far along `ray` from `from` it goes through a triangle.
    fn crosses(from: Vec3, ray: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
        let (ab, ac) = (b - a, c - a);
        let p = ray.cross(ac);
        let det = ab.dot(p);
        if det.abs() < 1.0e-9 {
            return None;
        }
        let t = from - a;
        let u = t.dot(p) / det;
        let q = t.cross(ab);
        let v = ray.dot(q) / det;
        let far = ac.dot(q) / det;
        (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && far > 0.0).then_some(far)
    }

    /// Prints where the guns and their men come to be in their structures.
    #[test]
    #[ignore = "prints a table"]
    fn m85_print_gunners() {
        let Some(vfs) = retail() else { return };
        for post in &POSTS {
            let (rig, drill) = drilled(&vfs, post);
            let (model, looks) = structure(&vfs, post);
            let pintle = looks.pintle.unwrap();
            let triangles: usize = rig.submeshes.iter().map(|s| s.indices.len() / 3).sum();
            println!(
                "{:?}: {} parts, {triangles} triangles, pintle {:?} forward {:?} up {:?}, muzzle on {} at {:?}",
                post.crew,
                rig.submeshes.len(),
                pintle.w_axis.truncate(),
                pintle.transform_vector3(Vec3::NEG_Y),
                pintle.transform_vector3(Vec3::Z),
                rig.bones[drill.muzzle.0].name,
                drill.muzzle.1
            );
            println!("   the structure without it: {:?}", {
                let all: Vec<Vec3> = model.submeshes.iter().flat_map(|s| s.positions.iter().map(|p| Vec3::from(*p))).collect();
                bounds(&all)
            });
            for (what, b) in [
                ("at ease", Bearing::default()),
                ("ahead", Bearing { alert: 1.0, ..default() }),
                ("left", Bearing { alert: 1.0, laid: Vec2::X, ..default() }),
                ("half left", Bearing { alert: 1.0, laid: Vec2::X * 0.5, ..default() }),
                ("right", Bearing { alert: 1.0, laid: Vec2::NEG_X, ..default() }),
                ("up", Bearing { alert: 1.0, laid: Vec2::Y, ..default() }),
                ("down", Bearing { alert: 1.0, laid: Vec2::NEG_Y, ..default() }),
            ] {
                let (gun, man) = points_of(&rig, &stand(&drill, b));
                let place = |p: &Vec3| pintle.transform_point3(*p);
                let (gun, man): (Vec<Vec3>, Vec<Vec3>) = (gun.iter().map(place).collect(), man.iter().map(place).collect());
                let muzzle = pintle.transform_point3(drill.muzzle(b));
                let say = |(lo, hi): (Vec3, Vec3)| {
                    format!("x {:5.2}..{:5.2} y {:5.2}..{:5.2} z {:5.2}..{:5.2}", lo.x, hi.x, lo.y, hi.y, lo.z, hi.z)
                };
                println!("   {what:9} gun {}  man {}  muzzle {muzzle:.2}", say(bounds(&gun)), say(bounds(&man)));
            }
            let (first, last): (Vec<Joint>, Vec<Joint>) = (1..rig.bones.len())
                .map(|i| (drill.at_ease.joint(i, 0.0, drill.ahead[i]), drill.at_ease.joint(i, 1.0, drill.ahead[i])))
                .unzip();
            let bone = |name: &str| {
                rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(&format!("{HIS}metarig_{name}"))).unwrap()
            };
            let stood = stand(&drill, Bearing { alert: 1.0, ..default() });
            let (mut step, mut reach) = ([0.0f32; 5], [0.0f32; 5]);
            for b in bearings() {
                let now = stand(&drill, b);
                let row = (b.laid.y.abs() * 4.0).round() as usize;
                for foot in ["llegankle", "rlegankle"].map(bone) {
                    step[row] = step[row].max((now[foot].w_axis - stood[foot].w_axis).truncate().length());
                }
                if b.alert > 0.0 {
                    let gun = points_of(&rig, &now).0;
                    let off = ["larmpalm", "rarmpalm"].map(bone).map(|hand| {
                        let hand = now[hand].w_axis.truncate();
                        gun.iter().map(|p| p.distance(hand)).fold(f32::MAX, f32::min)
                    });
                    reach[row] = reach[row].max(off[0].max(off[1]));
                }
            }
            println!("   by tilt: feet move up to {step:.3?} m, the further hand is up to {reach:.3?} m from the gun");
            let apart = first.iter().zip(&last).map(|(a, b)| a.0.angle_between(b.0)).fold(0.0, f32::max);
            println!("   at ease for {:.1} s, its end {:.1} degrees from its start", drill.at_ease.secs, apart.to_degrees());
        }
    }
}
