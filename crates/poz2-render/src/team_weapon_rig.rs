//! How a crew's weapon stands, rolls and is carried.
//!
//! A gun on wheels (AT guns, the le.IG 18, the Pack Howitzer, the 120 mm mortar, the Maxim and
//! the DShK) keeps its wheels on the ground whatever its crew does: on the move its trails come
//! up and two men push, one at each trail, both hands on it, the others behind and beside them.
//! A gun on legs (the MG42, the MG34, the Vickers, the M2HB and the tube mortars) is carried by
//! its gunner in both arms, across his chest, as retail's `mobile/stand` poses have the machine
//! guns: it hangs on his ribs, so it goes up and down with his stride and leans with him. What he
//! carries is the folded copy that retail packs into the same `.rgm`; the M2HB has none and is
//! carried whole. Set down, every gun stands on the ground under its own feet, slope and all.

use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use poz2_art::{RgmModel, RgmSubmesh};
use poz2_sim::{Squad, SquadId};

use crate::anim::{SoldierClipId, SoldierSkeletonRoot};
use crate::at_gun::AT_GUN_TRAIL_LIFT_RAD;
use crate::team_weapon_phase::{TeamWeaponPhase as Phase, pack_progress, team_weapon_phase};
use crate::units::{self, UnitArtKind, UnitRenderLibrary};
use crate::{HmgGunVisual, SimResource, SkeletonJoint, SquadMemberVisual, SquadVisual, anim, frame_rate_blend};

/// How a crew weapon gets about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Haul {
    /// On its own wheels, pushed.
    Wheels(Carriage),
    /// Folded, in the gunner's arms.
    Arms,
}

/// A gun on wheels, in metres of its model (`x` left, `z` ahead).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Carriage {
    /// Height and `z` of the axle: the wheels touch the ground right under it.
    pub axle: Vec2,
    /// `z` of the trail's foot, which stands on the ground while nobody lifts it.
    pub trail_z: f32,
    /// How far the gun tips about its axle on the move (rad, trails up); a gun that has a joint
    /// of its own for that ([`crate::AtGunSplitRig`]) uses it instead.
    pub lift: f32,
    /// Where the hips of the two who push it are, `(left, ahead)`: outside of the left and of the
    /// right trail, their hands on its end.
    pub push: [Vec2; 2],
}

/// How crew weapon `kind` gets about; `None` for anything else.
pub(crate) fn haul_of(kind: UnitArtKind) -> Option<Haul> {
    use UnitArtKind as K;
    let wheels = |axle: (f32, f32), trail_z: f32, lift: f32, push: [(f32, f32); 2]| {
        Haul::Wheels(Carriage { axle: axle.into(), trail_z, lift, push: push.map(Vec2::from) })
    };
    Some(match kind {
        // Of `crew/run_tense` in the `.rga` of the le.IG 18: where the gunner's and the loader's
        // hips are, and how far the carriage tips.
        K::OkwLeIg18 => wheels((0.42, 0.38), -1.58, 0.42, [(0.57, -1.31), (-0.63, -1.37)]),
        // Its trail is a long one.
        K::UsfPackHowitzer => wheels((0.36, 0.22), -2.90, 0.26, [(0.62, -2.40), (-0.68, -2.46)]),
        // Pushed by the muzzle of its tube, which lies back over the axle with the plate in the
        // air (`mortar_120mm_run_forward`).
        K::SovietMortar => wheels((0.37, 0.0), 0.60, -0.93, [(0.46, -2.0), (-0.52, -2.0)]),
        // The low Soviet guns roll on the wheels of their mounts (`maxim_run_tense`).
        K::SovietHmgGun | K::SovietDshk => {
            wheels((0.16, 1.03), -0.10, 0.36, [(0.44, -0.66), (-0.50, -0.66)])
        }
        K::OkwAtGun => wheels((0.40, 0.44), -1.35, 0.42, [(0.60, -1.24), (-0.66, -1.30)]),
        // The big guns' trails are spread. Their ends, 0.8 to 1.0 m from the middle, are in the
        // hands of a man who stands 0.33 m (the loader: 0.43 m) outside of them in
        // `unhitch/positioning/motion/forward2`.
        K::GermanAtGun => wheels((0.41, 0.31), -3.10, AT_GUN_TRAIL_LIFT_RAD, [(1.18, -2.80), (-1.28, -2.80)]),
        K::SovietAtGun => wheels((0.41, 0.31), -3.35, AT_GUN_TRAIL_LIFT_RAD, [(1.04, -3.05), (-1.14, -3.05)]),
        K::UsfAtGun | K::BritishAtGun => {
            wheels((0.41, 0.31), -2.95, AT_GUN_TRAIL_LIFT_RAD, [(1.28, -2.65), (-1.38, -2.65)])
        }
        K::GermanHmgGun | K::OkwHmgGun | K::BritishHmgGun | K::UsfHmgGun => Haul::Arms,
        K::GermanMortar | K::SovietMortar82 | K::UsfMortar81 => Haul::Arms,
        _ => return None,
    })
}

/// How `sq`'s crew weapon gets about.
pub(crate) fn haul(sq: &Squad) -> Option<Haul> {
    units::squad_crew_weapon_kind(sq).and_then(haul_of)
}

/// Whether `sq`'s crew is pushing a gun along on its wheels right now.
pub(crate) fn wheeled_gun_pushed(sq: &Squad) -> bool {
    sq.models > 0
        && sq.cur_speed > 0.25
        && crate::crew_weapon_carried(sq)
        && matches!(haul(sq), Some(Haul::Wheels(_)))
}

/// Where crewman `slot` goes while the gun, its origin at `gun`, is pushed along `yaw`: the
/// first two at the left and the right trail, the next behind them, the others beside it.
pub(crate) fn push_spot(kind: UnitArtKind, gun: Vec2, yaw: f32, scale: f32, slot: usize) -> Option<Vec2> {
    let Some(Haul::Wheels(c)) = haul_of(kind) else {
        return None;
    };
    let hands = c.push[0] * scale;
    let local = match slot {
        0 | 1 => c.push[slot] * scale,
        2 => Vec2::new(0.0, hands.y.min(c.trail_z * scale) - 1.1),
        3 => Vec2::new(1.55, c.axle.y * scale - 0.5),
        4 => Vec2::new(-1.55, c.axle.y * scale - 0.5),
        _ => return None,
    };
    Some(gun + crate::team_weapon_phase::body_to_world(local, yaw))
}

/// What crewman `slot` plays while he pushes `sq`'s gun: the first two have a trail each in both
/// hands, their rifles on their backs.
pub(crate) fn haul_clip(sq: &Squad, slot: usize) -> Option<SoldierClipId> {
    use SoldierClipId as C;
    if slot > 1 || !wheeled_gun_pushed(sq) {
        return None;
    }
    let big = matches!(
        units::squad_crew_weapon_kind(sq)?,
        UnitArtKind::GermanAtGun | UnitArtKind::SovietAtGun | UnitArtKind::UsfAtGun | UnitArtKind::BritishAtGun
    );
    Some(match (big, slot) {
        (true, 0) => C::HaulLeft,
        (true, _) => C::HaulRight,
        (false, 0) => C::HaulLightLeft,
        (false, _) => C::HaulLightRight,
    })
}

/// Which parts of a gun touch the ground: `z` of the front ones, `z` of the rear ones, and half
/// the distance between left and right.
fn feet(kind: Option<UnitArtKind>) -> (f32, f32, f32) {
    use UnitArtKind as K;
    match kind.map(|k| (k, haul_of(k))) {
        Some((_, Some(Haul::Wheels(c)))) if c.axle.y > c.trail_z => (c.axle.y, c.trail_z, 0.6),
        Some((_, Some(Haul::Wheels(c)))) => (c.trail_z, c.axle.y, 0.5),
        Some((K::GermanHmgGun | K::OkwHmgGun | K::BritishHmgGun, _)) => (1.45, 0.18, 0.35),
        Some((K::UsfHmgGun, _)) => (1.38, 0.0, 0.35),
        _ => (0.45, -0.45, 0.4),
    }
}

/// The steepest slope a gun is drawn on (rad).
const MAX_GUN_TILT: f32 = 0.42;

/// How a gun stands on the ground: the height of its origin, how far its rear is higher than its
/// front (a turn about `x`) and its left than its right (about `z`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Footing {
    pub y: f32,
    pub pitch: f32,
    pub roll: f32,
}

/// [`Footing`] of gun `kind`, `scale` times its model's size, at `at` along `yaw`, over the
/// drawn `ground`.
pub(crate) fn footing(
    kind: Option<UnitArtKind>,
    at: Vec2,
    yaw: f32,
    scale: f32,
    ground: impl Fn(Vec2) -> f32,
) -> Footing {
    let (front, rear, half) = feet(kind);
    let (front, rear) = (front * scale, rear * scale);
    let height = |left: f32, ahead: f32| ground(at + crate::team_weapon_phase::body_to_world(Vec2::new(left, ahead), yaw));
    let (f, r) = (height(0.0, front), height(0.0, rear));
    let slope = (r - f) / (front - rear).max(0.1);
    let sides = (height(half, front) - height(-half, front)) / (2.0 * half);
    let pitch = slope.atan().clamp(-MAX_GUN_TILT, MAX_GUN_TILT);
    // The front feet are what stands firm: the wheels of a gun, the first leg of a tripod.
    Footing { y: f + front * pitch.sin(), pitch, roll: sides.atan().clamp(-MAX_GUN_TILT, MAX_GUN_TILT) }
}

/// The way a crew's gun is turned, eased.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GunStance {
    /// Heading, slope and how far its trails are up.
    turned: Option<(Quat, f32, f32, f32)>,
    /// What tipping it about its axle added to its place in the last frame.
    pub applied: Vec3,
}

impl GunStance {
    /// Turn towards `yaw` on `footing`, tipped by `lift` about `axle` (height, `z`; metres), in
    /// `dt` seconds: the rotation, with the shift that keeps the axle where it is in `applied`.
    pub fn turn(&mut self, shown: Quat, yaw: f32, footing: Footing, lift: f32, axle: Vec2, dt: f32) -> Quat {
        let want = Quat::from_rotation_y(yaw);
        // A gun drawn for the first time stands as it should but for its heading, which it takes
        // over from the node.
        let (q, pitch, roll, up) = self.turned.unwrap_or((shown, footing.pitch, footing.roll, lift));
        let ease = |a: f32, b: f32, rate: f32| a + (b - a) * frame_rate_blend(rate, dt);
        let q = q.slerp(want, frame_rate_blend(0.30, dt));
        let (pitch, roll) = (ease(pitch, footing.pitch, 0.25), ease(roll, footing.roll, 0.25));
        let up = ease(up, lift, 0.12);
        self.turned = Some((q, pitch, roll, up));
        let base = q * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(roll);
        let tip = Quat::from_rotation_x(up);
        let axle = Vec3::new(0.0, axle.x, axle.y);
        self.applied = base * (axle - tip * axle);
        base * tip
    }
}

// ---------------------------------------------------------------------------------------
// The folded gun
// ---------------------------------------------------------------------------------------

/// Whether strip `name` of a team weapon's `.rgm` belongs to its folded copy: the one its crew
/// carries (`Carried_*`, `*_carried`, `*_Carried01`) or, of a mortar, drops (`*_abandonDrop`,
/// `*_abandon_dropped`).
pub(crate) fn is_folded_strip(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    // The M1's second barrel lies exactly in the first.
    (l.contains("carried") && l != "geo_81mm_carried02") || is_dropped_strip(&l)
}

/// A mortar's copy that lies on the ground once its crew is gone.
pub(crate) fn is_dropped_strip(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("abandondrop") || l.contains("abandon_drop")
}

/// The folded copy in the `.rgm` of a gun that is carried.
pub(crate) fn read_folded(kind: UnitArtKind, bytes: &[u8]) -> Option<Vec<RgmSubmesh>> {
    if haul_of(kind) != Some(Haul::Arms) {
        return None;
    }
    let model = RgmModel::parse_with_strip_filter(bytes, is_folded_strip).ok()?;
    let subs: Vec<_> = model.submeshes.into_iter().filter(|s| s.indices.len() >= 3).collect();
    (!subs.is_empty()).then_some(subs)
}

/// One drawn part of a folded gun.
pub(crate) type FoldedPart = (Handle<Mesh>, Handle<StandardMaterial>);

/// Put a folded gun on the card. `material` gives the material of a name, and whether it is
/// normal-mapped.
pub(crate) fn upload_folded(
    subs: Vec<RgmSubmesh>,
    meshes: &mut Assets<Mesh>,
    material: impl Fn(&str) -> (Handle<StandardMaterial>, bool),
) -> Vec<FoldedPart> {
    subs.into_iter()
        .map(|sub| {
            let (mat, mapped) = material(&sub.material_name);
            let pivot = Vec3::from_array(sub.pivot);
            let at: Vec<[f32; 3]> = sub.positions.iter().map(|p| (Vec3::from_array(*p) + pivot).to_array()).collect();
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, at);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, sub.normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sub.uvs);
            mesh.insert_indices(Indices::U32(sub.indices));
            if mapped {
                units::add_tangents(&mut mesh);
            }
            (meshes.add(mesh), mat)
        })
        .collect()
}

/// The gun in its gunner's arms, a child of the squad's root like he is.
#[derive(Component)]
pub(crate) struct CarriedGun {
    pub squad_id: SquadId,
    kind: UnitArtKind,
    /// The size the set-up gun is drawn at.
    scale: f32,
    /// How far up it is from where he took it (0) into his arms (1).
    up: Option<f32>,
    /// Where he took it, from where he stands: before his feet, or on its mount.
    from: Option<Transform>,
}

impl CarriedGun {
    pub fn new(squad_id: SquadId, kind: UnitArtKind, scale: f32) -> Self {
        Self { squad_id, kind, scale, up: None, from: None }
    }
}

/// Spawn the folded `gun_kind` of squad `id` under `root`, hidden until it is picked up.
pub(crate) fn spawn_folded(
    commands: &mut Commands,
    lib: &UnitRenderLibrary,
    root: Entity,
    id: SquadId,
    (gun_kind, scale): (UnitArtKind, f32),
) {
    if haul_of(gun_kind) != Some(Haul::Arms) {
        return;
    }
    let Some(parts) = lib.folded.get(&gun_kind).or_else(|| lib.parts.get(&gun_kind)) else {
        return;
    };
    let node = commands
        .spawn((Transform::default(), Visibility::Hidden, CarriedGun::new(id, gun_kind, scale)))
        .with_children(|gun| {
            for (mesh, material) in parts {
                gun.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
            }
        })
        .id();
    commands.entity(root).add_child(node);
}

/// The middle of the folded gun in its own model (m).
fn folded_middle(kind: UnitArtKind) -> Vec3 {
    use UnitArtKind as K;
    match kind {
        K::UsfHmgGun => Vec3::new(0.0, 0.28, 0.90),
        K::GermanMortar | K::SovietMortar82 | K::UsfMortar81 => Vec3::new(0.0, 0.13, 0.20),
        _ => Vec3::new(0.05, 0.22, 0.50),
    }
}

/// Where the ribs of a man running with a gun in his arms are from his feet: retail's sprint, the
/// back and arms of its carrying pose, bent by [`CARRY_LEAN_RAD`]. Of the men who have no
/// skeleton to ask.
pub(crate) const RIBS: Transform = Transform {
    translation: Vec3::new(0.079, 1.393, 0.380),
    rotation: Quat::from_xyzw(0.001, 0.450, 0.882, 0.141),
    scale: Vec3::ONE,
};
/// His palms then: the left one low before him, the right one at his shoulder.
const PALMS: [Vec3; 2] = [Vec3::new(-0.07, 0.98, 0.60), Vec3::new(-0.24, 1.49, 0.49)];
/// How far he bends forward under it (rad).
pub(crate) const CARRY_LEAN_RAD: f32 = 0.30;

/// Gun `kind` from the ribs of the man who carries it.
pub(crate) fn in_his_arms(kind: UnitArtKind, scale: f32) -> Transform {
    use UnitArtKind as K;
    match kind {
        // `carried_hmg_gun_bone` in `mobile/stand/fast/poses/weapon_pose_01`.
        K::GermanHmgGun | K::OkwHmgGun | K::BritishHmgGun => Transform {
            translation: Vec3::new(0.49461, 0.63974, -0.24570),
            rotation: Quat::from_xyzw(0.22478, -0.36839, 0.65595, 0.61927),
            scale: Vec3::splat(scale),
        },
        // `m1910_rig_root` in its `run_forward`, his hands further up on it: retail has its
        // muzzle 2.5 m up in the air.
        K::UsfHmgGun => {
            let rotation = Quat::from_xyzw(0.45286, -0.23034, 0.57180, 0.64414);
            let slid = rotation * Vec3::Z * 0.34;
            let translation = Vec3::new(0.33425, 0.85828, -0.33393) - slid;
            Transform { translation, rotation, scale: Vec3::splat(scale) }
        }
        // Retail's mortarmen have the tube on the left shoulder, level with their eyes, from
        // where it reads as floating over them. Here it lies in both hands like the others.
        _ => {
            let [low, high] = PALMS;
            let muzzle = (high - low).normalize();
            let top = Vec3::Z.reject_from_normalized(muzzle).normalize();
            let rotation = Quat::from_mat3(&Mat3::from_cols(top.cross(muzzle), top, muzzle));
            let middle = (low + high) * 0.5;
            let held = Transform {
                translation: middle - rotation * folded_middle(kind) * scale,
                rotation,
                scale: Vec3::splat(scale),
            };
            let ribs = Transform { translation: RIBS.translation, rotation: RIBS.rotation.normalize(), scale: Vec3::ONE };
            Transform::from_matrix(ribs.compute_matrix().inverse() * held.compute_matrix())
        }
    }
}

/// The gun on the ground before a man who takes it apart, puts it together or lies flat.
pub(crate) fn at_his_feet(kind: UnitArtKind, scale: f32) -> Transform {
    let middle = folded_middle(kind) * scale;
    Transform::from_xyz(-middle.x, 0.02, 0.95 - middle.z).with_scale(Vec3::splat(scale))
}

/// Whether `sq`'s gun is folded: from the moment its crew has taken it down until it stands
/// again.
pub(crate) fn folded(sq: &Squad) -> bool {
    if haul(sq) != Some(Haul::Arms) || sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
        return false;
    }
    match team_weapon_phase(sq) {
        Phase::SetUp | Phase::TearingDown => false,
        Phase::SettingUp => sq.setup_progress < anim::HMG_PLANTED_PROGRESS,
        Phase::Mobile => true,
    }
}

/// Whether crewman `slot` of `sq` has the folded gun in his arms: on his feet, and not busy
/// setting it up.
pub(crate) fn in_arms(sq: &Squad, slot: usize) -> bool {
    slot == 0
        && folded(sq)
        && team_weapon_phase(sq) != Phase::SettingUp
        && !anim::soldier_is_prone(crate::crew_body_suppression(sq, 0))
}

/// Seconds from the ground into his arms, and back.
const PICK_UP_SECS: f32 = 0.35;

/// Show each crew's gun either set up or folded, and keep the folded one in its gunner's arms
/// (or, while he works on it or lies down, on the ground before him). After his joints are
/// posed: it hangs on them.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_carried_guns(
    time: Res<Time>,
    sim: Res<SimResource>,
    lib: Option<Res<UnitRenderLibrary>>,
    mut guns: Query<(&HmgGunVisual, &Transform, &mut Visibility), Without<CarriedGun>>,
    mut folded_guns: Query<
        (&mut CarriedGun, &mut Transform, &mut Visibility),
        (Without<HmgGunVisual>, Without<SquadMemberVisual>, Without<SquadVisual>, Without<SkeletonJoint>),
    >,
    men: Query<(&SquadMemberVisual, &Transform, Option<&SoldierSkeletonRoot>), Without<HmgGunVisual>>,
    joints: Query<&Transform, With<SkeletonJoint>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    // On the ground the gun lies the way he faces; in his arms it leans with him.
    let upright = |man: &Transform| {
        let yaw = man.rotation.to_euler(EulerRot::YXZ).0;
        Transform::from_translation(man.translation).with_rotation(Quat::from_rotation_y(yaw))
    };
    // Of each folded gun, where its gunner stands and where his ribs are from there.
    let mut carried = std::collections::HashMap::<SquadId, Option<(Transform, Transform)>>::new();
    for (gun, ..) in &folded_guns {
        if sim.world.squads.get(&gun.squad_id).is_some_and(|sq| sq.models > 0 && folded(sq)) {
            carried.insert(gun.squad_id, None);
        }
    }
    // The guns that are being taken down, their gunners, and where they stand from them.
    let mut taken = std::collections::HashMap::<SquadId, Option<Transform>>::new();
    for (gun, ..) in &folded_guns {
        if sim.world.squads.get(&gun.squad_id).is_some_and(|sq| pack_progress(sq, 1.0).is_some()) {
            taken.insert(gun.squad_id, None);
        }
    }
    if !(carried.is_empty() && taken.is_empty()) {
        for (man, tf, body) in &men {
            if man.slot_index == 0
                && let Some(gunner) = carried.get_mut(&man.squad_id)
            {
                let ribs = body.and_then(|body| {
                    let skeleton = lib.as_deref()?.skeletons.get(&body.art_kind)?;
                    let place = |j| joints.get(j).ok();
                    anim::joint_in_body(skeleton, &body.joint_entities, place, "metarig_ribcage")
                });
                *gunner = Some((*tf, ribs.unwrap_or(RIBS)));
            }
            if man.slot_index == 0
                && let Some(from) = taken.get_mut(&man.squad_id)
            {
                *from = Some(upright(tf));
            }
        }
    }
    for (gun, stands, mut shown) in &mut guns {
        if let Some(Some(place)) = taken.get_mut(&gun.squad_id) {
            *place = Transform::from_matrix(place.compute_matrix().inverse() * stands.compute_matrix());
        }
        let up = !carried.contains_key(&gun.squad_id);
        shown.set_if_neq(if up { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (mut gun, mut tf, mut shown) in &mut folded_guns {
        let (Some(Some((gunner, ribs))), Some(sq)) =
            (carried.get(&gun.squad_id), sim.world.squads.get(&gun.squad_id))
        else {
            // It goes up into his arms from where they took it down.
            let taken = taken.get(&gun.squad_id).copied().flatten();
            gun.up = taken.map(|_| 0.0);
            gun.from = taken.map(|stands| {
                let packed = lib.as_deref().and_then(|lib| lib.packed.get(&gun.kind));
                packed.map_or(stands, |packed| stands * packed.cut.folded_copy)
            });
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let (kind, scale) = (gun.kind, gun.scale);
        let goal = if in_arms(sq, 0) { 1.0 } else { 0.0 };
        let up = gun.up.unwrap_or(goal);
        let up = up + (goal - up).clamp(-dt / PICK_UP_SECS, dt / PICK_UP_SECS);
        gun.up = Some(up);
        if up >= 1.0 {
            // Next time it goes down to the ground.
            gun.from = None;
        }
        let down = upright(gunner) * gun.from.unwrap_or_else(|| at_his_feet(kind, scale));
        let held = *gunner * *ribs * in_his_arms(kind, scale);
        let near = up * up * (3.0 - 2.0 * up);
        *tf = Transform {
            translation: down.translation.lerp(held.translation, near),
            rotation: down.rotation.slerp(held.rotation, near),
            scale: Vec3::splat(scale),
        };
        shown.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::m44_lane_b_input_tests::{squad_at, world};
    use crate::soldier_film_tests::Stage;
    use poz2_sim::SquadRole;

    const CARRIED: [UnitArtKind; 7] = [
        UnitArtKind::GermanHmgGun,
        UnitArtKind::OkwHmgGun,
        UnitArtKind::BritishHmgGun,
        UnitArtKind::UsfHmgGun,
        UnitArtKind::GermanMortar,
        UnitArtKind::SovietMortar82,
        UnitArtKind::UsfMortar81,
    ];
    const WHEELED: [UnitArtKind; 10] = [
        UnitArtKind::OkwLeIg18,
        UnitArtKind::UsfPackHowitzer,
        UnitArtKind::SovietMortar,
        UnitArtKind::SovietHmgGun,
        UnitArtKind::SovietDshk,
        UnitArtKind::OkwAtGun,
        UnitArtKind::GermanAtGun,
        UnitArtKind::SovietAtGun,
        UnitArtKind::UsfAtGun,
        UnitArtKind::BritishAtGun,
    ];

    #[test]
    fn every_crew_weapon_is_either_pushed_or_shouldered() {
        assert!(CARRIED.iter().all(|k| haul_of(*k) == Some(Haul::Arms)));
        assert!(WHEELED.iter().all(|k| matches!(haul_of(*k), Some(Haul::Wheels(_)))));
        assert_eq!(haul_of(UnitArtKind::SovietTank), None);
    }

    #[test]
    fn two_men_push_a_gun_at_its_left_and_right_trail() {
        for kind in WHEELED {
            for yaw in [0.0f32, 1.1, -2.4] {
                let gun = Vec2::new(12.0, -7.0);
                let (ahead, left) = (Vec2::new(yaw.sin(), yaw.cos()), Vec2::new(yaw.cos(), -yaw.sin()));
                let spot = |slot| push_spot(kind, gun, yaw, 1.15, slot).unwrap() - gun;
                let sides = [spot(0).dot(left), spot(1).dot(left)];
                assert!(sides[0] * sides[1] < 0.0, "{kind:?}: one on each side: {sides:?}");
                assert!(sides.iter().all(|s| (0.4..1.7).contains(&s.abs())), "{kind:?}: {sides:?}");
                assert!((0..2).all(|i| spot(i).dot(ahead) < -0.5), "{kind:?}: behind the wheels");
                assert!(spot(2).dot(ahead) < spot(0).dot(ahead) - 0.8, "{kind:?}: the third man behind them");
                assert!(spot(3).dot(left) > 1.2 && spot(4).dot(left) < -1.2, "{kind:?}: the others beside it");
                assert_eq!(push_spot(kind, gun, yaw, 1.15, 5), None);
            }
        }
        assert_eq!(push_spot(UnitArtKind::GermanHmgGun, Vec2::ZERO, 0.0, 1.0, 0), None);
    }

    #[test]
    fn a_gun_touches_a_slope_with_all_its_feet() {
        // Rising to the north, and a little to the east.
        let ground = |p: Vec2| 3.0 + 0.22 * p.y + 0.08 * p.x;
        for kind in CARRIED.into_iter().chain(WHEELED) {
            for yaw in [0.0f32, 0.9, 3.0] {
                let at = Vec2::new(5.0, 9.0);
                let f = footing(Some(kind), at, yaw, 1.15, ground);
                let mut stance = GunStance::default();
                let turned = stance.turn(Quat::from_rotation_y(yaw), yaw, f, 0.0, Vec2::ZERO, 0.016);
                assert_eq!(stance.applied, Vec3::ZERO);
                let (front, rear, half) = feet(Some(kind));
                for foot in [(0.0, front), (half, front), (-half, front), (0.0, rear)] {
                    let p = Vec3::new(at.x, f.y, at.y) + turned * Vec3::new(foot.0 * 1.15, 0.0, foot.1 * 1.15);
                    let off = p.y - ground(Vec2::new(p.x, p.z));
                    assert!(off.abs() < 0.04, "{kind:?} yaw {yaw}: foot {foot:?} is {off} m off the ground");
                }
            }
        }
        assert_eq!(footing(None, Vec2::ZERO, 0.4, 1.0, |_| 2.5), Footing { y: 2.5, pitch: 0.0, roll: 0.0 });
    }

    #[test]
    fn lifting_the_trail_leaves_the_wheels_where_they_are() {
        for kind in WHEELED {
            let Some(Haul::Wheels(c)) = haul_of(kind) else { unreachable!() };
            let f = Footing { y: 0.0, pitch: 0.1, roll: -0.05 };
            let mut stance = GunStance::default();
            let axle = Vec3::new(0.0, c.axle.x, c.axle.y);
            let (mut before, mut trail) = (None, 0.0);
            for k in 0..240 {
                let lift = if k < 60 { 0.0 } else { c.lift };
                let turned = stance.turn(Quat::from_rotation_y(0.7), 0.7, f, lift, c.axle, 1.0 / 60.0);
                let hub = stance.applied + turned * axle;
                assert!(hub.distance(*before.get_or_insert(hub)) < 1e-3, "{kind:?}: the axle moved");
                let foot = (stance.applied + turned * Vec3::new(0.0, 0.0, c.trail_z)).y;
                if k == 59 {
                    trail = foot;
                } else if k == 239 {
                    assert!(foot > trail + 0.2, "{kind:?}: trail {trail} -> {foot}");
                }
            }
        }
    }

    #[test]
    fn a_folded_gun_is_held_across_the_chest_no_higher_than_it() {
        for kind in CARRIED {
            let t = RIBS * in_his_arms(kind, 1.0);
            let middle = t.transform_point(folded_middle(kind));
            assert!((0.9..1.4).contains(&middle.y), "{kind:?}: {middle}");
            assert!(middle.x.abs() < 0.35 && (0.3..0.8).contains(&middle.z), "{kind:?}: before him: {middle}");
            // The barrel goes through the space between his hands.
            let muzzle = t.rotation * Vec3::Z;
            for palm in PALMS {
                let off = (palm - middle).reject_from_normalized(muzzle.normalize());
                assert!(off.length() < 0.30, "{kind:?}: a hand is {} m off", off.length());
            }
        }
    }

    #[test]
    fn folded_strips_are_told_from_standing_ones() {
        for name in [
            "Carried_AX_MG42",
            "GEO_vickers_carried",
            "GEO_81mm_Carried01",
            "AX_Granatwerfer34_81mm_Mortar_legs_abandonDrop",
            "GEO_leg_left001_abandon_dropped",
        ] {
            assert!(is_folded_strip(name), "{name}");
        }
        for name in ["AX_MG42", "GEO_vickers_hmg", "GEO_81mm_Carried02", "GEO_barrel"] {
            assert!(!is_folded_strip(name), "{name}");
        }
    }

    #[test]
    fn live_folded_guns_are_whole_and_no_standing_mortar_has_one_in_it() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mounts");
        let targets = CARRIED.into_iter().filter_map(|k| units::retail_rgm_of(k).map(|p| (k, p)));
        let art = units::PreloadedUnitArt::load_targets(&vfs, targets);
        for kind in CARRIED {
            let drawn = |subs: &[RgmSubmesh]| {
                let (mut lo, mut hi, mut n) = (Vec3::MAX, Vec3::MIN, 0);
                for s in subs {
                    n += s.indices.len() / 3;
                    for i in &s.indices {
                        let p = Vec3::from_array(s.positions[*i as usize]) + Vec3::from_array(s.pivot);
                        (lo, hi) = (lo.min(p), hi.max(p));
                    }
                }
                (lo, hi, n)
            };
            let whole = drawn(&art.models[&kind].submeshes);
            let folded = match art.folded.get(&kind) {
                Some(subs) => drawn(subs),
                None => {
                    assert_eq!(kind, UnitArtKind::UsfHmgGun, "{kind:?} has a folded copy");
                    whole
                }
            };
            assert!(folded.2 > 300 && folded.1.y - folded.0.y < 0.8, "{kind:?}: {folded:?}");
            let off = (folded.0 + folded.1) * 0.5 - folded_middle(kind);
            assert!(off.length() < 0.35, "{kind:?}: its middle is {off} from where it is held");
            // In his arms: nothing of it trails on the ground or towers over him.
            let t = RIBS * in_his_arms(kind, 1.0);
            for s in art.folded.get(&kind).unwrap_or(&art.models[&kind].submeshes) {
                for i in &s.indices {
                    let p = t.transform_point(Vec3::from_array(s.positions[*i as usize]) + Vec3::from_array(s.pivot));
                    assert!(p.y > 0.2 && p.y < 2.4 && p.z > -0.1, "{kind:?}: {p}");
                }
            }
            let names: Vec<&str> = art.models[&kind].submeshes.iter().map(|s| s.name.as_str()).collect();
            assert!(!names.iter().any(|n| is_dropped_strip(n)), "{kind:?}: {names:?}");
        }
        // The GrW 34 counted twice as many triangles with the dropped one in it.
        let grw: usize = art.models[&UnitArtKind::GermanMortar].submeshes.iter().map(|s| s.indices.len() / 3).sum();
        assert!(grw < 700, "{grw}");
    }

    /// A crew of `retail` that marches north for a while and stops.
    fn crew(role: SquadRole, retail: &str) -> Stage {
        let mut w = world();
        let id = squad_at(&mut w, 0, role, 0.0, -20.0);
        w.squads.get_mut(&id).unwrap().retail_squad = retail.into();
        w.squads.retain(|k, _| *k == id);
        let mut stage = Stage::new(w, id);
        stage.draw.add_systems(sync_carried_guns.after(crate::sync_corpses_and_gore));
        stage
    }

    fn squad(stage: &mut Stage) -> Squad {
        let id = stage.id;
        stage.sim().world.squads[&id].clone()
    }

    /// Where the set-up gun is over the ground and whether it shows, and the folded one.
    fn guns(stage: &mut Stage) -> ((f32, bool), Option<(Transform, bool)>) {
        let up = stage
            .world
            .query::<(&HmgGunVisual, &Transform, &Visibility)>()
            .iter(&stage.world)
            .map(|(_, t, v)| (t.translation.y, *v != Visibility::Hidden))
            .next()
            .expect("a gun");
        let folded = stage
            .world
            .query::<(&CarriedGun, &Transform, &Visibility)>()
            .iter(&stage.world)
            .map(|(_, t, v)| (*t, *v != Visibility::Hidden))
            .next();
        (up, folded)
    }

    #[test]
    fn a_machine_gun_is_folded_on_the_march_and_stands_on_the_ground_when_set_up() {
        for (role, retail) in [
            (SquadRole::MachineGun, "mg42_heavy_machine_gun_squad_mp"),
            (SquadRole::MachineGun, "m2hb_hmg_squad_mp"),
            (SquadRole::Mortar, "mortar_team_81mm_mp"),
        ] {
            let mut stage = crew(role, retail);
            stage.walk_to(0.0, 30.0);
            stage.roll(6.0, 60.0);
            let ((_, standing), folded) = guns(&mut stage);
            let (at, shown) = folded.expect("a folded gun");
            assert!(shown && !standing, "{retail}: folded on the march");
            let sq = squad(&mut stage);
            assert!(sq.cur_speed > 0.5, "{retail}: walks");
            let middle = at.transform_point(folded_middle(units::squad_crew_weapon_kind(&sq).unwrap()));
            assert!((0.9..1.4).contains(&middle.y), "{retail}: in his arms: {middle}");
            stage.roll(40.0, 30.0);
            let ((y, standing), folded) = guns(&mut stage);
            assert!(squad(&mut stage).is_deployed(), "{retail}: set up");
            assert!(standing && !folded.unwrap().1, "{retail}: set up");
            assert!(y.abs() < 0.02, "{retail}: {y} m over the ground");
        }
    }

    #[test]
    fn a_gun_on_wheels_rolls_on_the_ground_with_two_men_at_its_trails() {
        for (role, retail) in [
            (SquadRole::Mortar, "le_ig_18_inf_support_gun_squad_mp"),
            (SquadRole::Mortar, "m1_75mm_pack_howitzer_squad_mp"),
            (SquadRole::AtGun, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"),
            (SquadRole::AtGun, "pak40_75mm_at_gun_squad_mp"),
            (SquadRole::MachineGun, "m1910_maxim_heavy_machine_gun_squad_mp"),
        ] {
            let mut stage = crew(role, retail);
            stage.walk_to(0.0, 60.0);
            stage.roll(9.0, 60.0);
            let sq = squad(&mut stage);
            let kind = units::squad_crew_weapon_kind(&sq).unwrap();
            assert!(wheeled_gun_pushed(&sq), "{retail}: on the move");
            let Some(Haul::Wheels(c)) = haul_of(kind) else { panic!("{retail}: {kind:?}") };
            let (t, scale) = stage
                .world
                .query::<(&HmgGunVisual, &Transform)>()
                .iter(&stage.world)
                .map(|(_, t)| (*t, t.scale.x))
                .next()
                .unwrap();
            // The rim of the wheel right under the axle is on the ground.
            let rim = t.transform_point(Vec3::new(0.0, c.axle.x, c.axle.y)).y - c.axle.x * scale;
            assert!(rim.abs() < 0.03, "{retail}: wheels {rim} m off the ground");
            assert!(guns(&mut stage).1.is_none_or(|(_, shown)| !shown), "{retail}: nothing on a shoulder");
            let (gun, yaw) = stage.film.last().unwrap().gun.unwrap();
            let left = Vec2::new(yaw.cos(), -yaw.sin());
            let sides = [0, 1].map(|slot| (stage.man(slot).at - gun).dot(left));
            assert!(sides[0] * sides[1] < 0.0 && sides.iter().all(|s| s.abs() > 0.15), "{retail}: one man at each trail: {sides:?}");
        }
    }

    /// Every corner of the drawn meshes under `node`, on the map, three to a triangle.
    fn corners(stage: &Stage, node: Entity, at: Mat4) -> Vec<Vec3> {
        let world = &stage.world;
        let mut out = Vec::new();
        let mut nodes = vec![(node, at)];
        while let Some((node, at)) = nodes.pop() {
            if let Some(mesh) = world.get::<Mesh3d>(node)
                && let Some(mesh) = world.resource::<Assets<Mesh>>().get(&mesh.0)
                && let Some(points) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|p| p.as_float3())
            {
                let corners = mesh.indices().unwrap().iter();
                out.extend(corners.map(|i| at.transform_point3(Vec3::from_array(points[i]))));
            }
            for child in world.get::<Children>(node).into_iter().flatten() {
                nodes.push((*child, at * world.get::<Transform>(*child).unwrap().compute_matrix()));
            }
        }
        out
    }

    /// Everything drawn of the crew's gun now, and the gunner's two palms.
    fn gun_and_hands(stage: &mut Stage) -> (Vec<Vec3>, [Vec3; 2]) {
        let id = stage.id;
        let root = stage
            .world
            .query::<(&SquadVisual, &Transform)>()
            .iter(&stage.world)
            .find(|(v, _)| v.squad_id == id)
            .map(|(_, t)| t.compute_matrix())
            .unwrap();
        type Any = Or<(With<HmgGunVisual>, With<CarriedGun>, With<crate::tripod_packing::PackingGun>)>;
        let shown: Vec<(Entity, Mat4)> = stage
            .world
            .query_filtered::<(Entity, &Transform, &Visibility), Any>()
            .iter(&stage.world)
            .filter(|(_, _, v)| **v != Visibility::Hidden)
            .map(|(e, t, _)| (e, root * t.compute_matrix()))
            .collect();
        assert_eq!(shown.len(), 1, "one gun, whole");
        let points = corners(stage, shown[0].0, shown[0].1);
        assert!(points.len() > 300);
        let gunner = stage
            .world
            .query::<(Entity, &SoldierSkeletonRoot)>()
            .iter(&stage.world)
            .find(|(_, s)| s.slot_index == 0)
            .map(|(e, s)| (e, s.art_kind))
            .unwrap();
        let limbs = &stage.film.last().unwrap().limbs[&gunner.0];
        let keys = &stage.world.resource::<UnitRenderLibrary>().skeletons[&gunner.1].bone_keys;
        let palm = |name: &str| limbs[keys.iter().position(|k| k == name).unwrap()];
        (points, [palm("metarig_larmpalm"), palm("metarig_rarmpalm")])
    }

    /// How far `hand` is from the edges of the triangles `points`.
    fn reach(points: &[Vec3], hand: Vec3) -> f32 {
        let edge = |a: Vec3, b: Vec3| {
            let on = (hand - a).dot(b - a) / (b - a).length_squared().max(1e-9);
            hand.distance(a.lerp(b, on.clamp(0.0, 1.0)))
        };
        let of = |[a, b, c]: &[Vec3; 3]| edge(*a, *b).min(edge(*b, *c)).min(edge(*c, *a));
        points.as_chunks::<3>().0.iter().map(of).fold(f32::MAX, f32::min)
    }

    /// A crew of `retail`, drawn with retail's art, set up at the origin and facing north.
    fn live_crew(vfs: &poz2_vfs::Vfs, role: SquadRole, retail: &str) -> Stage {
        let mut w = world();
        let id = squad_at(&mut w, 0, role, 0.0, 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = retail.into();
        sq.setup_progress = 1.0;
        w.squads.retain(|k, _| *k == id);
        let mut stage = Stage::live(vfs, w, id);
        stage.draw.add_systems(crate::sync_at_gun_rig.after(crate::sync_squad_visuals));
        stage.draw.add_systems(
            (sync_carried_guns, crate::tripod_packing::sync_packing_guns)
                .chain()
                .after(anim::animate_soldier_skeletons),
        );
        stage
    }

    fn vfs() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    fn man_clip(stage: &Stage, slot: usize) -> Option<SoldierClipId> {
        stage.man(slot).doing.base
    }

    const GUNS_CARRIED: [(SquadRole, &str); 5] = [
        (SquadRole::MachineGun, "mg42_heavy_machine_gun_squad_mp"),
        (SquadRole::MachineGun, "vickers_machine_gun_squad_mp"),
        (SquadRole::MachineGun, "m2hb_hmg_squad_mp"),
        (SquadRole::Mortar, "mortar_team_81mm_mp"),
        (SquadRole::Mortar, "m1_81mm_mortar_squad_mp"),
    ];

    #[test]
    fn live_a_carried_gun_stays_in_its_gunners_hands_at_a_walk_and_in_a_retreat() {
        let Some(vfs) = vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (role, retail) in GUNS_CARRIED {
            for flees in [false, true] {
                let mut stage = live_crew(&vfs, role, retail);
                stage.roll(0.5, 60.0);
                stage.walk_to(0.0, 90.0);
                stage.roll(4.0, 30.0);
                if flees {
                    let id = stage.id;
                    stage.sim().world.squads.get_mut(&id).unwrap().retreating = true;
                }
                stage.roll(1.0, 30.0);
                let mut bob = (f32::MAX, f32::MIN);
                for _ in 0..90 {
                    stage.frame(1.0 / 60.0);
                    let sq = squad(&mut stage);
                    assert!(sq.cur_speed > 1.0 && sq.retreating == flees, "{retail}: under way");
                    let (points, hands) = gun_and_hands(&mut stage);
                    let ground = stage.sim().world.height_at(points[0].x, points[0].z);
                    let middle = points.iter().sum::<Vec3>().y / points.len() as f32 - ground;
                    bob = (bob.0.min(middle), bob.1.max(middle));
                    let lowest = points.iter().map(|p| p.y).fold(f32::MAX, f32::min) - ground;
                    assert!(middle < 1.4 && lowest > 0.1, "{retail}: {middle} m up, down to {lowest}");
                    for hand in hands {
                        let off = reach(&points, hand);
                        assert!(off < 0.20, "{retail}, flees {flees}: {off} m from a hand");
                    }
                }
                assert!(bob.1 - bob.0 > 0.02, "{retail}: it goes up and down with him: {bob:?}");
                let doing = stage.man(0).doing;
                assert!(doing.slung && doing.arms == Some(SoldierClipId::CarryGun), "{retail}: {doing:?}");
            }
        }
    }

    #[test]
    fn live_a_crew_takes_its_gun_down_where_it_stands_before_it_turns_and_goes() {
        let Some(vfs) = vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (role, retail) in [
            (SquadRole::MachineGun, "mg42_heavy_machine_gun_squad_mp"),
            (SquadRole::MachineGun, "vickers_machine_gun_squad_mp"),
            (SquadRole::Mortar, "mortar_team_81mm_mp"),
            (SquadRole::AtGun, "pak40_75mm_at_gun_squad_mp"),
        ] {
            for flees in [false, true] {
                if flees && role == SquadRole::AtGun {
                    // A towed gun is not run away with.
                    continue;
                }
                let mut stage = live_crew(&vfs, role, retail);
                stage.roll(2.0, 60.0);
                let stood = stage.film.last().unwrap().gun.unwrap();
                let faced = [0, 1].map(|slot| stage.man(slot).yaw);
                let (up, _) = gun_and_hands(&mut stage);
                let top = |points: &[Vec3]| points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
                let id = stage.id;
                if flees {
                    stage.order(poz2_sim::SimCommand::Retreat { squad_id: id });
                } else {
                    stage.walk_to(-40.0, -40.0);
                }
                let (mut packed, mut worst) = (0.0, 0.0f32);
                loop {
                    stage.frame(1.0 / 60.0);
                    let sq = squad(&mut stage);
                    let Some(u) = pack_progress(&sq, 1.0) else {
                        if packed > 0.0 {
                            break;
                        }
                        assert!(stage.film.len() < 200, "{retail}, flees {flees}: it packs up: {} {:?}", sq.cur_speed, sq.target_pos);
                        continue;
                    };
                    packed += 1.0 / 60.0;
                    let (at, yaw) = stage.film.last().unwrap().gun.unwrap();
                    assert!(at.distance(stood.0) < 0.05, "{retail} at {u}: the gun is off by {}", at - stood.0);
                    let turned = |a: f32, b: f32| crate::wrap_pi(a - b).abs();
                    assert!(turned(yaw, stood.1) < 0.03, "{retail} at {u}: the gun turned from {} to {yaw}", stood.1);
                    for slot in [0, 1] {
                        let man = stage.man(slot);
                        assert!(turned(man.yaw, faced[slot]) < 0.05, "{retail} at {u}: man {slot} turned");
                        assert!(!man.running, "{retail} at {u}: man {slot} runs");
                        assert!(man.doing.slung, "{retail} at {u}: man {slot} has both hands on it: {:?}", man.doing);
                    }
                    let (points, hands) = gun_and_hands(&mut stage);
                    if u < 0.25 {
                        assert!((top(&points) - top(&up)).abs() < 0.12, "{retail} at {u}: it still stands");
                    }
                    if units::is_tripod_hmg(&sq) {
                        assert_eq!(man_clip(&stage, 0), Some(SoldierClipId::MgTripodTearDown));
                        assert_eq!(man_clip(&stage, 1), Some(SoldierClipId::MortarTearDown));
                        worst = worst.max(hands.map(|h| reach(&points, h)).into_iter().fold(0.0, f32::max));
                    }
                }
                assert!(packed > 0.8, "{retail}: {packed} s");
                assert!(worst < 0.35, "{retail}: a hand {worst} m from the gun");
                stage.roll(2.5, 60.0);
                let (_, yaw) = stage.film.last().unwrap().gun.unwrap();
                assert!(squad(&mut stage).cur_speed > 0.3, "{retail}: goes");
                assert!(crate::wrap_pi(yaw - stood.1).abs() > 0.5, "{retail}: and turns the way it goes: {yaw}");
            }
        }
    }

    #[test]
    fn live_the_men_at_the_trails_have_their_hands_on_them_and_their_rifles_on_their_backs() {
        let Some(vfs) = vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (role, retail) in [
            (SquadRole::AtGun, "pak40_75mm_at_gun_squad_mp"),
            (SquadRole::AtGun, "zis-3_76mm_field_gun_squad_mp"),
            (SquadRole::AtGun, "m1_57mm_at_gun_squad_mp"),
            (SquadRole::AtGun, "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp"),
            (SquadRole::Mortar, "le_ig_18_inf_support_gun_squad_mp"),
            (SquadRole::Mortar, "m1_75mm_pack_howitzer_squad_mp"),
        ] {
            let mut stage = live_crew(&vfs, role, retail);
            stage.walk_to(0.0, 90.0);
            stage.roll(9.0, 30.0);
            let sq = squad(&mut stage);
            assert!(wheeled_gun_pushed(&sq), "{retail}: on the move");
            let (points, hands) = gun_and_hands(&mut stage);
            let off = hands.map(|h| reach(&points, h));
            assert!(off[0].min(off[1]) < 0.20, "{retail}: his hands are {off:?} m off the trail");
            for slot in [0, 1] {
                let man = stage.man(slot);
                let clip = haul_clip(&sq, slot);
                assert!(clip.is_some() && man.doing.base == clip && man.doing.slung, "{retail}: {:?}", man.doing);
                assert!(crate::wrap_pi(man.yaw).abs() < 0.1, "{retail}: man {slot} faces the way they go");
            }
            for slot in 2..sq.models as usize {
                assert!(haul_clip(&sq, slot).is_none(), "{retail}: man {slot} goes along");
            }
            let id = stage.id;
            stage.sim().world.squads.get_mut(&id).unwrap().cur_speed = 0.0;
            assert_eq!(haul_clip(&squad(&mut stage), 0), None, "{retail}: nobody pushes a gun that stands");
        }
    }
}
