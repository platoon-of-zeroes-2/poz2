//! The 2 cm Flak 38 on the bed of the Schwerer Panzer Headquarters' truck.
//!
//! Retail bolts it there from the start and keeps it under a tarpaulin while the truck is
//! being set up; the headquarters' own gun (`base_building_flak_20mm_flak38`) then fires from
//! it. Here the finished building kept its tarpaulin on, so its fire came out of a covered
//! truck. [`Mount`] takes the gun out of the model by the bones it hangs on, [`lay_flak`] turns
//! it to what its headquarters fires at and to the planes over it.

use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_2, TAU};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::transform::TransformSystem;
use poz2_art::{RgmBone, RgmSubmesh};
use poz2_sim::commanders::anti_aircraft::AA_RANGE_M;
use poz2_sim::{ShotEvent, SimWorld};

use crate::scouted::Known;
use crate::structure_looks::{self, Dressed};
use crate::team_weapon_rig::{FoldedPart, upload_folded};
use crate::units::UnitArtKind;
use crate::{SimPoseInterpolation, SimResource, gunners};

pub(crate) struct StructureFlakPlugin;

impl Plugin for StructureFlakPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            lay_flak
                .after(structure_looks::keep_up)
                .after(gunners::GunsLaid)
                .before(TransformSystem::TransformPropagate),
        );
    }
}

/// What turns with the gun, and what of that is raised with its barrel.
const TURNS: &str = "bone_turret_horiz";
const RISES: &str = "bone_turret_vert";
const BARREL: &str = "bone_maingun_barrel";

/// Whether structure `kind` carries a gun of its own that turns.
pub(crate) fn has_flak(kind: UnitArtKind) -> bool {
    kind == UnitArtKind::OkwBuilding2
}

/// How a part of the model moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moves {
    Not,
    /// Round with the gun.
    Turns,
    /// Round, and up and down with the barrel.
    Rises,
}

/// The bones the gun of a structure hangs on, in lower case.
pub(crate) struct Mount {
    turns: HashSet<String>,
    rises: HashSet<String>,
}

impl Mount {
    pub fn find(kind: UnitArtKind, bones: &[RgmBone]) -> Option<Self> {
        if !has_flak(kind) {
            return None;
        }
        let under = |root: &str| {
            let mut its = vec![false; bones.len()];
            for (i, bone) in bones.iter().enumerate() {
                let parent = usize::try_from(bone.parent).ok().and_then(|p| its.get(p).copied());
                its[i] = bone.name.eq_ignore_ascii_case(root) || parent.unwrap_or(false);
            }
            let names = bones.iter().zip(its).filter(|(_, its)| *its).map(|(b, _)| b.name.to_ascii_lowercase());
            names.collect::<HashSet<String>>()
        };
        let mount = Self { turns: under(TURNS), rises: under(RISES) };
        (!mount.rises.is_empty() && mount.rises.is_subset(&mount.turns)).then_some(mount)
    }

    /// `sub` in up to three pieces, by how they move.
    pub fn split(&self, sub: RgmSubmesh) -> Vec<(Moves, RgmSubmesh)> {
        crate::at_gun::split_by_bone(sub, |bone| match () {
            _ if self.rises.contains(bone) => 2,
            _ if self.turns.contains(bone) => 1,
            _ => 0,
        })
        .into_iter()
        .map(|(moves, piece)| ([Moves::Not, Moves::Turns, Moves::Rises][moves], piece))
        .collect()
    }
}

/// Where the gun turns, and where it points in the model as retail has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Carriage {
    /// The axis it turns round on, and the trunnions its barrel rises on.
    ring: Vec3,
    trunnions: Vec3,
    muzzle: Vec3,
    /// Heading and elevation (rad) of the bore.
    rest: Vec2,
}

impl Carriage {
    /// Of a gun whose raised parts are `raised`, on `bones`.
    fn of(bone: impl Fn(&str) -> Option<Vec3>, raised: &[(RgmSubmesh, u32)]) -> Option<Self> {
        let (ring, trunnions, barrel) = (bone(TURNS)?, bone(RISES)?, bone(BARREL)?);
        let out = (barrel - ring).with_y(0.0).normalize_or_zero();
        if out == Vec3::ZERO {
            return None;
        }
        let points: Vec<Vec3> = raised
            .iter()
            .flat_map(|(sub, _)| sub.indices.iter().map(|&i| Vec3::from(sub.positions[i as usize]) + Vec3::from(sub.pivot)))
            .collect();
        let front = points.iter().map(|p| p.dot(out)).fold(f32::MIN, f32::max);
        let tip: Vec<Vec3> = points.into_iter().filter(|p| p.dot(out) > front - 0.05).collect();
        let muzzle = tip.iter().sum::<Vec3>() / tip.len().max(1) as f32;
        let bore = (muzzle - barrel).try_normalize()?;
        Some(Self { ring, trunnions, muzzle, rest: Vec2::new(bore.x.atan2(bore.z), bore.y.asin()) })
    }

    /// How the ring and the barrel are turned from rest when the gun is laid on `laid`
    /// (heading and elevation in the model).
    fn turned(&self, laid: Vec2) -> (Quat, Quat) {
        let (sin, cos) = self.rest.x.sin_cos();
        // Raises the bore as it lies at rest.
        let axle = Vec3::new(-cos, 0.0, sin);
        (Quat::from_rotation_y(laid.x - self.rest.x), Quat::from_axis_angle(axle, laid.y - self.rest.y))
    }

    /// The muzzle in the model.
    fn muzzle(&self, laid: Vec2) -> Vec3 {
        let (round, up) = self.turned(laid);
        self.ring + round * (self.trunnions - self.ring + up * (self.muzzle - self.trunnions))
    }

    /// Heading and elevation that lay the gun on `at` in the model.
    fn laid_on(&self, at: Vec3) -> Vec2 {
        let to = at - self.ring;
        let heading = to.x.atan2(to.z);
        let trunnions = self.ring + Quat::from_rotation_y(heading - self.rest.x) * (self.trunnions - self.ring);
        let to = at - trunnions;
        Vec2::new(heading, to.y.atan2(to.xz().length()).clamp(LOWEST, HIGHEST))
    }
}

/// How far the barrel goes down and up (rad).
const LOWEST: f32 = -0.12;
const HIGHEST: f32 = FRAC_PI_2 - 0.1;

/// The gun of a structure's model.
pub(crate) struct Flak {
    pub carriage: Carriage,
    /// What turns and what rises besides, each with the looks that draw it.
    pub turns: Vec<(RgmSubmesh, u32)>,
    pub rises: Vec<(RgmSubmesh, u32)>,
}

impl Flak {
    pub fn new(
        bone: impl Fn(&str) -> Option<Vec3>,
        turns: Vec<(RgmSubmesh, u32)>,
        rises: Vec<(RgmSubmesh, u32)>,
    ) -> Option<Self> {
        Some(Self { carriage: Carriage::of(bone, &rises)?, turns, rises })
    }

    /// Puts it on the card. The structure is drawn `ground_shift` higher than its model.
    pub fn upload(
        self,
        ground_shift: f32,
        meshes: &mut Assets<Mesh>,
        material: impl Fn(&str) -> (Handle<StandardMaterial>, bool),
    ) -> FlakParts {
        let Carriage { ring, trunnions, .. } = self.carriage;
        let mut put = |parts: Vec<(RgmSubmesh, u32)>, about: Vec3| {
            let mut out = Vec::new();
            for (mut sub, looks) in parts {
                sub.pivot = (Vec3::from(sub.pivot) - about).to_array();
                out.extend(upload_folded(vec![sub], meshes, &material).into_iter().map(|part| (part, looks)));
            }
            out
        };
        FlakParts {
            carriage: self.carriage,
            turns: put(self.turns, ring),
            rises: put(self.rises, trunnions),
            lift: ground_shift,
        }
    }
}

/// The gun of a structure on the graphics card.
pub(crate) struct FlakParts {
    carriage: Carriage,
    turns: Vec<(FoldedPart, u32)>,
    rises: Vec<(FoldedPart, u32)>,
    lift: f32,
}

impl FlakParts {
    /// Whether the structure still has its gun in look `i`.
    pub fn stands_in(&self, i: usize) -> bool {
        self.rises.iter().any(|(_, looks)| looks >> i & 1 == 1)
    }

    /// Mounts the gun of look `i` on a structure whose model lies at `offset`; the node to put
    /// under it.
    pub fn mount(&self, commands: &mut Commands, i: usize, offset: Vec3) -> Option<Entity> {
        if !self.stands_in(i) {
            return None;
        }
        let part = |commands: &mut Commands, ((mesh, material), _): &(FoldedPart, u32)| {
            commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()))).id()
        };
        let its = |(_, looks): &&(FoldedPart, u32)| looks >> i & 1 == 1;
        let Carriage { ring, trunnions, rest, .. } = self.carriage;
        let barrel = commands.spawn((Transform::from_translation(trunnions - ring), Visibility::Inherited)).id();
        for p in self.rises.iter().filter(its) {
            let p = part(commands, p);
            commands.entity(barrel).add_child(p);
        }
        let origin = offset + Vec3::Y * self.lift;
        let node = commands
            .spawn((
                Transform::from_translation(origin + ring),
                Visibility::Inherited,
                FlakTurret { carriage: self.carriage, origin, barrel, laid: rest, target: None, plane: false },
            ))
            .id();
        for p in self.turns.iter().filter(its) {
            let p = part(commands, p);
            commands.entity(node).add_child(p);
        }
        commands.entity(node).add_child(barrel);
        Some(node)
    }
}

// --- In the match ------------------------------------------------------------------------------

/// The fastest the crew cranks the gun round and up (rad/s).
const CRANKS: f32 = 2.6;
/// How long (s) it stays on what it fired at.
const WATCHES_SECS: f32 = 5.0;
/// How far (m) the barrel runs back when it fires, and how long (s) it takes to run out.
const RECOIL_M: f32 = 0.16;
const RECOIL_SECS: f32 = 0.22;
/// A shot that ends so near below a plane (m) was fired at the plane.
const AT_A_PLANE_M: f32 = 14.0;

/// The gun on a structure, a child of it.
#[derive(Component)]
pub(crate) struct FlakTurret {
    carriage: Carriage,
    /// The origin of the model in the structure's frame.
    origin: Vec3,
    /// What rises.
    barrel: Entity,
    /// Heading and elevation in the model.
    pub laid: Vec2,
    /// What it fired at last and how long ago (s).
    target: Option<(Vec3, f32)>,
    /// Whether that was a plane.
    plane: bool,
}

/// Whether the gun of a structure of `team` at `from` fired `shot`.
fn fired(from: (f32, f32), team: u8, shot: &ShotEvent) -> bool {
    let stem: &str = &shot.weapon_stem;
    shot.is_cannon
        && shot.team == team
        && (stem.is_empty() || stem.contains("flak"))
        && (shot.from.0 - from.0).hypot(shot.from.1 - from.1) < 0.1
}

/// Whether anyone `team` fights stands at `(x, z)`.
fn enemy_stands_at(world: &SimWorld, team: u8, (x, z): (f32, f32)) -> bool {
    world.squads.values().any(|sq| sq.team != team && sq.models > 0 && (sq.x - x).hypot(sq.z - z) < 1.5)
}

/// The shortest way round from `a` to `b`.
fn round(a: f32, b: f32) -> f32 {
    (b - a + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0
}

/// `laid` cranked towards `want` for `secs`.
fn cranked(laid: Vec2, want: Vec2, secs: f32) -> Vec2 {
    let most = CRANKS * secs;
    Vec2::new(
        laid.x + round(laid.x, want.x).clamp(-most, most),
        laid.y + (want.y - laid.y).clamp(-most, most),
    )
}

/// The enemy planes of `team` as they are drawn.
type Planes<'w, 's> = (
    Query<'w, 's, (&'static crate::AircraftVisual, &'static GlobalTransform)>,
    Query<'w, 's, (&'static crate::battle_fx::LoiterPlaneVisual, &'static GlobalTransform)>,
);

fn enemy_planes((runs, loiters): &Planes, world: &SimWorld, team: u8) -> Vec<Vec3> {
    let runs = runs.iter().filter(|(plane, _)| plane.team() != team).map(|(_, at)| at.translation());
    let strikes = world.active_loiter_strikes();
    let theirs = |id: u32| strikes.iter().any(|l| l.id == id && l.team != team);
    let loiters = loiters.iter().filter(|(plane, _)| theirs(plane.strike_id)).map(|(_, at)| at.translation());
    runs.chain(loiters).collect()
}

/// Turns every mounted gun to what its structure fires at or, when that has nothing to do on
/// the ground, to the enemy plane nearest to it.
pub(crate) fn lay_flak(
    time: Res<Time>,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    planes: Planes,
    mut guns: Query<(&mut FlakTurret, &mut Transform, &Parent)>,
    structures: Query<(&GlobalTransform, &Dressed)>,
    mut barrels: Query<&mut Transform, Without<FlakTurret>>,
    mut muzzles: ResMut<gunners::Muzzles>,
    mut last_tick: Local<Option<u64>>,
) {
    let world = &sim.world;
    let news = last_tick.replace(world.tick) != Some(world.tick);
    let secs = time.delta_secs().min(0.1) * interp.and_then(|i| i.pace).unwrap_or(1.0);
    muzzles.bypass_change_detection().cannons.clear();
    for (mut gun, mut ring, parent) in &mut guns {
        let gun = &mut *gun;
        let Ok((place, dressed)) = structures.get(parent.get()) else { continue };
        let Some((from, team)) = dressed.stands_at(Known::of(&sim)) else { continue };
        // What a gun does in the fog nobody sees.
        let news = news && !dressed.stands_for.is_ghost(Known::of(&sim));
        let place = place.affine() * bevy::math::Affine3A::from_translation(gun.origin);
        let into = place.inverse();
        let ring_at = place.transform_point3(gun.carriage.ring);
        let planes = enemy_planes(&planes, world, team);
        let nearest = |to: Vec3, within: f32| {
            let off = |p: &Vec3| p.xz().distance(to.xz());
            planes.iter().copied().filter(|p| off(p) < within).min_by(|a, b| off(a).total_cmp(&off(b)))
        };

        if let Some((_, ago)) = &mut gun.target {
            *ago += secs;
        }
        let shot = world.last_shots.iter().find(|s| fired(from, team, s)).filter(|_| news);
        let aa_shot = world
            .anti_aircraft_shots()
            .iter()
            .find(|s| s.team == team && (s.from.0 - from.0).hypot(s.from.1 - from.1) < 0.1)
            .filter(|_| news);
        if let Some(shot) = shot {
            let to = Vec3::new(shot.to.0, world.surface_at(shot.to.0, shot.to.1) + 1.0, shot.to.1);
            let plane = if enemy_stands_at(world, team, shot.to) { None } else { nearest(to, AT_A_PLANE_M) };
            gun.plane = plane.is_some();
            gun.target = Some((plane.unwrap_or(to), 0.0));
        } else if let Some(aa) = aa_shot {
            let to = Vec3::new(aa.to.0, world.surface_at(aa.to.0, aa.to.1) + crate::AIRCRAFT_RUN_ALT_M, aa.to.1);
            let plane = nearest(to, AT_A_PLANE_M).unwrap_or(to);
            gun.plane = true;
            gun.target = Some((plane, 0.0));
        }
        gun.target = gun.target.filter(|(_, ago)| *ago < WATCHES_SECS);
        // It keeps a plane it fired at in its sights, and one it could fire at.
        let sighted = match gun.target {
            Some((at, _)) if gun.plane => nearest(at, 2.0 * AT_A_PLANE_M),
            Some(_) => None,
            None => nearest(ring_at, AA_RANGE_M),
        };
        if let (Some(plane), Some((at, _))) = (sighted, &mut gun.target) {
            *at = plane;
        }
        if let Some(at) = sighted.or(gun.target.map(|(at, _)| at)) {
            let want = gun.carriage.laid_on(into.transform_point3(at));
            // What it fires at it is on: the flash leaves the barrel along the shot.
            gun.laid = if shot.is_some() || aa_shot.is_some() { want } else { cranked(gun.laid, want, secs) };
        }

        let (turned, raised) = gun.carriage.turned(gun.laid);
        ring.set_if_neq(Transform::from_translation(gun.origin + gun.carriage.ring).with_rotation(turned));
        if let Ok(mut barrel) = barrels.get_mut(gun.barrel) {
            let since = gun.target.map_or(1.0, |(_, ago)| (ago / RECOIL_SECS).min(1.0));
            let bore = (gun.carriage.muzzle - gun.carriage.trunnions).normalize_or_zero();
            let back = raised * bore * (RECOIL_M * (1.0 - since));
            let at = gun.carriage.trunnions - gun.carriage.ring - back;
            barrel.set_if_neq(Transform::from_translation(at).with_rotation(raised));
        }
        let muzzle = place.transform_point3(gun.carriage.muzzle(gun.laid));
        let at = gun.target.filter(|_| gun.plane).map(|(at, _)| at);
        muzzles.bypass_change_detection().cannons.push((from, team, gunners::CannonMuzzle { pos: muzzle, plane: at }));
    }
}

impl gunners::Muzzles {
    /// The muzzle that `shot` left, if the mounted gun of a structure fired it.
    pub fn cannon_of(&self, shot: &ShotEvent) -> Option<gunners::CannonMuzzle> {
        self.cannons.iter().find(|(from, team, _)| fired(*from, *team, shot)).map(|(.., muzzle)| *muzzle)
    }

    /// The mounted gun muzzle standing at `from` for `team` (used for anti-aircraft shots).
    pub fn cannon_at(&self, from: (f32, f32), team: u8) -> Option<gunners::CannonMuzzle> {
        self.cannons
            .iter()
            .find(|(at, t, _)| *t == team && (at.0 - from.0).hypot(at.1 - from.1) < 0.1)
            .map(|(.., muzzle)| *muzzle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure_looks::{Fit, Look, Looks, Wear};
    use crate::units;
    use poz2_art::RgmModel;
    use poz2_sim::{BuildingKind, Faction};

    /// A gun that rests pointing back and a little up, as the one on the truck does.
    const REAR: Carriage = Carriage {
        ring: Vec3::new(0.0, 1.8, -1.0),
        trunnions: Vec3::new(0.0, 2.6, -1.1),
        muzzle: Vec3::new(0.0, 2.95, -4.6),
        rest: Vec2::new(std::f32::consts::PI, 0.1),
    };

    #[test]
    fn a_mounted_gun_points_where_it_is_laid() {
        assert!(REAR.muzzle(REAR.rest).distance(REAR.muzzle) < 1e-4, "at rest it lies as in the model");
        for at in [
            Vec3::new(20.0, 1.0, 5.0),
            Vec3::new(-18.0, 0.0, -30.0),
            Vec3::new(4.0, 40.0, 25.0),
            Vec3::new(-12.0, 24.0, -9.0),
        ] {
            let laid = REAR.laid_on(at);
            let (round, up) = REAR.turned(laid);
            let bore = round * up * Vec3::new(0.0, 0.1f32.sin(), -0.1f32.cos());
            let trunnions = REAR.ring + round * (REAR.trunnions - REAR.ring);
            assert!(bore.angle_between(at - trunnions) < 0.02, "on {at} it points along {bore}");
            assert!(REAR.muzzle(laid).distance(at) < trunnions.distance(at) - 3.0, "the muzzle is in front");
        }
    }

    #[test]
    fn a_gun_is_cranked_the_short_way_round() {
        let laid = cranked(Vec2::new(3.0, 0.0), Vec2::new(-3.0, 0.5), 0.05);
        assert!(laid.x > 3.0 && laid.x < std::f32::consts::PI && laid.y > 0.1, "{laid}");
        let mut laid = Vec2::new(3.0, 0.0);
        for _ in 0..60 {
            laid = cranked(laid, Vec2::new(-3.0, 0.5), 0.05);
        }
        assert!(round(laid.x, -3.0).abs() < 1e-3 && (laid.y - 0.5).abs() < 1e-3, "{laid}");
    }

    fn schwerer() -> Option<(RgmModel, Looks)> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mounts");
        let kind = UnitArtKind::for_faction_building(Faction::Okw.code(), BuildingKind::MotorPool);
        assert_eq!(kind, UnitArtKind::OkwBuilding2);
        let path = units::retail_rgm_of(kind)?;
        assert!(path.ends_with("west_german/structures/base_building_02/base_building_02.rgm"), "{path}");
        structure_looks::read(&vfs, kind, path, &vfs.read(path).unwrap())
    }

    /// The whole Schwerer shows its Flak 38 on the open bed of the truck, its ruin does not.
    #[test]
    fn live_the_schwerer_headquarters_shows_its_flak() {
        let Some((model, looks)) = schwerer() else { return };
        let flak = looks.flak.as_ref().expect("a gun");
        let of = |wear| looks.looks.iter().position(|l| *l == Look { wear, fit: Fit::Stock }).unwrap();
        for wear in Wear::ALL {
            for parts in [&flak.turns, &flak.rises] {
                let shown = parts.iter().any(|(_, looks)| looks >> of(wear) & 1 == 1);
                assert_eq!(shown, wear != Wear::Wrecked, "{wear:?}");
            }
        }
        let c = flak.carriage;
        assert!(c.muzzle.y > 2.5 && (c.muzzle - c.trunnions).xz().length() > 1.2, "{c:?}");
        assert!(c.ring.xz().distance(c.trunnions.xz()) < 0.5, "it turns about its own middle: {c:?}");
        // Nothing covers it: the tarpaulin lay over all of it.
        let whole = of(Wear::Whole);
        let above = c.trunnions + Vec3::Y * 0.6;
        for (sub, _) in model.submeshes.iter().zip(&looks.stock).filter(|(_, m)| **m >> whole & 1 == 1) {
            for t in sub.indices.as_chunks::<3>().0 {
                let middle = t.iter().map(|&i| Vec3::from(sub.positions[i as usize])).sum::<Vec3>() / 3.0;
                assert!(middle.distance(above) > 0.45, "{} is over the gun: {middle}", sub.material_name);
            }
        }
    }

    const FRAME_SECS: f32 = 1.0 / 60.0;

    /// It turns to what its headquarters fires at, on the ground and in the air, and the fire
    /// leaves its muzzle.
    #[test]
    fn live_the_flak_turns_to_its_targets_and_fires_from_its_muzzle() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return;
        };
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").expect("mounts");
        let mut app = crate::base_layout_tests::client_with(&vfs, &[UnitArtKind::OkwBuilding2]);
        app.add_plugins((gunners::GunnersPlugin, StructureFlakPlugin)).insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_secs_f32(FRAME_SECS)),
        );
        let setup = poz2_sim::MatchSetup { seed: 3, players: vec![(0, Faction::Okw), (1, Faction::Soviet)] };
        let stats = poz2_sim::ArmyStatsDb::defaults();
        let mut sim = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), stats, &setup);
        sim.squads.clear();
        let hq = sim.buildings.iter_mut().find(|b| b.team == 0).unwrap();
        (hq.kind, hq.build_progress, hq.hp) = (BuildingKind::MotorPool, 1.0, hq.max_hp);
        let from = (hq.x, hq.z);
        crate::base_layout_tests::show(&mut app, sim);
        app.update();

        let fire = |app: &mut App, to: Vec2| {
            let shot = ShotEvent {
                from,
                to: to.into(),
                team: 0,
                is_cannon: true,
                hit: true,
                penetrated: true,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            };
            let world = &mut app.world_mut().resource_mut::<SimResource>().into_inner().world;
            world.tick += 1;
            world.last_shots = vec![shot];
            app.update();
            app.update();
            shot
        };
        /// Where the ring of the gun and its barrel's mouth are drawn.
        fn gun(app: &mut App) -> (Vec3, Vec3) {
            let world = app.world_mut();
            let (gun, at) = world.query::<(&FlakTurret, &GlobalTransform)>().single(world);
            let (c, barrel, at) = (gun.carriage, gun.barrel, at.translation());
            let mouth = world.get::<GlobalTransform>(barrel).unwrap().transform_point(c.muzzle - c.trunnions);
            (at, mouth)
        }
        for (x, z) in [(22.0, 6.0), (-9.0, 28.0), (-20.0, -20.0)] {
            let to = Vec2::from(from) + Vec2::new(x, z);
            let shot = fire(&mut app, to);
            (0..20).for_each(|_| app.update());
            let (ring, mouth) = gun(&mut app);
            let off = (mouth - ring).xz().angle_to(to - ring.xz());
            assert!(off.abs() < 0.08, "fires at {to}, points {off} off");
            let told = app.world().resource::<gunners::Muzzles>().cannon_of(&shot).expect("its muzzle");
            assert!(told.pos.distance(mouth) < 0.03 && told.plane.is_none(), "{told:?}, the muzzle is at {mouth}");
            let strange = ShotEvent { team: 1, ..shot };
            assert!(app.world().resource::<gunners::Muzzles>().cannon_of(&strange).is_none());
        }

        // A plane over it: it looks up at that by itself, and a shot at it goes there.
        let over = Vec3::new(from.0 + 15.0, 40.0, from.1 + 10.0);
        let plane = poz2_sim::ActiveAircraft {
            id: 1,
            owner: 1,
            team: 1,
            mission: poz2_sim::AircraftMission::SmokeRun,
            start_x: 0.0,
            start_z: 0.0,
            end_x: 10.0,
            end_z: 0.0,
            x: over.x,
            z: over.z,
            yaw: 0.0,
            flown_m: 0.0,
            speed_mps: 0.0,
            sight_radius_m: 10.0,
            drops_done: 0,
            drops_total: 0,
            name: String::new(),
        };
        app.world_mut().spawn((crate::AircraftVisual::of(plane), Transform::from_translation(over)));
        app.world_mut().resource_mut::<SimResource>().into_inner().world.last_shots.clear();
        (0..((WATCHES_SECS + 3.0) / FRAME_SECS) as usize).for_each(|_| app.update());
        let up = |app: &mut App| {
            let (ring, mouth) = gun(app);
            let trunnions = ring + Vec3::Y * 0.8;
            (mouth - trunnions).angle_between(over - trunnions)
        };
        assert!(up(&mut app) < 0.25, "it does not look at the plane: {} off", up(&mut app));
        let shot = fire(&mut app, over.xz() + Vec2::new(3.0, 0.0));
        let told = app.world().resource::<gunners::Muzzles>().cannon_of(&shot).expect("its muzzle");
        assert_eq!(told.plane.map(|p| p.distance(over) < 0.1), Some(true));
        assert!(up(&mut app) < 0.25);
    }
}
