//! A machine gun on its tripod being taken down.
//!
//! The gunner stands stooped over the gun with both hands on it and holds it where it is, his
//! loader kneels beside it and folds its legs. Only then does he take it into his arms and turn.
//! Retail draws the MG42, the MG34 and the Vickers twice in one `.rgm`, standing on their legs
//! and folded; between the two each leg turns about a joint of its own. So the gun is drawn here
//! in pieces, one to a joint ([`PackedGun`]), while its crew packs. Before, it was swapped for its
//! folded copy the moment the order came, and swung round with the man who had it.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_art::rga::normalize_clip_name;
use poz2_art::{RgaArchive, RgmBone, RgmModel, RgmSubmesh};
use poz2_sim::SquadId;
use poz2_vfs::Vfs;

use crate::anim::{CARRY_POSE_CLIP, TRIPOD_HMG_RGA};
use crate::team_weapon_phase::pack_progress;
use crate::team_weapon_rig::{CarriedGun, FoldedPart, upload_folded};
use crate::units::{UnitArtKind, UnitRenderLibrary, is_tripod_hmg_kind};
use crate::{HmgGunVisual, SimPoseInterpolation, SimResource};

/// The joints a tripod folds at, each after the one it hangs on, with what else hangs on it. The
/// first three are those of the Lafette, the last two of the Vickers.
const JOINTS: [(&str, &[&str]); 6] = [
    ("hmg_tripod_mountlift_bone", &[]),
    ("hmg_tripod_mount_bone", &[]),
    ("hmg_tripod_rearlegs_bone", &["hmg_bone01", "hmg_bone02"]),
    ("hmg_tripod_frontleg_bone", &[]),
    ("al_tripod_frontleg_bone", &[]),
    ("al_tripod_backleg_bone", &["brown_leg_01", "brown_leg_02"]),
];
/// The gun with everything that does not fold, and a piece to each joint.
const PIECES: usize = JOINTS.len() + 1;
/// The bone the gun itself lies on, and the same one of its folded copy.
const GUN: &str = "hmg_gun_bone";
const FOLDED_GUN: &str = "carried_hmg_gun_bone";

/// Which piece of the gun bone `name` (lower case) belongs to.
fn piece_of(name: &str) -> usize {
    JOINTS.iter().position(|(joint, with)| *joint == name || with.contains(&name)).map_or(0, |i| i + 1)
}

/// How far the legs are folded when the crew is `u` of the way through: not at all until they
/// have made it ready, and all the way a little before the end.
pub(crate) fn fold(u: f32) -> f32 {
    let t = ((u - 0.35) / 0.58).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How each joint is turned in a folded gun, by its bone.
pub(crate) type Folded = HashMap<String, Quat>;

/// Retail's folded tripods, as a man on the march has them.
pub(crate) fn read(vfs: &Vfs) -> Option<Folded> {
    let clips = RgaArchive::parse_filtered(&vfs.read(TRIPOD_HMG_RGA).ok()?, &[CARRY_POSE_CLIP]).ok()?;
    let pose = clips.get(&normalize_clip_name(CARRY_POSE_CLIP))?;
    let turned = |(joint, _): &(&str, &[&str])| {
        let (turn, _) = pose.channels.get(&format!("carried_{joint}"))?.sample(0.0);
        Some((joint.to_string(), Quat::from_array(turn).normalize()))
    };
    Some(JOINTS.iter().filter_map(turned).collect())
}

/// A joint of a standing gun, in the space of its model.
#[derive(Clone, Copy, Debug)]
struct Joint {
    /// The piece it hangs on.
    on: usize,
    /// Its place before it turns, and how it is turned standing and folded.
    at: Mat4,
    stands: Quat,
    folds: Quat,
}

/// Where the bones of a model are, standing still.
fn at_rest(bones: &[RgmBone]) -> Vec<Mat4> {
    let mut all: Vec<Mat4> = Vec::with_capacity(bones.len());
    for bone in bones {
        let turn = Quat::from_array(bone.local_rot).normalize();
        let local = Mat4::from_rotation_translation(turn, Vec3::from_array(bone.local_pos));
        let up = usize::try_from(bone.parent).ok().and_then(|p| all.get(p)).copied();
        all.push(up.unwrap_or(Mat4::IDENTITY) * local);
    }
    all
}

/// A gun in the pieces it is taken down in.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cut {
    /// Of every piece but the first, the joint it turns at.
    joints: [Option<Joint>; PIECES],
    /// Where the folded copy of the model goes for its gun to lie in the standing one.
    pub folded_copy: Transform,
}

impl Cut {
    pub fn of(model: &RgmModel, folded: &Folded) -> Option<Self> {
        let bones = &model.bones;
        let rest = at_rest(bones);
        let index = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
        let mut out = Self::default();
        for (i, (name, _)) in JOINTS.iter().enumerate() {
            let (Some(bone), Some(folds)) = (index(name), folded.get(*name)) else {
                continue;
            };
            let stands = Quat::from_array(bones[bone].local_rot).normalize();
            let parent = usize::try_from(bones[bone].parent).ok();
            let mut on = parent;
            while let Some(p) = on.filter(|p| piece_of(&bones[*p].name.to_ascii_lowercase()) == 0) {
                on = usize::try_from(bones[p].parent).ok();
            }
            out.joints[i + 1] = Some(Joint {
                on: on.map_or(0, |p| piece_of(&bones[p].name.to_ascii_lowercase())),
                at: rest[bone] * Mat4::from_quat(stands.inverse()),
                stands,
                folds: *folds,
            });
        }
        let (gun, copy) = (rest[index(GUN)?], rest[index(FOLDED_GUN)?]);
        out.folded_copy = Transform::from_matrix(gun * copy.inverse());
        out.joints.iter().any(Option::is_some).then_some(out)
    }

    /// How far from its place in the standing gun each piece is, with the legs `folded` this far.
    pub fn at(&self, folded: f32) -> [Transform; PIECES] {
        let mut moved = [Mat4::IDENTITY; PIECES];
        for i in 1..PIECES {
            if let Some(j) = self.joints[i] {
                let turned = j.stands.slerp(j.folds, folded) * j.stands.inverse();
                moved[i] = moved[j.on] * j.at * Mat4::from_quat(turned) * j.at.inverse();
            }
        }
        moved.map(Transform::from_matrix)
    }
}

/// A gun in its pieces, on the card.
pub(crate) struct PackedGun {
    pub cut: Cut,
    parts: [Vec<FoldedPart>; PIECES],
}

/// Cuts the standing gun `kind` into the pieces it is taken down in.
pub(crate) fn upload_pieces(
    kind: UnitArtKind,
    model: &RgmModel,
    folded: &Folded,
    meshes: &mut Assets<Mesh>,
    material: impl Fn(&str) -> (Handle<StandardMaterial>, bool),
) -> Option<PackedGun> {
    if !is_tripod_hmg_kind(kind) {
        return None;
    }
    let mut gun = PackedGun { cut: Cut::of(model, folded)?, parts: default() };
    for (piece, sub) in pieces(model) {
        gun.parts[piece].extend(upload_folded(vec![sub], meshes, &material));
    }
    Some(gun)
}

fn pieces(model: &RgmModel) -> Vec<(usize, RgmSubmesh)> {
    model.submeshes.iter().flat_map(|sub| crate::at_gun::split_by_bone(sub.clone(), piece_of)).collect()
}

/// The gun of a crew that takes it down, a child of the squad's root like the standing one.
#[derive(Component)]
pub(crate) struct PackingGun {
    pub squad_id: SquadId,
    kind: UnitArtKind,
    pieces: [Entity; PIECES],
}

/// Spawn gun `kind` of squad `id` in its pieces under `root`, hidden until it is taken down.
pub(crate) fn spawn(commands: &mut Commands, lib: &UnitRenderLibrary, root: Entity, id: SquadId, kind: UnitArtKind) {
    let Some(gun) = lib.packed.get(&kind) else {
        return;
    };
    let pieces = gun.parts.each_ref().map(|its| {
        let mut piece = commands.spawn((Transform::default(), Visibility::Inherited));
        piece.with_children(|piece| {
            for (mesh, material) in its {
                piece.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
            }
        });
        piece.id()
    });
    let gun = commands
        .spawn((Transform::default(), Visibility::Hidden, PackingGun { squad_id: id, kind, pieces }))
        .add_children(&pieces)
        .id();
    commands.entity(root).add_child(gun);
}

/// Show a gun in its pieces, in its crew's hands, for as long as they take it down.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_packing_guns(
    sim: Res<SimResource>,
    interp: Res<SimPoseInterpolation>,
    lib: Res<UnitRenderLibrary>,
    mut standing: Query<(&HmgGunVisual, &Transform, &mut Visibility), (Without<PackingGun>, Without<CarriedGun>)>,
    mut packing: Query<(&PackingGun, &mut Transform, &mut Visibility), Without<HmgGunVisual>>,
    mut pieces: Query<&mut Transform, (Without<PackingGun>, Without<HmgGunVisual>)>,
) {
    for (gun, mut place, mut shown) in &mut packing {
        let sq = sim.world.squads.get(&gun.squad_id);
        let progress = sq
            .filter(|sq| sq.garrisoned_in.is_none() && sq.boarded_in.is_none())
            .and_then(|sq| pack_progress(sq, interp.alpha));
        let stood = standing.iter_mut().find(|(g, ..)| g.squad_id == gun.squad_id);
        let (Some(u), Some(packed), Some((_, at, mut whole))) = (progress, lib.packed.get(&gun.kind), stood) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        whole.set_if_neq(Visibility::Hidden);
        shown.set_if_neq(Visibility::Inherited);
        place.set_if_neq(*at);
        for (piece, pose) in gun.pieces.iter().zip(packed.cut.at(fold(u))) {
            if let Ok(mut tf) = pieces.get_mut(*piece) {
                tf.set_if_neq(pose);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units;

    #[test]
    fn the_legs_stay_out_at_first_and_fold_in_no_jump() {
        for u in [0.0, 0.1, 0.2, 0.3, 0.35] {
            assert_eq!(fold(u), 0.0, "at {u}");
        }
        let mut was = 0.0;
        for k in 0..=200 {
            let now = fold(k as f32 / 200.0);
            assert!(now >= was && now - was < 0.02, "{was} -> {now}");
            was = now;
        }
        assert_eq!(was, 1.0);
        assert!((0.3..0.7).contains(&fold(0.64)));
    }

    #[test]
    fn live_a_tripod_folds_where_it_stands_into_the_gun_that_is_carried() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let vfs = Vfs::mount(&dir, "english").expect("mounts");
        let kinds = [UnitArtKind::GermanHmgGun, UnitArtKind::OkwHmgGun, UnitArtKind::BritishHmgGun];
        let targets = kinds.into_iter().map(|k| (k, units::retail_rgm_of(k).expect("a model")));
        let art = units::PreloadedUnitArt::load_targets(&vfs, targets);
        for kind in kinds {
            let model = &art.models[&kind];
            let cut = Cut::of(model, &art.folded_tripods).expect("joints");
            let its = pieces(model);
            let count = |subs: &mut dyn Iterator<Item = &RgmSubmesh>| subs.map(|s| s.indices.len()).sum::<usize>();
            assert_eq!(count(&mut its.iter().map(|(_, s)| s)), count(&mut model.submeshes.iter()), "{kind:?}: all of it");
            let corners = |subs: &mut dyn Iterator<Item = (Transform, &RgmSubmesh)>| {
                let mut all = Vec::new();
                for (pose, s) in subs {
                    let at = |i: &u32| Vec3::from(s.positions[*i as usize]) + Vec3::from(s.pivot);
                    all.extend(s.indices.iter().map(|i| pose.transform_point(at(i))));
                }
                all
            };
            let gun = |folded: f32| {
                let poses = cut.at(folded);
                assert_eq!(poses[0], Transform::IDENTITY, "{kind:?}: the gun neither moves nor turns");
                corners(&mut its.iter().map(|(piece, s)| (poses[*piece], s)))
            };
            let bounds = |points: &[Vec3]| {
                points.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
            };
            let (stands, standing) = (gun(0.0), bounds(&gun(0.0)));
            for (a, b) in stands.iter().zip(corners(&mut its.iter().map(|(_, s)| (Transform::IDENTITY, s)))) {
                assert!(a.distance(b) < 1e-3, "{kind:?}: as it stood");
            }
            let folded = bounds(&gun(1.0));
            assert!(folded.0.y > standing.0.y + 0.4, "{kind:?}: its legs are off the ground: {folded:?}");
            // It ends in the very shape its gunner carries off.
            let copy = corners(&mut art.folded[&kind].iter().map(|s| (cut.folded_copy, s)));
            let copy = bounds(&copy);
            let off = copy.0.distance(folded.0).max(copy.1.distance(folded.1));
            assert!(off < 0.25, "{kind:?}: {off} m between {copy:?} and {folded:?}");
        }
    }

    #[test]
    fn every_bone_of_the_gun_goes_with_a_piece_of_it() {
        assert_eq!(piece_of("hmg_gun_bone"), 0);
        assert_eq!(piece_of("hmg_ammobox_bone"), 0);
        assert_eq!(piece_of("hmg_tripod_mountlift_bone"), 1);
        assert_eq!(piece_of("hmg_bone02"), piece_of("hmg_tripod_rearlegs_bone"));
        assert_eq!(piece_of("brown_leg_01"), piece_of("al_tripod_backleg_bone"));
    }
}
