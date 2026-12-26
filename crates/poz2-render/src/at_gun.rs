//! Anti-tank guns: a round slow and bright enough to read (BUG-257), and a gun that traverses
//! only its barrel and shield inside a cone fixed to the carriage, its trails lifted while the
//! crew pushes it (BUG-260).

use bevy::prelude::*;

/// BUG-257: drawn speed (m/s) of an AT gun round. Slower than the old 340 m/s streak so
/// the shot reads from barrel to target; the sim's hit timing is untouched.
pub const AT_ROUND_DRAWN_MPS: f32 = 230.0;
/// BUG-257: longest drawn flight (s) of an AT gun round.
pub const AT_ROUND_MAX_FLIGHT_S: f32 = 0.34;
/// BUG-257: scale of the glowing steel-orange AP slug (tracer cuboid 0.07 x 0.07 x 1 m).
pub const AT_ROUND_SLUG_SCALE: Vec3 = Vec3::new(2.6, 2.6, 1.7);

/// Drawn flight seconds of an AT gun round over `dist` m.
pub fn at_round_flight_secs(dist: f32) -> f32 {
    (dist / AT_ROUND_DRAWN_MPS).clamp(0.04, AT_ROUND_MAX_FLIGHT_S)
}

/// Trail lift (rad) while the crew pushes the gun: 14 deg, trail ends up, muzzle down,
/// pivoting on the wheel axle.
pub const AT_GUN_TRAIL_LIFT_RAD: f32 = 14.0 * std::f32::consts::PI / 180.0;
/// Forward lean (rad) of a crewman pushing the gun without retail's clip for it.
pub const AT_GUN_PUSH_LEAN_RAD: f32 = 0.24;
/// Traverse root bones of the retail towed-gun rigs (`cnt_at_gun_yaw` on the ZiS-3, PaK 40,
/// M1 57 mm / 6-pounder and M-42; `bone_at_gun_yaw` on the Raketenwerfer).
pub const AT_GUN_TRAVERSE_ROOT_BONES: [&str; 2] = ["cnt_at_gun_yaw", "bone_at_gun_yaw"];
/// Name prefix of a towed gun's split traversing part (barrel, cradle, shield, breech).
pub const AT_GUN_TRAVERSE_PART_PREFIX: &str = "m68traverse:";

/// The sim's own towed-gun pose ([`poz2_sim::Squad::at_gun_motion_state`], M68b): the
/// carriage heading the firing cone hangs on, the barrel heading inside it, and how far
/// the trails are off the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunMotionHint {
    /// Carriage heading (rad): the cone's axis.
    pub carriage_yaw: f32,
    /// Barrel, cradle and shield heading (rad).
    pub barrel_yaw: f32,
    /// Half the retail firing cone (rad).
    pub cone_half_angle_rad: f32,
    /// Trails off the ground (more than half lifted).
    pub trails_lifted: bool,
    /// 0 = trails down and braced, 1 = fully lifted.
    pub trail_lift: f32,
    /// Trail drop progress, 0 .. 1 (1 = set up).
    pub setup_progress: f32,
    /// Trail lift progress, 0 .. 1 (1 = lifted, or not tearing down).
    pub teardown_progress: f32,
}

impl AtGunMotionHint {
    /// A hint with both yaws and no trail lift (a set-up gun).
    #[cfg(test)]
    pub fn yaws(carriage_yaw: f32, barrel_yaw: f32) -> Self {
        Self {
            carriage_yaw,
            barrel_yaw,
            cone_half_angle_rad: std::f32::consts::PI,
            trails_lifted: false,
            trail_lift: 0.0,
            setup_progress: 1.0,
            teardown_progress: 1.0,
        }
    }

    /// The same pose re-anchored on the frame's interpolated carriage heading: the barrel
    /// keeps its offset off the carriage, so the cone never steps at the 8 Hz sim rate.
    pub fn rebased(self, carriage_yaw: f32) -> Self {
        let rel = wrap_pi(self.barrel_yaw - self.carriage_yaw);
        Self { carriage_yaw, barrel_yaw: carriage_yaw + rel, ..self }
    }
}

/// How an AT gun is drawn this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunVisualPose {
    /// World yaw of the carriage (wheels, trails): the firing cone's axis.
    pub carriage_yaw: f32,
    /// Barrel and shield yaw relative to the carriage, inside the cone.
    pub barrel_rel_yaw: f32,
    /// Trail lift (rad) about the axle.
    pub trail_lift: f32,
}

/// BUG-260: the drawn pose of an AT gun. `carriage_yaw` is the interpolated facing and
/// `traverse` the barrel's clamped swing off it ([`crate::crew_gun_traverse`]); a pushed
/// (carried) gun lifts its trails and keeps its barrel centred. With the sim's `hint`
/// ([`at_gun_motion_hint`]) the cone hangs strictly on the hint's carriage, only the
/// barrel swings (inside the narrower of `half_arc` and the retail cone), and the trails
/// follow the sim: up to 14 deg while tearing down or moving, back down while setting up.
pub fn at_gun_visual_pose(
    carriage_yaw: f32,
    traverse: f32,
    carried: bool,
    half_arc: f32,
    hint: Option<AtGunMotionHint>,
) -> AtGunVisualPose {
    let half = if half_arc.is_finite() { half_arc.clamp(0.0, std::f32::consts::PI) } else { 0.0 };
    match hint {
        Some(h) => {
            let cone = if h.cone_half_angle_rad.is_finite() { half.min(h.cone_half_angle_rad.max(0.0)) } else { half };
            let lift = if carried { 1.0 } else { h.trail_lift.clamp(0.0, 1.0) };
            // Trails fully up: the barrel rides centred over them.
            let rel = if lift >= 0.999 { 0.0 } else { wrap_pi(h.barrel_yaw - h.carriage_yaw).clamp(-cone, cone) };
            AtGunVisualPose {
                carriage_yaw: h.carriage_yaw,
                barrel_rel_yaw: rel,
                trail_lift: lift * AT_GUN_TRAIL_LIFT_RAD,
            }
        }
        None => AtGunVisualPose {
            carriage_yaw,
            barrel_rel_yaw: if carried { 0.0 } else { traverse.clamp(-half, half) },
            trail_lift: if carried { AT_GUN_TRAIL_LIFT_RAD } else { 0.0 },
        },
    }
}

/// The yaw the AT gun's ground cone opens along: always the carriage, never the barrel.
pub fn at_gun_cone_yaw(pose: &AtGunVisualPose) -> f32 {
    pose.carriage_yaw
}

/// BUG-254 / BUG-260 / BUG-265: the sim's towed-gun pose
/// ([`poz2_sim::Squad::at_gun_motion_state`]) for squad `sq`; `None` for any other squad.
pub fn at_gun_motion_hint(_world: &poz2_sim::SimWorld, sq: &poz2_sim::Squad) -> Option<AtGunMotionHint> {
    let m = sq.at_gun_motion_state()?;
    Some(AtGunMotionHint {
        carriage_yaw: m.carriage_yaw,
        barrel_yaw: m.barrel_yaw,
        cone_half_angle_rad: m.cone_half_angle_rad,
        trails_lifted: m.trails_lifted,
        trail_lift: m.trail_lift,
        setup_progress: m.setup_progress,
        teardown_progress: m.teardown_progress,
    })
}

/// Root-local rotation of the trail-lift pivot: trail ends up, muzzle down (model +Z is
/// the muzzle, so a positive turn about +X raises `-Z`).
pub fn trail_lift_rotation(lift: f32) -> Quat {
    Quat::from_rotation_x(lift)
}

fn wrap_pi(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let mut a = (a + std::f32::consts::PI).rem_euclid(t) - std::f32::consts::PI;
    if a < -std::f32::consts::PI {
        a += t;
    }
    a
}

/// Split a retail towed gun's skinned submeshes into the carriage and a traversing gun:
/// every triangle whose vertices mostly ride a bone under the traverse root
/// ([`AT_GUN_TRAVERSE_ROOT_BONES`]) moves into a part named
/// [`AT_GUN_TRAVERSE_PART_PREFIX`]`<name>` whose `pivot` is that bone's rest position.
/// Returns the pivot, or `None` when the rig has no traverse bone (nothing changes).
pub fn split_towed_gun_traverse(model: &mut poz2_art::RgmModel) -> Option<Vec3> {
    let bones = &model.bones;
    let root = bones
        .iter()
        .position(|b| AT_GUN_TRAVERSE_ROOT_BONES.iter().any(|r| b.name.eq_ignore_ascii_case(r)))?;
    // Every bone under the traverse root.
    let mut under = vec![false; bones.len()];
    under[root] = true;
    for _ in 0..bones.len() {
        let mut changed = false;
        for (i, b) in bones.iter().enumerate() {
            if !under[i] && b.parent >= 0 && under.get(b.parent as usize).copied().unwrap_or(false) {
                under[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let names: std::collections::HashSet<String> = bones
        .iter()
        .zip(&under)
        .filter(|(_, u)| **u)
        .map(|(b, _)| b.name.to_ascii_lowercase())
        .collect();
    // Rest position of the traverse root.
    let mut world = Vec::with_capacity(bones.len());
    for b in bones.iter() {
        let local = Mat4::from_rotation_translation(
            Quat::from_xyzw(b.local_rot[0], b.local_rot[1], b.local_rot[2], b.local_rot[3]).normalize(),
            Vec3::from_array(b.local_pos),
        );
        let w = if b.parent >= 0 && (b.parent as usize) < world.len() {
            world[b.parent as usize] * local
        } else {
            local
        };
        world.push(w);
    }
    let mut pivot = world[root].w_axis.truncate();

    let mut out = Vec::new();
    let mut moved_any = false;
    let mut traverse_xz = Vec::new();
    for mut sub in std::mem::take(&mut model.submeshes) {
        // Back into plain model space a part `RgmModel` recentred on a turret ring.
        if sub.pivot != [0.0; 3] && !sub.name.starts_with("wheel:") {
            let p0 = Vec3::from_array(sub.pivot);
            for p in &mut sub.positions {
                *p = (Vec3::from_array(*p) + p0).to_array();
            }
            sub.pivot = [0.0; 3];
            sub.part_kind = poz2_art::MeshPartKind::Body;
        }
        let skinned = !sub.bone_palette.is_empty()
            && sub.joint_indices.len() == sub.positions.len()
            && sub.joint_weights.len() == sub.positions.len();
        let special = ["wheel:", "rgo:", "pintle:"].iter().any(|p| sub.name.starts_with(p));
        if !skinned || special {
            out.push(sub);
            continue;
        }
        let on_gun: Vec<bool> = sub
            .joint_indices
            .iter()
            .zip(&sub.joint_weights)
            .map(|(ji, jw)| {
                let mut best = 0;
                for k in 1..4 {
                    if jw[k] > jw[best] {
                        best = k;
                    }
                }
                sub.bone_palette
                    .get(ji[best] as usize)
                    .is_some_and(|pb| names.contains(&pb.name.to_ascii_lowercase()))
            })
            .collect();
        let (mut keep, mut gun) = (Vec::new(), Vec::new());
        for tri in sub.indices.as_chunks::<3>().0 {
            let votes = tri.iter().filter(|&&i| on_gun.get(i as usize).copied().unwrap_or(false)).count();
            if votes >= 2 {
                gun.extend_from_slice(tri);
            } else {
                keep.extend_from_slice(tri);
            }
        }
        if gun.is_empty() {
            out.push(sub);
            continue;
        }
        moved_any = true;
        let gun_part = compact_submesh(&sub, &gun, format!("{AT_GUN_TRAVERSE_PART_PREFIX}{}", sub.name));
        traverse_xz.extend(gun_part.positions.iter().map(|p| Vec2::new(p[0], p[2])));
        if !keep.is_empty() {
            out.push(compact_submesh(&sub, &keep, sub.name.clone()));
        }
        out.push(gun_part);
    }
    model.submeshes = out;
    if !moved_any {
        return None;
    }
    // A pivot far off the gun's own parts (a rig in another space) falls back onto their
    // centre line: the traverse axis stands over the axle, on the bore line.
    if !traverse_xz.is_empty() {
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in &traverse_xz {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        let inside = pivot.x.is_finite()
            && pivot.z.is_finite()
            && (lo.x - 0.5..=hi.x + 0.5).contains(&pivot.x)
            && (lo.y - 0.5..=hi.y + 0.5).contains(&pivot.z);
        if !inside {
            pivot = Vec3::new((lo.x + hi.x) * 0.5, 0.0, (lo.y + hi.y) * 0.5);
        }
    }
    for s in &mut model.submeshes {
        if s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX) {
            s.pivot = pivot.to_array();
        }
    }
    Some(pivot)
}

/// `sub` in pieces by what its bones belong to: `group` names the group of each bone of its
/// palette, and a triangle goes with most of its corners. In the order of the groups.
pub(crate) fn split_by_bone(
    sub: poz2_art::RgmSubmesh,
    group: impl Fn(&str) -> usize,
) -> Vec<(usize, poz2_art::RgmSubmesh)> {
    let of_bone: Vec<usize> = sub.bone_palette.iter().map(|b| group(&b.name.to_ascii_lowercase())).collect();
    let first = of_bone.first().copied().unwrap_or(0);
    if sub.joint_indices.len() != sub.positions.len() || of_bone.iter().all(|g| *g == first) {
        return vec![(first, sub)];
    }
    let of_vertex = |v: u32| {
        let v = v as usize;
        let weights = sub.joint_weights.get(v).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
        let most = (1..4).fold(0, |most, k| if weights[k] > weights[most] { k } else { most });
        of_bone.get(sub.joint_indices[v][most] as usize).copied().unwrap_or(0)
    };
    let mut triangles = std::collections::BTreeMap::<usize, Vec<u32>>::new();
    for t in sub.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(of_vertex);
        triangles.entry(if b == c { b } else { a }).or_default().extend_from_slice(t);
    }
    triangles
        .into_iter()
        .map(|(group, its)| {
            let mut piece = compact_submesh(&sub, &its, sub.name.clone());
            piece.pivot = sub.pivot;
            (group, piece)
        })
        .collect()
}

/// A copy of `sub` holding only triangles `tris` and the vertices they use.
pub(crate) fn compact_submesh(sub: &poz2_art::RgmSubmesh, tris: &[u32], name: String) -> poz2_art::RgmSubmesh {
    let mut remap = std::collections::HashMap::<u32, u32>::new();
    let mut out = poz2_art::RgmSubmesh {
        name,
        group_name: sub.group_name.clone(),
        material_name: sub.material_name.clone(),
        part_kind: poz2_art::MeshPartKind::Body,
        pivot: [0.0; 3],
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices: Vec::with_capacity(tris.len()),
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: sub.bone_palette.clone(),
    };
    for &i in tris {
        let ni = *remap.entry(i).or_insert_with(|| {
            let iu = i as usize;
            out.positions.push(sub.positions.get(iu).copied().unwrap_or_default());
            out.normals.push(sub.normals.get(iu).copied().unwrap_or([0.0, 1.0, 0.0]));
            out.uvs.push(sub.uvs.get(iu).copied().unwrap_or_default());
            if let Some(s) = sub.own_share.get(iu) {
                out.own_share.push(*s);
            }
            if let Some(j) = sub.joint_indices.get(iu) {
                out.joint_indices.push(*j);
            }
            if let Some(w) = sub.joint_weights.get(iu) {
                out.joint_weights.push(*w);
            }
            (out.positions.len() - 1) as u32
        });
        out.indices.push(ni);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_font::tests::retail_vfs;

    #[test]
    fn bug257_at_round_is_slower_brighter_and_still_brief() {
        for d in [15.0f32, 40.0, 70.0] {
            let f = at_round_flight_secs(d);
            assert!(f > d / 340.0, "slower than the old 340 m/s streak at {d} m");
            assert!(f <= AT_ROUND_MAX_FLIGHT_S);
        }
        assert!(AT_ROUND_SLUG_SCALE.x * 0.07 > 0.15, "a slug thick enough to track");
    }

    #[test]
    fn bug260_carriage_cone_stays_put_while_only_the_barrel_tracks() {
        let half = 30f32.to_radians();
        let pose = at_gun_visual_pose(0.4, 0.3, false, half, None);
        assert_eq!(at_gun_cone_yaw(&pose), 0.4, "cone on the carriage");
        assert!((pose.barrel_rel_yaw - 0.3).abs() < 1e-6);
        assert_eq!(pose.trail_lift, 0.0);
        // A wild barrel bearing is held to the cone edge.
        let pose = at_gun_visual_pose(0.0, 1.4, false, half, None);
        assert!((pose.barrel_rel_yaw - half).abs() < 1e-6);
        // Lane A's motion state drives both yaws once wired.
        let hint = AtGunMotionHint::yaws(1.0, 1.2);
        let pose = at_gun_visual_pose(0.0, 0.0, false, half, Some(hint));
        assert_eq!(at_gun_cone_yaw(&pose), 1.0);
        assert!((pose.barrel_rel_yaw - 0.2).abs() < 1e-5);
        // Pushed: trails up 12-16 deg, barrel centred.
        let pushed = at_gun_visual_pose(0.0, 0.3, true, half, None);
        assert!((12f32.to_radians()..=16f32.to_radians()).contains(&pushed.trail_lift));
        assert_eq!(pushed.barrel_rel_yaw, 0.0);
        let trail_end = trail_lift_rotation(pushed.trail_lift) * Vec3::new(0.0, 0.0, -3.0);
        assert!(trail_end.y > 0.6, "trail ends lift {:.2} m", trail_end.y);
        let muzzle = trail_lift_rotation(pushed.trail_lift) * Vec3::new(0.0, 0.0, 3.0);
        assert!(muzzle.y < 0.0, "muzzle dips");
    }

    /// BUG-260 live: every retail towed AT gun rig splits into a carriage and a traversing
    /// gun (barrel, cradle, shield) pivoting over the axle.
    #[test]
    fn bug260_live_retail_at_guns_split_barrel_from_carriage() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for path in [
            "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm",
            "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm",
            "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm",
            "data/art/armies/soviet/weapons/antitank_45mm_m1942/antitank_45mm_m1942.rgm",
        ] {
            let bytes = vfs.read(path).expect(path);
            let mut model = crate::units::parse_vehicle_rgm(&bytes, |_| false, &[]).expect(path);
            let before: usize = model.submeshes.iter().map(|s| s.indices.len()).sum();
            let pivot = split_towed_gun_traverse(&mut model).unwrap_or_else(|| panic!("{path}: no traverse"));
            let after: usize = model.submeshes.iter().map(|s| s.indices.len()).sum();
            assert_eq!(before, after, "{path}: every triangle kept");
            let gun: Vec<_> = model.submeshes.iter().filter(|s| s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX)).collect();
            let gun_tris: usize = gun.iter().map(|s| s.indices.len() / 3).sum();
            assert!(gun_tris * 5 > after / 3, "{path}: the barrel and shield are a real share ({gun_tris})");
            assert!(gun_tris * 10 < after / 3 * 9, "{path}: the carriage stays ({gun_tris} of {})", after / 3);
            // The traverse axis stands on the gun's centre line over the axle.
            assert!(pivot.x.abs() < 0.3, "{path}: pivot x {pivot}");
            assert!(pivot.z.abs() < 1.2, "{path}: pivot z {pivot}");
            // The traversing part reaches forward (the barrel), the carriage back (trails).
            let max_z = gun.iter().flat_map(|s| s.positions.iter()).map(|p| p[2]).fold(f32::MIN, f32::max);
            let carriage_min_z = model
                .submeshes
                .iter()
                .filter(|s| !s.name.starts_with(AT_GUN_TRAVERSE_PART_PREFIX))
                .flat_map(|s| s.positions.iter())
                .map(|p| p[2])
                .fold(f32::MAX, f32::min);
            assert!(max_z > 1.5, "{path}: barrel forward {max_z}");
            assert!(carriage_min_z < -1.5, "{path}: trails behind {carriage_min_z}");
        }
    }
}
