//! How a crew's weapon stands, rolls and is carried.
//!
//! A gun on wheels (AT guns, the le.IG 18, the Pack Howitzer, the 120 mm mortar, the Maxim and
//! the DShK) keeps its wheels on the ground whatever its crew does: on the move its trails come
//! up and two men push, one at each trail, the others behind and beside them. A gun on legs (the
//! MG42, the MG34, the Vickers, the M2HB and the tube mortars) goes over its gunner's right
//! shoulder, muzzle to the rear, as retail's `mobile/stand` poses have it. What he carries is the
//! folded copy that retail packs into the same `.rgm`; the M2HB has none and is carried whole.
//! Set down, every gun stands on the ground under its own feet, slope and all.

use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use poz2_art::{RgmModel, RgmSubmesh};
use poz2_sim::{Squad, SquadId};

use crate::at_gun::{AT_GUN_TRAIL_LIFT_RAD, at_gun_pusher_spot};
use crate::team_weapon_phase::TeamWeaponPhase as Phase;
use crate::units::{self, UnitArtKind, UnitRenderLibrary};
use crate::{HmgGunVisual, SimResource, SquadMemberVisual, SquadVisual, anim, frame_rate_blend};

/// How a crew weapon gets about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Haul {
    /// On its own wheels, pushed.
    Wheels(Carriage),
    /// Folded, on the gunner's shoulder.
    Shoulder,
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
    /// Where the two who push it stand, `(left, ahead)`; `None` for the big AT guns, whose
    /// places are [`at_gun_pusher_spot`]'s.
    pub push: Option<[Vec2; 2]>,
}

/// How crew weapon `kind` gets about; `None` for anything else.
pub(crate) fn haul_of(kind: UnitArtKind) -> Option<Haul> {
    use UnitArtKind as K;
    let wheels = |axle: (f32, f32), trail_z: f32, lift: f32, push: Option<[(f32, f32); 2]>| {
        Haul::Wheels(Carriage { axle: axle.into(), trail_z, lift, push: push.map(|p| p.map(Vec2::from)) })
    };
    Some(match kind {
        // Of `crew/walk_forward` in each gun's `.rga`: where the gunner's and the loader's hips
        // are, and how far the carriage tips.
        K::OkwLeIg18 => wheels((0.42, 0.38), -1.58, 0.42, Some([(0.62, -0.97), (-0.63, -0.97)])),
        K::UsfPackHowitzer => wheels((0.36, 0.22), -2.90, 0.26, Some([(0.72, -1.18), (-0.62, -1.18)])),
        // Pushed by the muzzle of its tube, which lies back over the axle with the plate in the
        // air (`mortar_120mm_run_forward`).
        K::SovietMortar => wheels((0.37, 0.0), 0.60, -0.93, Some([(0.34, -2.0), (-0.34, -2.0)])),
        // The low Soviet guns roll on the wheels of their mounts (`maxim_run_tense`).
        K::SovietHmgGun | K::SovietDshk => {
            wheels((0.16, 1.03), -0.10, 0.36, Some([(0.27, -0.66), (-0.27, -0.66)]))
        }
        K::OkwAtGun => wheels((0.40, 0.44), -1.35, 0.30, Some([(0.52, -1.20), (-0.52, -1.20)])),
        K::GermanAtGun | K::SovietAtGun | K::UsfAtGun | K::BritishAtGun => {
            wheels((0.41, 0.31), -3.10, AT_GUN_TRAIL_LIFT_RAD, None)
        }
        K::GermanHmgGun | K::OkwHmgGun | K::BritishHmgGun | K::UsfHmgGun => Haul::Shoulder,
        K::GermanMortar | K::SovietMortar82 | K::UsfMortar81 => Haul::Shoulder,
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
    if slot < 2 && c.push.is_none() {
        return at_gun_pusher_spot(gun, yaw, slot);
    }
    let hands = c.push.map_or(Vec2::new(0.45, -3.0), |p| p[0] * scale);
    let local = match slot {
        0 | 1 => c.push?[slot] * scale,
        2 => Vec2::new(0.0, hands.y.min(c.trail_z * scale) - 1.1),
        3 => Vec2::new(1.55, c.axle.y * scale - 0.5),
        4 => Vec2::new(-1.55, c.axle.y * scale - 0.5),
        _ => return None,
    };
    Some(gun + crate::team_weapon_phase::body_to_world(local, yaw))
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

/// The folded copy in the `.rgm` of a gun that goes over the shoulder.
pub(crate) fn read_folded(kind: UnitArtKind, bytes: &[u8]) -> Option<Vec<RgmSubmesh>> {
    if haul_of(kind) != Some(Haul::Shoulder) {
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

/// The gun on its gunner's shoulder, a child of the squad's root like he is.
#[derive(Component)]
pub(crate) struct ShoulderedGun {
    pub squad_id: SquadId,
    kind: UnitArtKind,
    /// The size the set-up gun is drawn at.
    scale: f32,
    /// Where it is from its gunner's feet, on its way to where it belongs.
    held: Option<Transform>,
}

impl ShoulderedGun {
    pub fn new(squad_id: SquadId, kind: UnitArtKind, scale: f32) -> Self {
        Self { squad_id, kind, scale, held: None }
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
    if haul_of(gun_kind) != Some(Haul::Shoulder) {
        return;
    }
    let Some(parts) = lib.folded.get(&gun_kind).or_else(|| lib.parts.get(&gun_kind)) else {
        return;
    };
    let node = commands
        .spawn((Transform::default(), Visibility::Hidden, ShoulderedGun::new(id, gun_kind, scale)))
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

/// Where the middle of the gun rides, from the gunner's feet: over his right shoulder and clear
/// of his head.
const ON_SHOULDER: Vec3 = Vec3::new(-0.38, 1.74, -0.10);
/// How far its muzzle, which points back, is above its butt (rad).
const SHOULDER_PITCH: f32 = 0.22;

/// The gun on the shoulder of a man on his feet: on its side, muzzle to the rear and a little
/// up, its legs away from his head.
pub(crate) fn on_shoulder(kind: UnitArtKind, scale: f32) -> Transform {
    let muzzle = Vec3::new(0.05, SHOULDER_PITCH.sin(), -SHOULDER_PITCH.cos()).normalize();
    // The model's up points to his head: the mount, its lower half, hangs outside.
    let top = Vec3::X.reject_from_normalized(muzzle).normalize();
    let rotation = Quat::from_mat3(&Mat3::from_cols(top.cross(muzzle), top, muzzle));
    Transform { translation: ON_SHOULDER - rotation * folded_middle(kind) * scale, rotation, scale: Vec3::splat(scale) }
}

/// The gun on the ground before a man who takes it apart, puts it together or lies flat.
pub(crate) fn at_his_feet(kind: UnitArtKind, scale: f32) -> Transform {
    let middle = folded_middle(kind) * scale;
    Transform::from_xyz(-middle.x, 0.02, 0.95 - middle.z).with_scale(Vec3::splat(scale))
}

/// Whether `sq`'s gun is folded: from the moment its crew takes it down until it stands again.
pub(crate) fn folded(sq: &Squad) -> bool {
    if haul(sq) != Some(Haul::Shoulder) || sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
        return false;
    }
    if units::is_hmg(sq) {
        return !anim::hmg_planted(sq);
    }
    match crate::team_weapon_phase::team_weapon_phase(sq) {
        Phase::SetUp => false,
        Phase::SettingUp => sq.setup_progress < anim::HMG_PLANTED_PROGRESS,
        Phase::TearingDown | Phase::Mobile => true,
    }
}

/// Show each crew's gun either set up or folded, and keep the folded one on its gunner's
/// shoulder (or, while he works on it or lies down, on the ground before him).
#[allow(clippy::type_complexity)]
pub(crate) fn sync_shouldered_guns(
    time: Res<Time>,
    sim: Res<SimResource>,
    mut guns: Query<(&HmgGunVisual, &mut Visibility), Without<ShoulderedGun>>,
    mut folded_guns: Query<
        (&mut ShoulderedGun, &mut Transform, &mut Visibility),
        (Without<HmgGunVisual>, Without<SquadMemberVisual>, Without<SquadVisual>),
    >,
    men: Query<(&SquadMemberVisual, &Transform), Without<HmgGunVisual>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let mut carried = std::collections::HashMap::<SquadId, Option<Transform>>::new();
    for (gun, ..) in &folded_guns {
        if sim.world.squads.get(&gun.squad_id).is_some_and(|sq| sq.models > 0 && folded(sq)) {
            carried.insert(gun.squad_id, None);
        }
    }
    if !carried.is_empty() {
        for (man, tf) in &men {
            if man.slot_index == 0
                && let Some(gunner) = carried.get_mut(&man.squad_id)
            {
                *gunner = Some(*tf);
            }
        }
    }
    for (gun, mut shown) in &mut guns {
        let up = !carried.contains_key(&gun.squad_id);
        shown.set_if_neq(if up { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (mut gun, mut tf, mut shown) in &mut folded_guns {
        let (Some(Some(gunner)), Some(sq)) = (carried.get(&gun.squad_id), sim.world.squads.get(&gun.squad_id)) else {
            gun.held = None;
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let prone = anim::soldier_is_prone(crate::crew_body_suppression(sq, 0));
        let walking = crate::team_weapon_phase::team_weapon_phase(sq) == Phase::Mobile;
        let (kind, scale) = (gun.kind, gun.scale);
        let goal = if walking && !prone { on_shoulder(kind, scale) } else { at_his_feet(kind, scale) };
        // Picked up from where it stood, before him.
        let was = gun.held.unwrap_or_else(|| at_his_feet(kind, scale));
        let near = frame_rate_blend(0.12, dt);
        let held = Transform {
            translation: was.translation.lerp(goal.translation, near),
            rotation: was.rotation.slerp(goal.rotation, near),
            scale: goal.scale,
        };
        gun.held = Some(held);
        // It turns with his body but does not lean forward with him.
        let yaw = gunner.rotation.to_euler(EulerRot::YXZ).0;
        let body = Transform::from_translation(gunner.translation).with_rotation(Quat::from_rotation_y(yaw));
        *tf = body * held;
        shown.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::m44_lane_b_input_tests::{squad_at, world};
    use crate::soldier_film_tests::Stage;
    use poz2_sim::SquadRole;

    const SHOULDERED: [UnitArtKind; 7] = [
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
        assert!(SHOULDERED.iter().all(|k| haul_of(*k) == Some(Haul::Shoulder)));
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
                assert!(sides.iter().all(|s| (0.2..1.0).contains(&s.abs())), "{kind:?}: {sides:?}");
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
        for kind in SHOULDERED.into_iter().chain(WHEELED) {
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
    fn a_folded_gun_rides_on_the_right_shoulder_clear_of_the_head() {
        for kind in SHOULDERED {
            let t = on_shoulder(kind, 1.0);
            let middle = t.transform_point(folded_middle(kind));
            assert!(middle.distance(ON_SHOULDER) < 1e-3 && middle.y > 1.5 && middle.x < -0.3);
            let muzzle = t.rotation * Vec3::Z;
            assert!(muzzle.z < -0.9 && muzzle.y > 0.1, "{kind:?}: muzzle back and up: {muzzle}");
            assert!((t.rotation * Vec3::Y).x > 0.95, "{kind:?}: on its side");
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
        let targets = SHOULDERED.into_iter().filter_map(|k| units::retail_rgm_of(k).map(|p| (k, p)));
        let art = units::PreloadedUnitArt::load_targets(&vfs, targets);
        for kind in SHOULDERED {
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
            // On the shoulder: nothing of it in his head, nothing of it on the ground.
            let t = on_shoulder(kind, 1.0);
            for s in art.folded.get(&kind).unwrap_or(&art.models[&kind].submeshes) {
                for i in &s.indices {
                    let p = t.transform_point(Vec3::from_array(s.positions[*i as usize]) + Vec3::from_array(s.pivot));
                    assert!(p.x < 0.08 && p.y > 0.9 && p.y < 2.6, "{kind:?}: {p}");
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
        stage.draw.add_systems(sync_shouldered_guns.after(crate::sync_corpses_and_gore));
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
            .query::<(&ShoulderedGun, &Transform, &Visibility)>()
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
            assert!((1.6..1.9).contains(&middle.y), "{retail}: on his shoulder: {middle}");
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
}
