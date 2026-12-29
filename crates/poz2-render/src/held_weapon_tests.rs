//! How a handheld hangs on the soldier who carries it, on the installed models and clips.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_art::{RgmBone, RgmModel};
use poz2_vfs::Vfs;

use crate::anim::{SoldierAnimBank, SoldierClipId};
use crate::units::{HeldJoint, HeldRig, UnitArtKind, held_muzzle_of, retail_rgm_of};

fn bone(name: &str, parent: i32, rot: Quat, pos: Vec3) -> RgmBone {
    RgmBone { name: name.into(), parent, local_pos: pos.to_array(), local_rot: rot.to_array() }
}

#[test]
fn a_machine_guns_grip_is_turned_the_right_way_up_and_a_pack_is_strapped_to_the_back() {
    // As retail authors them: the barrel along the grip's +X, its +Y down on a machine gun and
    // up on a rifle.
    let grip = Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::NEG_Y, Vec3::X));
    let at = Vec3::new(0.0, 0.3, 0.8);
    let lmg = HeldRig::of(&[bone("lmg_gun_bone", -1, grip, at), bone("lmg_bipodlegl_bone", 0, Quat::IDENTITY, Vec3::X * 0.8)]);
    let (joint, rel) = lmg.bind("LMG_Gun_Bone");
    assert_eq!(joint, HeldJoint::Hands);
    let in_hands = |p: Vec3| (rel * Mat4::from_rotation_translation(grip, at).inverse()).transform_point3(p);
    let foot = in_hands(at + Vec3::new(0.0, -0.3, 0.8));
    assert!((foot - Vec3::new(0.8, -0.3, 0.0)).length() < 1.0e-4, "ahead and below: {foot}");
    assert_eq!(lmg.bind("lmg_bipodlegl_bone").0, HeldJoint::Hands);

    let rifle = HeldRig::of(&[bone("rifle_bone", -1, Quat::from_rotation_y(-1.2), at)]);
    assert!(rifle.bind("rifle_bone").1.abs_diff_eq(Mat4::IDENTITY, 1.0e-5), "a rifle hangs as it did");

    let flamer = HeldRig::of(&[
        bone("metarig_ribcage", -1, Quat::IDENTITY, Vec3::Y * 1.6),
        bone("ax_acs_gun_bone", 0, grip, Vec3::Z * 0.2),
        bone("ax_acs_bone01", 0, Quat::IDENTITY, Vec3::NEG_Z * 0.3),
        bone("ax_acs_bone04", 0, Quat::IDENTITY, Vec3::Z * 0.1),
    ]);
    let back = HeldJoint::Body("metarig_ribcage".into());
    assert_eq!(flamer.bind("metarig_ribcage"), (back.clone(), Mat4::IDENTITY));
    let (hose, rel) = flamer.bind("ax_acs_bone01");
    assert_eq!((hose, rel.w_axis.truncate()), (back, Vec3::NEG_Z * 0.3), "it leaves the tank");
    assert_eq!(flamer.bind("ax_acs_bone04").0, HeldJoint::Hands, "and ends in the wand");
    assert_eq!(flamer.bind("identity"), (HeldJoint::Soldier, Mat4::IDENTITY));
}

fn model(vfs: &Vfs, kind: UnitArtKind) -> RgmModel {
    let path = retail_rgm_of(kind).unwrap_or_else(|| panic!("{kind:?} has no model"));
    RgmModel::parse(&vfs.read(path).unwrap()).unwrap()
}

/// The joints of `body` in `clip`, the weapon's among them.
fn stance(body: &RgmModel, bank: &SoldierAnimBank, clip: SoldierClipId) -> HashMap<String, Mat4> {
    let mut bones = body.bones.clone();
    let chest = bones.iter().position(|b| b.name.eq_ignore_ascii_case("metarig_ribcage")).expect("a chest");
    bones.push(bone("rifle_bone", chest as i32, Quat::IDENTITY, Vec3::ZERO));
    let clip = &bank.clips[&clip];
    assert!(clip.channels.contains_key("rifle_bone"), "{} moves the weapon", clip.name);
    let mut worlds: Vec<Mat4> = Vec::new();
    for b in &bones {
        let (mut rot, mut pos) = (Quat::from_array(b.local_rot).normalize(), Vec3::from_array(b.local_pos));
        if let Some(chan) = clip.channels.get(&b.name.to_ascii_lowercase()) {
            let (q, t) = chan.sample(0.1);
            rot = Quat::from_array(q).normalize();
            pos = t.map_or(pos, Vec3::from_array);
        }
        let local = Mat4::from_rotation_translation(rot, pos);
        worlds.push(usize::try_from(b.parent).map_or(local, |p| worlds[p] * local));
    }
    bones.iter().map(|b| b.name.to_ascii_lowercase()).zip(worlds).collect()
}

/// Every vertex of `weapon` on a soldier whose joints are `at`, by the bone it hangs on most.
fn worn(weapon: &RgmModel, at: &HashMap<String, Mat4>) -> HashMap<String, Vec<Vec3>> {
    let rig = HeldRig::of(&weapon.bones);
    let mut out: HashMap<String, Vec<Vec3>> = HashMap::new();
    for sub in &weapon.submeshes {
        let mats: Vec<Mat4> = sub
            .bone_palette
            .iter()
            .map(|b| {
                let (joint, rel) = rig.bind(&b.name);
                let joint = match joint {
                    HeldJoint::Soldier => Mat4::IDENTITY,
                    HeldJoint::Hands => at["rifle_bone"],
                    HeldJoint::Body(name) => *at.get(&name).unwrap_or_else(|| panic!("no {name}")),
                };
                joint * rel * Mat4::from_cols_array_2d(&b.inv_bind_cols)
            })
            .collect();
        for ((p, joints), weights) in sub.positions.iter().zip(&sub.joint_indices).zip(&sub.joint_weights) {
            let on = (0..4).max_by(|&a, &b| weights[a].total_cmp(&weights[b])).unwrap();
            let drawn: Vec3 = (0..4).map(|k| weights[k] * mats[joints[k] as usize].transform_point3(Vec3::from_array(*p))).sum();
            out.entry(sub.bone_palette[joints[on] as usize].name.to_ascii_lowercase()).or_default().push(drawn);
        }
    }
    out
}

fn mean(points: &[Vec3]) -> Vec3 {
    points.iter().sum::<Vec3>() / points.len() as f32
}

#[test]
fn a_grenadiers_lmg42_stands_on_its_bipod_and_a_brens_magazine_is_on_top() {
    use UnitArtKind as K;
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    for clip in [SoldierClipId::StandAim, SoldierClipId::CrouchAim, SoldierClipId::ProneAim] {
        let grenadier = stance(&model(&vfs, K::GermanInfantry), &bank, clip);
        let gun = worn(&model(&vfs, K::GermanMg42), &grenadier);
        let barrel = mean(&gun["lmg_ax_mg42_hull"]);
        for leg in ["lmg_bipodlegl_bone", "lmg_bipodlegr_bone"] {
            let leg = &gun[leg];
            let foot = leg.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            assert!(mean(leg).y < barrel.y - 0.08 && foot < barrel.y - 0.25, "{clip:?}: leg {:?}, gun {barrel}", mean(leg));
        }
        let lid = mean(&gun["lmg_gunlid_bone"]);
        assert!(lid.y > barrel.y, "{clip:?}: the lid is on top: {lid} over {barrel}");

        let tommy = stance(&model(&vfs, K::BritishInfantry), &bank, clip);
        let bren = worn(&model(&vfs, K::BritishBren), &tommy);
        assert!(mean(&bren["lmg_gunbrclip_bone"]).y > mean(&bren["lmg_gun_bone"]).y + 0.05, "{clip:?}: magazine up");
    }
}

#[test]
fn every_flamethrowers_tank_is_on_the_soldiers_back_and_the_wand_in_his_hands() {
    use UnitArtKind as K;
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    for (body, flamer) in [
        (K::SovietEngineerFlame, K::SovietFlamethrower),
        (K::GermanPioneerFlame, K::GermanFlamethrower),
        (K::UsfRearFlame, K::UsfFlamethrower),
        (K::OkwSturmFlame, K::OkwFlamethrower),
        (K::BritishEngineerFlame, K::BritishFlamethrower),
    ] {
        let (body_model, weapon) = (model(&vfs, body), model(&vfs, flamer));
        for clip in [SoldierClipId::StandIdle, SoldierClipId::StandAim, SoldierClipId::FlameIdle, SoldierClipId::FlameFire, SoldierClipId::ProneAim] {
            let at = stance(&body_model, &bank, clip);
            let parts = worn(&weapon, &at);
            // The chest joint's +Z is up his spine and its +Y the way he faces.
            let chest = at["metarig_ribcage"].inverse();
            let on_chest = |p: Vec3| chest.transform_point3(p);
            let tank: Vec<Vec3> = parts["metarig_ribcage"].iter().map(|&p| on_chest(p)).collect();
            let middle = mean(&tank);
            println!("{flamer:?} {clip:?}: tank {middle:.2} on the chest");
            assert!((-0.40..-0.10).contains(&middle.y) && middle.x.abs() < 0.12, "{flamer:?} {clip:?}: {middle}");
            assert!((-0.45..0.0).contains(&middle.z), "{flamer:?} {clip:?}: between hips and neck: {middle}");
            assert!(tank.iter().all(|p| p.y < 0.0), "{flamer:?} {clip:?}: none of it through his chest");
            let wand = &parts["ax_acs_gun_bone"];
            let gap = |hand: &str| {
                let hand = at[hand].w_axis.truncate();
                wand.iter().map(|p| p.distance(hand)).fold(f32::MAX, f32::min)
            };
            let (right, left) = (gap("metarig_rarmpalm"), gap("metarig_larmpalm"));
            println!("    wand {right:.2} m from the right palm, {left:.2} from the left");
            assert!(right < 0.16, "{flamer:?} {clip:?}: the right hand is {right} m off the wand");
            assert!(left < 0.25, "{flamer:?} {clip:?}: the left hand is {left} m off the wand");
        }
    }
}

/// #79: every rifle, SMG and light machine gun ends in a barrel ahead of the hands, and on the
/// aiming soldier that end is in front of him, low when he lies down.
#[test]
fn live_every_handhelds_barrel_ends_ahead_of_the_man_who_aims_it() {
    use UnitArtKind as K;
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else {
        eprintln!("skipping: CoH2 install not found");
        return;
    };
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    let mut seen = 0;
    for (body, guns) in [
        (K::SovietInfantry, &[K::SovietRifle, K::SovietPtrs, K::SovietDp28, K::SovietSvt, K::SovietPpsh, K::SovietMosinSniper][..]),
        (K::GermanInfantry, &[K::GermanRifle, K::GermanMp40, K::GermanMg42, K::GermanStg44, K::GermanSniperRifle]),
        (K::UsfInfantry, &[K::UsfRifle, K::UsfCarbine, K::UsfBar, K::UsfThompson, K::UsfM1919]),
        (K::OkwInfantry, &[K::OkwRifle, K::OkwStg44]),
        (K::BritishInfantry, &[K::BritishBren]),
    ] {
        let body = model(&vfs, body);
        for &gun in guns {
            let weapon = model(&vfs, gun);
            let tip = held_muzzle_of(&HeldRig::of(&weapon.bones), &weapon.submeshes).expect("a barrel");
            println!("{gun:?}: tip {tip:.2}");
            assert!((0.25..1.6).contains(&tip.x) && tip.y.abs() < 0.2 && tip.z.abs() < 0.12, "{gun:?}: {tip}");
            for (clip, height) in [
                (SoldierClipId::StandAim, 1.0..1.8),
                // Riflemen kneel in the legs only when their set has a kneeling aim; else they stand.
                (SoldierClipId::CrouchAim, 0.5..1.8),
                (SoldierClipId::ProneAim, 0.02..0.7),
            ] {
                let muzzle = stance(&body, &bank, clip)["rifle_bone"].transform_point3(tip);
                assert!(height.contains(&muzzle.y), "{gun:?} {clip:?}: {muzzle}");
                assert!(muzzle.z > 0.3 && muzzle.z > muzzle.x.abs(), "{gun:?} {clip:?}: ahead of him: {muzzle}");
                seen += 1;
            }
        }
    }
    assert!(seen >= 50, "{seen}");
}
