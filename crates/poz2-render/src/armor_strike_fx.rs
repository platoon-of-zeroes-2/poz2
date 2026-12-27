//! What a cannon round does to the armour it strikes.
//!
//! A round that glances off leaves a white-gold contact flash, a fan of hot sparks and the
//! shell itself, still glowing, thrown up and aside on an arc with embers and a thread of
//! smoke behind it. One that goes through leaves a white-hot core, tongues of flame off the
//! plate, soot, a shower of sparks and a molten mark that cools on the hull while it drives.
//!
//! Each strike waits for the drawn round to arrive and is placed on the hull as it stands
//! then. Everything draws shared meshes and materials; [`cap_armor_fx`] bounds how much is in
//! the air, and the light comes out of [`MuzzleLightPool`]'s fixed slots.

use std::collections::HashSet;
use std::f32::consts::TAU;

use bevy::prelude::*;
use poz2_sim::{ShotEvent, SimWorld, SquadId};

use crate::battle_fx::{self, ExplosionFxAssets, ExplosionFxSprite, FxCardGeometry};
use crate::debris_fx::chance;
use crate::graphics_presets::{GraphicsQuality, over_cap};
use crate::hull_plates::{HullSide, PlatePoint};
use crate::ice_surface::SurfaceHeight;
use crate::ordnance_flight::trail_points;
use crate::units::{ExplosionFxLayer, UnitRenderLibrary};
use crate::{
    CombatVfxParticle, GameOptions, MapScopedEntity, MuzzleLightPool, PuffSpec, RtsCamera, SharedAssets, SimResource, SmokeTone,
    SquadVisual, VolumetricPuff, fx_card_material, muzzle_flash_bundle, spawn_volumetric_puff,
};

// ---------------------------------------------------------------------------------------
// Meshes and materials
// ---------------------------------------------------------------------------------------

/// Colours of a spark as it cools: white-yellow, yellow, orange, deep red, dark ember.
/// Past white, so they bloom.
pub(crate) const SPARK_HEAT: [[f32; 3]; 5] =
    [[4.2, 3.7, 2.4], [4.0, 2.7, 0.95], [3.3, 1.35, 0.25], [1.5, 0.28, 0.05], [0.42, 0.08, 0.03]];
/// Shades a molten mark cools through.
const MOLTEN_STEPS: usize = 10;

/// The meshes and materials every armour strike and cannon blast shares.
#[derive(Resource, Clone, Default)]
pub(crate) struct HotFxAssets {
    heat: [Handle<StandardMaterial>; SPARK_HEAT.len()],
    slug_mesh: Handle<Mesh>,
    slug: Handle<StandardMaterial>,
    /// A tongue of flame one unit long, down `-Z`.
    pub(crate) tongue_mesh: Handle<Mesh>,
    pub(crate) flame: Handle<StandardMaterial>,
    molten_mesh: Handle<Mesh>,
    molten: [Handle<StandardMaterial>; MOLTEN_STEPS],
}

impl HotFxAssets {
    pub(crate) fn build(meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) -> Self {
        let mut card = |[r, g, b]: [f32; 3], a: f32| materials.add(fx_card_material(LinearRgba::new(r, g, b, a), AlphaMode::Blend));
        Self {
            heat: SPARK_HEAT.map(|c| card(c, 1.0)),
            slug: card([4.4, 2.5, 0.85], 1.0),
            flame: card([3.3, 1.9, 0.75], 1.0),
            molten: std::array::from_fn(|i| {
                let (colour, alpha) = molten_shade(i as f32 / (MOLTEN_STEPS - 1) as f32);
                card(colour, alpha)
            }),
            slug_mesh: meshes.add(slug_geometry().into_mesh()),
            tongue_mesh: meshes.add(flame_tongue_geometry().into_mesh()),
            molten_mesh: meshes.add(molten_geometry().into_mesh()),
        }
    }

    /// Built from a running app's assets.
    pub(crate) fn of(world: &mut World) -> Self {
        world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            Self::build(&mut meshes, &mut world.resource_mut::<Assets<StandardMaterial>>())
        })
    }
}

/// Glow and opacity of a molten mark `u` of the way through cooling: white-hot, cherry
/// orange, then a dull red that fades into the plate.
pub(crate) fn molten_shade(u: f32) -> ([f32; 3], f32) {
    const LADDER: [(f32, [f32; 3], f32); 4] =
        [(0.0, [4.4, 3.4, 1.9], 1.0), (0.22, [3.9, 1.35, 0.3], 1.0), (0.6, [2.2, 0.42, 0.07], 0.9), (1.0, [0.5, 0.06, 0.02], 0.0)];
    let u = u.clamp(0.0, 1.0);
    let hi = LADDER.iter().position(|s| s.0 >= u).unwrap_or(LADDER.len() - 1).max(1);
    let (a, b) = (LADDER[hi - 1], LADDER[hi]);
    let t = (u - a.0) / (b.0 - a.0);
    (std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * t), a.2 + (b.2 - a.2) * t)
}

/// A spindle one unit long along Z: the shell as a glowing lump of steel, solid from any side.
fn slug_geometry() -> FxCardGeometry {
    const SIDES: usize = 6;
    let mut g = FxCardGeometry::default();
    let (nose, tail) = (Vec3::NEG_Z * 0.5, Vec3::Z * 0.42);
    let rim = |k: usize| {
        let (s, c) = (k as f32 / SIDES as f32 * TAU).sin_cos();
        Vec3::new(c * 0.17, s * 0.17, 0.1)
    };
    for k in 0..SIDES {
        g.kite(nose, rim(k), tail, rim(k + 1), [1.0; 4], [1.0, 0.86, 0.62, 1.0], [1.0, 0.6, 0.3, 1.0]);
    }
    g
}

/// A tongue of flame down `-Z`, one unit long: three crossed blades, white at the root and
/// gone at a ragged tip.
fn flame_tongue_geometry() -> FxCardGeometry {
    const HOT: [f32; 4] = [1.0, 0.98, 0.84, 1.0];
    const BODY: [f32; 4] = [1.0, 0.68, 0.28, 0.85];
    const TIP: [f32; 4] = [1.0, 0.36, 0.08, 0.0];
    let mut g = FxCardGeometry::default();
    let ahead = Vec3::NEG_Z;
    for (k, reach) in [1.0, 0.78, 0.88].into_iter().enumerate() {
        let (s, c) = (k as f32 / 3.0 * std::f32::consts::PI).sin_cos();
        let side = Vec3::new(c, s, 0.0);
        g.kite(Vec3::ZERO, ahead * 0.34 + side * 0.15, ahead * reach, ahead * 0.28 - side * 0.15, HOT, BODY, TIP);
        g.kite(Vec3::ZERO, ahead * 0.16 + side * 0.06, ahead * reach * 0.55, ahead * 0.16 - side * 0.06, HOT, HOT, BODY);
    }
    g
}

/// The molten mark: a ragged disc of radius about 1 facing `+Z`, hot in the middle and
/// clear at the rim.
fn molten_geometry() -> FxCardGeometry {
    const POINTS: usize = 14;
    let mut g = FxCardGeometry::default();
    g.positions.push([0.0; 3]);
    g.colors.push([1.0, 1.0, 0.9, 1.0]);
    for k in 0..POINTS {
        let (s, c) = (k as f32 / POINTS as f32 * TAU).sin_cos();
        let reach = 0.72 + 0.5 * chance(41, k as u32);
        for (r, colour) in [(0.42, [1.0, 0.72, 0.42, 0.9]), (reach, [0.9, 0.3, 0.12, 0.0])] {
            g.positions.push([c * r, s * r, 0.0]);
            g.colors.push(colour);
        }
        let (a, b) = (1 + 2 * k as u32, 1 + 2 * ((k + 1) % POINTS) as u32);
        g.indices.extend([0, a, b, a, a + 1, b + 1, a, b + 1, b]);
    }
    g
}

// ---------------------------------------------------------------------------------------
// How much of it each graphics quality draws
// ---------------------------------------------------------------------------------------

/// Most of each thing in the air at once, however many tanks are firing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArmorFxLimits {
    pub(crate) sparks: usize,
    pub(crate) slugs: usize,
    pub(crate) marks: usize,
    /// Puffs of the strikes and the cannon blasts together.
    pub(crate) puffs: usize,
    /// Strikes a frame drawn in full; the rest show a flash and a few sparks.
    pub(crate) full_strikes: usize,
    /// Strikes a frame that ask the pool for a light.
    pub(crate) lights: usize,
}

pub(crate) fn armor_fx_limits(quality: GraphicsQuality) -> ArmorFxLimits {
    match quality {
        GraphicsQuality::Low => ArmorFxLimits { sparks: 48, slugs: 3, marks: 4, puffs: 60, full_strikes: 2, lights: 0 },
        GraphicsQuality::Medium => ArmorFxLimits { sparks: 160, slugs: 6, marks: 10, puffs: 160, full_strikes: 5, lights: 1 },
        GraphicsQuality::High => ArmorFxLimits { sparks: 420, slugs: 12, marks: 20, puffs: 280, full_strikes: 10, lights: 2 },
    }
}

/// Sparks one round strikes: 24 to 40 off a deflection and 20 to 36 from a hole, from a
/// 20 mm gun to a 122 mm one, and a share of that on the lower qualities.
pub(crate) fn strike_spark_count(quality: GraphicsQuality, bore_mm: f32, through: bool) -> usize {
    let big = ((bore_mm - 20.0) / 102.0).clamp(0.0, 1.0);
    let full = if through { 20.0 } else { 24.0 } + 16.0 * big;
    let share = match quality {
        GraphicsQuality::Low => 0.25,
        GraphicsQuality::Medium => 0.55,
        GraphicsQuality::High => 1.0,
    };
    (full * share).round() as usize
}

/// Size of a strike's effects against a 76 mm round's.
fn strike_scale(bore_mm: f32) -> f32 {
    (bore_mm / 76.0).clamp(0.26, 1.8).sqrt()
}

/// Bore (mm) from which a round that goes through is drawn as a heavy one.
const HEAVY_BORE_MM: f32 = 105.0;

// ---------------------------------------------------------------------------------------
// Which rounds strike armour, and where
// ---------------------------------------------------------------------------------------

/// Whether `shot` is a cannon round landing on an enemy vehicle, which this module draws.
pub(crate) fn strikes_armor(world: &SimWorld, shot: &ShotEvent) -> bool {
    shot.is_cannon
        && crate::shot_hits_vehicle(world, shot)
        && !crate::shot_from_rocket_artillery(world, shot)
        && crate::vehicle_flame_nozzle(world, shot).is_none()
}

/// What a round struck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StruckArmor {
    Hull(SquadId),
    /// It killed the vehicle: the sim has already put a wreck in its place.
    Wreck { x: f32, z: f32, yaw: f32 },
}

/// A round on its way to a plate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArmorStrike {
    /// Seconds until the drawn round gets there.
    pub(crate) after: f32,
    pub(crate) struck: StruckArmor,
    /// Where the sim has it land.
    at: Vec2,
    /// The way it flies (unit).
    flight: Vec3,
    bore_mm: f32,
    pub(crate) through: bool,
    /// A bazooka, Panzerschreck, PIAT or Panzerfaust round: `handheld_at` draws its burst,
    /// so only the sparks and the hole are added.
    hollow: bool,
    seed: u32,
}

/// How near a shot's end the wreck of what it killed lies (m).
const KILLED_WITHIN_M: f32 = 3.5;

/// The strikes of this tick that `viewer` may see. `fresh` names the wrecks made this tick.
pub(crate) fn armor_strikes(world: &SimWorld, viewer: Option<u8>, fresh: &HashSet<u32>) -> Vec<ArmorStrike> {
    let mut strikes = Vec::new();
    for (i, shot) in world.last_shots.iter().enumerate() {
        let launcher = crate::handheld_at::launcher_round(shot);
        if !shot.hit || !(shot.is_cannon || launcher.is_some()) || !crate::shot_fx_seen(world, viewer, shot) {
            continue;
        }
        let at = Vec2::new(shot.to.0, shot.to.1);
        let killed = world
            .wrecks
            .iter()
            .filter(|w| shot.penetrated && fresh.contains(&w.id))
            .map(|w| (w, Vec2::new(w.x, w.z).distance(at)))
            .filter(|(_, d)| *d < KILLED_WITHIN_M)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(w, _)| StruckArmor::Wreck { x: w.x, z: w.z, yaw: w.yaw });
        let hull = || {
            (launcher.is_some() || strikes_armor(world, shot))
                .then(|| crate::tank_recoil::struck_vehicle(world, shot))
                .flatten()
                .map(|s| StruckArmor::Hull(s.id))
        };
        let Some(struck) = killed.or_else(hull) else {
            continue;
        };
        let to = Vec3::new(at.x, world.surface_at(at.x, at.y) + 1.1, at.y);
        let (from, towed) = match crate::cannon_flash_point(world, shot) {
            Some((muzzle, _, towed)) => (muzzle, towed),
            None => (Vec3::new(shot.from.0, to.y, shot.from.1), false),
        };
        let dist = from.distance(to);
        let after = match launcher {
            Some(round) => round.flight_secs(dist),
            None if towed => crate::at_gun::at_round_flight_secs(dist),
            None => (dist / crate::AP_SHELL_SPEED_MPS).clamp(0.03, crate::AP_SHELL_MAX_S),
        };
        strikes.push(ArmorStrike {
            after,
            struck,
            at,
            flight: (to - from).normalize_or(Vec3::Z),
            bore_mm: battle_fx::shot_bore_mm(world, shot),
            through: shot.penetrated,
            hollow: launcher.is_some(),
            seed: (world.tick as u32).wrapping_mul(977).wrapping_add(i as u32 * 131),
        });
    }
    strikes
}

/// The side of a hull of these half extents (half its width, half its length) that a round
/// flying along `flight` toward `to` meets first, in the hull's own frame.
pub(crate) fn struck_side(half: (f32, f32), to: Vec2, flight: Vec2) -> HullSide {
    let half = Vec2::new(half.0.max(0.4), half.1.max(0.6));
    let dir = flight.normalize_or(Vec2::NEG_Y);
    // Aim inside the hull: the sim's landing point may lie beside it.
    let aim = to.clamp(-half * 0.6, half * 0.6);
    // How far back along the line each pair of sides was entered; the nearer one is struck.
    let back = |a: f32, d: f32, h: f32| if d.abs() < 1.0e-4 { f32::MAX } else { (a + h * d.signum()) / d };
    match back(aim.x, dir.x, half.x) < back(aim.y, dir.y, half.y) {
        true if dir.x < 0.0 => HullSide::Left,
        true => HullSide::Right,
        false if dir.y < 0.0 => HullSide::Front,
        false => HullSide::Rear,
    }
}

/// A plate of a hull whose model was never measured: on its box, drawn in a little, leaning
/// as tank plates do. `across` and `up` (0..1) scatter it.
pub(crate) fn boxed_plate(half: (f32, f32), side: HullSide, [across, up]: [f32; 2]) -> PlatePoint {
    let (width, length) = (half.0.max(0.4), half.1.max(0.6));
    let y = width * (0.6 + 0.3 * up);
    let stray = across - 0.5;
    let (at, lean) = match side {
        HullSide::Front => (Vec3::new(stray * width, y, length - 0.3), 0.5),
        HullSide::Rear => (Vec3::new(stray * width, y, 0.1 - length), 0.25),
        HullSide::Left => (Vec3::new(width - 0.05, y, stray * length), 0.2),
        HullSide::Right => (Vec3::new(0.05 - width, y, stray * length), 0.2),
    };
    PlatePoint { at, normal: (side.faces() + Vec3::Y * lean).normalize() }
}

/// The way things fly off a plate: as it faces, but never into the ground under an
/// overhanging one nor flat along a narrow ledge.
fn thrown_off(side: HullSide, normal: Vec3) -> Vec3 {
    (Vec3::new(normal.x, normal.y.max(0.15), normal.z) + side.faces() * 0.4).normalize_or(side.faces())
}

/// The way a shell leaves a plate it glances off: along the plate, a little off it, always
/// up and to one side.
pub(crate) fn deflection(flight: Vec3, normal: Vec3, [side, lift]: [f32; 2]) -> Vec3 {
    let normal = normal.normalize_or(Vec3::Y);
    let skim = flight - normal * flight.dot(normal);
    let across = flight.cross(Vec3::Y).normalize_or(Vec3::X);
    let turn = (side - 0.5).signum() * (0.35 + (side - 0.5).abs());
    let mut out = skim + normal * 0.35 + across * turn;
    // One in four skips low over the ground, the rest go for the sky.
    out.y = out.y.max(if lift < 0.25 { 0.12 } else { 0.3 + 0.5 * lift });
    out.normalize_or(Vec3::Y)
}

/// A direction inside the cone of half angle `half_angle` round `axis`; the randoms are `0..1`.
fn in_cone(axis: Vec3, half_angle: f32, [spread, round]: [f32; 2]) -> Vec3 {
    let axis = axis.normalize_or(Vec3::Y);
    let (side, up) = axis.any_orthonormal_pair();
    let (sin, cos) = (half_angle * spread.sqrt()).sin_cos();
    let (s, c) = (TAU * round).sin_cos();
    axis * cos + (side * c + up * s) * sin
}

/// Half angle (radians) of the fan of sparks a glancing shell strikes.
pub(crate) const DEFLECTED_FAN: f32 = 0.45;
/// Half angle of the shower a round throws back out of its hole.
const PIERCED_FAN: f32 = 0.95;

// ---------------------------------------------------------------------------------------
// The pieces
// ---------------------------------------------------------------------------------------

/// Which piece of a strike or a cannon's blast an entity is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmorFx {
    ContactFlash,
    CoreFlash,
    Burst,
    Smoke,
    Spark,
    Slug,
    Molten,
    MuzzleCone,
    BrakeJet,
    BarrelSmoke,
    GroundRing,
    GroundDust,
}

/// A fleck of hot steel: a streak that always lies along its flight, falls, skips off the
/// ground and cools.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct HotSpark {
    pub(crate) vel: Vec3,
    age: f32,
    life: f32,
    /// Length (m) at full speed.
    len: f32,
    full_speed: f32,
    gravity: f32,
    floor: f32,
    step: usize,
}

impl HotSpark {
    fn new(vel: Vec3, life: f32, len: f32, gravity: f32, floor: f32) -> Self {
        Self { vel, age: 0.0, life: life.max(0.05), len, full_speed: vel.length().max(0.1), gravity, floor, step: 0 }
    }

    /// Thickness and length now: it shortens as it slows and thins as it dies, but stays a
    /// streak.
    fn shape(&self) -> Vec3 {
        let u = (self.age / self.life).clamp(0.0, 1.0);
        let length = self.len * (self.vel.length() / self.full_speed).clamp(0.3, 1.0);
        let width = self.len.sqrt() * 0.85 * (1.0 - 0.65 * u * u);
        Vec3::new(width.min(length), width.min(length), length)
    }
}

/// The step of [`SPARK_HEAT`] a spark is at, `u` of the way through its life.
pub(crate) fn spark_heat_step(u: f32) -> usize {
    [0.16, 0.38, 0.64, 0.85].iter().take_while(|t| u >= **t).count()
}

fn spawn_spark(commands: &mut Commands, shared: &SharedAssets, hot: &HotFxAssets, at: Vec3, spark: HotSpark) {
    commands.spawn((
        Mesh3d(shared.spark_streak_mesh.clone()),
        MeshMaterial3d(hot.heat[0].clone()),
        Transform::from_translation(at).with_rotation(battle_fx::bore_rotation(spark.vel, 0.0)).with_scale(spark.shape()),
        bevy::pbr::NotShadowCaster,
        bevy::pbr::NotShadowReceiver,
        spark,
        ArmorFx::Spark,
        MapScopedEntity,
    ));
}

/// Fly, bounce, cool and retire every spark.
pub(crate) fn fly_hot_sparks(
    mut commands: Commands,
    time: Res<Time>,
    hot: Option<Res<HotFxAssets>>,
    mut sparks: Query<(Entity, &mut HotSpark, &mut Transform, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.05);
    for (entity, mut spark, mut tf, mut mat) in &mut sparks {
        spark.age += dt;
        if spark.age >= spark.life {
            commands.entity(entity).despawn_recursive();
            continue;
        }
        spark.vel.y -= spark.gravity * dt;
        spark.vel *= 1.0 - 0.9 * dt;
        tf.translation += spark.vel * dt;
        if tf.translation.y < spark.floor && spark.vel.y < 0.0 {
            tf.translation.y = spark.floor;
            spark.vel *= Vec3::new(0.6, -0.4, 0.6);
        }
        tf.rotation = battle_fx::bore_rotation(spark.vel, 0.0);
        tf.scale = spark.shape();
        let step = spark_heat_step(spark.age / spark.life);
        if step != spark.step {
            spark.step = step;
            if let Some(hot) = hot.as_deref() {
                mat.0 = hot.heat[step].clone();
            }
        }
    }
}

/// Pull (m/s²) on a deflected shell: enough to bend its path in the half second it shows.
pub(crate) const SLUG_GRAVITY: f32 = 14.0;
/// Longest a deflected shell is seen (s), and the shortest.
pub(crate) const SLUG_SECS: (f32, f32) = (0.35, 0.75);

/// A shell that bounced, still glowing, tumbling away on its arc. The entity points along
/// its flight; the body and the wake are its children.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DeflectedSlug {
    pub(crate) vel: Vec3,
    age: f32,
    pub(crate) life: f32,
    size: f32,
    floor: f32,
    /// Metres between the puffs of its smoke; `None` for no trail.
    trail_gap: Option<f32>,
    carry: f32,
    shed: u32,
    seed: u32,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlugPart {
    Body,
    Wake,
}

fn wake_transform(size: f32, len: f32) -> Transform {
    Transform::from_xyz(0.0, 0.0, len * 0.5).with_scale(Vec3::new(1.9 * size, 1.9 * size, len.max(0.05)))
}

fn spawn_slug(commands: &mut Commands, shared: &SharedAssets, hot: &HotFxAssets, at: Vec3, slug: DeflectedSlug) {
    let unlit = || (bevy::pbr::NotShadowCaster, bevy::pbr::NotShadowReceiver);
    commands
        .spawn((
            Transform::from_translation(at).with_rotation(battle_fx::bore_rotation(slug.vel, 0.0)),
            Visibility::default(),
            slug,
            ArmorFx::Slug,
            MapScopedEntity,
        ))
        .with_children(|parts| {
            parts.spawn((
                Mesh3d(hot.slug_mesh.clone()),
                MeshMaterial3d(hot.slug.clone()),
                Transform::from_scale(Vec3::splat(0.62 * slug.size)),
                unlit(),
                SlugPart::Body,
            ));
            parts.spawn((
                Mesh3d(shared.spark_streak_mesh.clone()),
                MeshMaterial3d(hot.heat[1].clone()),
                wake_transform(slug.size, 2.4 * slug.size),
                unlit(),
                SlugPart::Wake,
            ));
        });
}

/// Fly every deflected shell: it arcs, tumbles, skips once off the ground, sheds embers and
/// a thread of smoke, and burns out.
pub(crate) fn fly_deflected_slugs(
    mut commands: Commands,
    time: Res<Time>,
    shared: Res<SharedAssets>,
    hot: Option<Res<HotFxAssets>>,
    mut slugs: Query<(Entity, &mut DeflectedSlug, &mut Transform, Option<&Children>)>,
    mut parts: Query<(&SlugPart, &mut Transform), Without<DeflectedSlug>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.05);
    let hot = hot.map(|h| h.clone()).unwrap_or_default();
    for (entity, mut slug, mut tf, children) in &mut slugs {
        slug.age += dt;
        if slug.age >= slug.life {
            commands.entity(entity).despawn_recursive();
            continue;
        }
        let from = tf.translation;
        slug.vel.y -= SLUG_GRAVITY * dt;
        tf.translation += slug.vel * dt;
        if tf.translation.y < slug.floor && slug.vel.y < 0.0 {
            tf.translation.y = slug.floor;
            slug.vel *= Vec3::new(0.7, -0.45, 0.7);
        }
        tf.rotation = battle_fx::bore_rotation(slug.vel, 0.0);
        let left = 1.0 - slug.age / slug.life;
        // It holds its size, then burns out over the last fifth of the flight.
        let glow = (left * 5.0).min(1.0);
        for child in children.into_iter().flatten() {
            if let Ok((part, mut part_tf)) = parts.get_mut(*child) {
                match part {
                    SlugPart::Body => {
                        part_tf.rotate_local(Quat::from_euler(EulerRot::XYZ, 23.0 * dt, 9.0 * dt, 0.0));
                        part_tf.scale = Vec3::splat(0.62 * slug.size * glow);
                    }
                    SlugPart::Wake => *part_tf = wake_transform(slug.size * glow, 2.4 * slug.size * (0.4 + 0.6 * left)),
                }
            }
        }
        let Some(gap) = slug.trail_gap else {
            continue;
        };
        let mut carry = slug.carry;
        for at in trail_points(from, tf.translation, gap, &mut carry, 4) {
            slug.shed += 1;
            let r = |n: u32| chance(slug.seed, 400 + slug.shed * 4 + n);
            let wisp = PuffSpec::new(SmokeTone::WarmGray, 0.45 + 0.3 * r(0), 0.14 * slug.size, 0.5 * slug.size)
                .vel(slug.vel * 0.04)
                .fade_in(0.02)
                .opacity(0.4)
                .turbulence(0.15);
            let puff = spawn_volumetric_puff(&mut commands, &shared, at, wisp, r(1));
            commands.entity(puff).insert(ArmorFx::Smoke);
            if slug.shed.is_multiple_of(2) {
                let vel = slug.vel * 0.3 + Vec3::new(r(2) - 0.5, r(3) - 0.3, r(1) - 0.5) * 3.0;
                let ember = HotSpark::new(vel, 0.25 + 0.25 * r(0), 0.34 * slug.size, 9.0, slug.floor);
                spawn_spark(&mut commands, &shared, &hot, at, ember);
            }
        }
        slug.carry = carry;
    }
}

/// The glowing hole a round left: fixed in the hull's own frame, so it drives, turns and
/// rocks with it.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct MoltenHit {
    pub(crate) hull: Entity,
    pub(crate) local: Vec3,
    age: f32,
    pub(crate) life: f32,
    size: f32,
    step: usize,
}

/// How far (m) toward the camera a molten mark is drawn from its hole, so the plate round it
/// does not cut it.
pub(crate) const MOLTEN_LIFT_M: f32 = 0.3;

/// Keep every molten mark on its hull, facing the camera, cooling. One whose hull is gone
/// goes with it; one whose hull is hidden in the fog hides.
#[allow(clippy::type_complexity)]
pub(crate) fn hold_molten_hits(
    mut commands: Commands,
    time: Res<Time>,
    hot: Option<Res<HotFxAssets>>,
    cams: Query<&GlobalTransform, With<RtsCamera>>,
    hulls: Query<(&Transform, Option<&Visibility>), (With<SquadVisual>, Without<MoltenHit>)>,
    mut marks: Query<(Entity, &mut MoltenHit, &mut Transform, &mut Visibility, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    let cam = cams.iter().next().map(GlobalTransform::compute_transform);
    for (entity, mut mark, mut tf, mut shown, mut mat) in &mut marks {
        mark.age += time.delta_secs();
        let Some((hull, hull_shown)) = hulls.get(mark.hull).ok().filter(|_| mark.age < mark.life) else {
            commands.entity(entity).despawn_recursive();
            continue;
        };
        let at = hull.transform_point(mark.local);
        tf.translation = at;
        if let Some(cam) = cam {
            tf.translation += (cam.translation - at).normalize_or_zero() * MOLTEN_LIFT_M;
            tf.rotation = cam.rotation;
        }
        shown.set_if_neq(hull_shown.copied().unwrap_or_default());
        let u = mark.age / mark.life;
        tf.scale = Vec3::splat(mark.size * (1.0 - 0.3 * u));
        let step = ((u * MOLTEN_STEPS as f32) as usize).min(MOLTEN_STEPS - 1);
        if step != mark.step {
            mark.step = step;
            if let Some(hot) = hot.as_deref() {
                mat.0 = hot.molten[step].clone();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// A strike lands
// ---------------------------------------------------------------------------------------

/// One strike about to be drawn, in world space.
struct Landing<'a> {
    at: Vec3,
    normal: Vec3,
    flight: Vec3,
    floor: f32,
    /// Size against a 76 mm round's.
    k: f32,
    heavy: bool,
    /// Sparks it may throw.
    sparks: usize,
    /// Drawn in full, not only a flash and a few sparks.
    full: bool,
    quality: GraphicsQuality,
    strike: &'a ArmorStrike,
}

impl Landing<'_> {
    fn rand(&self, n: u32) -> f32 {
        chance(self.strike.seed, n)
    }
}

fn spawn_flash(commands: &mut Commands, shared: &SharedAssets, at: Vec3, dir: Vec3, size: f32, secs: f32, roll: f32, part: ArmorFx) {
    let mut card = muzzle_flash_bundle(shared, at, dir, size, roll);
    card.4.max_age = secs;
    commands.spawn((card, part, MapScopedEntity));
}

/// A tongue of flame `len` metres long along `dir`, gone after `secs`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_flame_tongue(
    commands: &mut Commands,
    hot: &HotFxAssets,
    at: Vec3,
    dir: Vec3,
    len: f32,
    secs: f32,
    roll: f32,
    part: ArmorFx,
) {
    commands.spawn((
        Mesh3d(hot.tongue_mesh.clone()),
        MeshMaterial3d(hot.flame.clone()),
        Transform::from_translation(at).with_rotation(battle_fx::bore_rotation(dir, roll * TAU)).with_scale(Vec3::splat(len)),
        bevy::pbr::NotShadowCaster,
        CombatVfxParticle {
            vel: dir * len * 1.5,
            age: 0.0,
            max_age: secs,
            start_scale: len,
            end_scale: len * 0.45,
            gravity: 0.0,
            spin: 0.0,
        },
        part,
        MapScopedEntity,
    ));
}

/// The shell glances off: a sharp flash, a fan of sparks the way it goes, and the shell.
fn spawn_deflection(commands: &mut Commands, shared: &SharedAssets, hot: &HotFxAssets, hit: &Landing) {
    let k = hit.k;
    let out = deflection(hit.flight, hit.normal, [hit.rand(0), hit.rand(1)]);
    if !hit.strike.hollow {
        spawn_flash(commands, shared, hit.at, out, 1.7 * k, 0.075, hit.rand(2), ArmorFx::ContactFlash);
        spawn_flash(commands, shared, hit.at, hit.normal, 0.9 * k, 0.05, hit.rand(3), ArmorFx::ContactFlash);
    }
    for i in 0..hit.sparks as u32 {
        let r = |n: u32| hit.rand(20 + i * 5 + n);
        let speed = (14.0 + 16.0 * r(2)) * (0.75 + 0.25 * k);
        let vel = in_cone(out, DEFLECTED_FAN, [r(0), r(1)]) * speed;
        let spark = HotSpark::new(vel, 0.25 + 0.35 * r(3), (0.8 + 0.7 * r(4)) * k, 13.0, hit.floor);
        spawn_spark(commands, shared, hot, hit.at, spark);
    }
    if !hit.full || hit.strike.hollow {
        return;
    }
    let trail_gap = match hit.quality {
        GraphicsQuality::Low => None,
        GraphicsQuality::Medium => Some(1.8),
        GraphicsQuality::High => Some(1.0),
    };
    let slug = DeflectedSlug {
        vel: out * (34.0 + 14.0 * hit.rand(5)),
        age: 0.0,
        life: SLUG_SECS.0 + (SLUG_SECS.1 - SLUG_SECS.0) * hit.rand(6),
        size: k,
        floor: hit.floor + 0.1,
        trail_gap,
        carry: 0.0,
        shed: 0,
        seed: hit.strike.seed,
    };
    spawn_slug(commands, shared, hot, hit.at + out * 0.3, slug);
}

/// The round goes through: a white core, flame off the plate, soot and a shower of sparks.
fn spawn_penetration(
    commands: &mut Commands,
    shared: &SharedAssets,
    hot: &HotFxAssets,
    fx: Option<&ExplosionFxAssets>,
    hit: &Landing,
) {
    let k = hit.k;
    let away = hit.normal;
    for i in 0..hit.sparks as u32 {
        let r = |n: u32| hit.rand(20 + i * 5 + n);
        let vel = in_cone(away + Vec3::Y * 0.6, PIERCED_FAN, [r(0), r(1)]) * (6.0 + 9.0 * r(2)) * (0.8 + 0.2 * k);
        let spark = HotSpark::new(vel, 0.5 + 0.6 * r(3), (0.45 + 0.45 * r(4)) * k, 13.0, hit.floor);
        spawn_spark(commands, shared, hot, hit.at, spark);
    }
    if hit.strike.hollow {
        return;
    }
    spawn_flash(commands, shared, hit.at, away, 2.3 * k, 0.1, hit.rand(2), ArmorFx::CoreFlash);
    if !hit.full {
        return;
    }
    let (tongues, puffs) = match hit.quality {
        GraphicsQuality::Low => (1, 2),
        GraphicsQuality::Medium => (2, 3),
        GraphicsQuality::High => (3, 4),
    };
    let more = usize::from(hit.heavy) * 2;
    for i in 0..(tongues + more) as u32 {
        let r = |n: u32| hit.rand(300 + i * 4 + n);
        let dir = in_cone(away + Vec3::Y * 0.25, 0.6, [r(0), r(1)]);
        let len = (1.5 + 0.9 * r(2)) * k * if hit.heavy { 1.35 } else { 1.0 };
        spawn_flame_tongue(commands, hot, hit.at, dir, len, 0.14 + 0.1 * r(3), r(1), ArmorFx::Burst);
    }
    if let Some(fx) = fx {
        let flash = ExplosionFxSprite::puff(ExplosionFxLayer::Flash, 0.11, 1.7 * k, 1.5);
        battle_fx::spawn_fx_sprite(commands, fx, hit.at, flash, hit.rand(4));
        let balls = if hit.quality == GraphicsQuality::Low { 1 } else { 2 } + usize::from(hit.heavy);
        for i in 0..balls as u32 {
            let r = |n: u32| hit.rand(340 + i * 3 + n);
            let mut ball = ExplosionFxSprite::puff(ExplosionFxLayer::Fireball, 0.32 + 0.16 * r(0), 0.95 * k, 2.1);
            ball.vel = in_cone(away + Vec3::Y * 0.4, 0.5, [r(1), r(2)]) * 3.2 * k;
            ball.drag = 1.8;
            ball.age = -0.03 * i as f32;
            battle_fx::spawn_fx_sprite(commands, fx, hit.at + away * 0.2, ball, r(0));
        }
    }
    for i in 0..(puffs + more) as u32 {
        let r = |n: u32| hit.rand(360 + i * 3 + n);
        let vel = away * (1.9 - 0.25 * i as f32) * k + Vec3::new(r(0) - 0.5, 1.2 + 0.5 * i as f32, r(1) - 0.5);
        let soot = PuffSpec::new(SmokeTone::DarkSoot, 1.5 + 0.35 * i as f32 + 0.4 * k, 0.55 * k, (2.1 + 0.3 * i as f32) * k)
            .vel(vel)
            .buoyancy(0.55)
            .drag(1.1)
            .fade_in(0.06)
            .opacity(0.85)
            .turbulence(0.35)
            .spin((r(2) - 0.5) * 0.8);
        let puff = spawn_volumetric_puff(commands, shared, hit.at + away * 0.15, soot, r(2));
        commands.entity(puff).insert(ArmorFx::Smoke);
    }
}

/// Strikes on their way and what was last read from the sim.
#[derive(Default)]
pub(crate) struct StrikeLog {
    tick: Option<u64>,
    wrecks: HashSet<u32>,
    pending: Vec<ArmorStrike>,
}

/// Furthest the sim runs between two reads; past it, or backwards, the replay was moved.
const LONGEST_STEP_TICKS: u64 = 16;

impl StrikeLog {
    fn read(&mut self, world: &SimWorld, viewer: Option<u8>) {
        if self.tick == Some(world.tick) {
            return;
        }
        let steady = self.tick.is_some_and(|t| world.tick > t && world.tick - t <= LONGEST_STEP_TICKS);
        let wrecks: HashSet<u32> = world.wrecks.iter().map(|w| w.id).collect();
        let fresh = if steady { wrecks.difference(&self.wrecks).copied().collect() } else { HashSet::new() };
        if !steady {
            self.pending.clear();
        }
        self.tick = Some(world.tick);
        self.wrecks = wrecks;
        self.pending.extend(armor_strikes(world, viewer, &fresh));
    }
}

/// Half extents (width, length) of a wreck, whose squad the sim has already dropped.
const WRECK_HALF_M: (f32, f32) = (1.5, 3.0);

/// Draw each strike when its round arrives, on the hull as it stands then.
#[allow(clippy::too_many_arguments)]
pub(crate) fn land_armor_strikes(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    options: Option<Res<GameOptions>>,
    hot: Option<Res<HotFxAssets>>,
    fx: Option<Res<ExplosionFxAssets>>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    mut lights: Option<ResMut<MuzzleLightPool>>,
    mut log: Local<StrikeLog>,
    hulls: Query<(Entity, &SquadVisual, &Transform)>,
) {
    let world = &sim.world;
    for strike in &mut log.pending {
        strike.after -= time.delta_secs();
    }
    log.read(world, crate::pov_team(sim.fog_pov));
    if log.pending.iter().all(|s| s.after > 0.0) {
        return;
    }
    let landed: Vec<ArmorStrike> = log.pending.iter().copied().filter(|s| s.after <= 0.0).collect();
    log.pending.retain(|s| s.after > 0.0);

    let quality = battle_fx::quality_of(options.as_deref());
    let limits = armor_fx_limits(quality);
    let hot = hot.map(|h| h.clone()).unwrap_or_default();
    // Volleys that land together share the sparks, so the last tank struck gets its own.
    let share = (limits.sparks / landed.len()).max(3);
    for (i, strike) in landed.iter().enumerate() {
        let (pose, half, plates, mark_on) = match strike.struck {
            StruckArmor::Hull(id) => {
                let Some(squad) = world.squads.get(&id) else {
                    continue;
                };
                let drawn = hulls.iter().find(|(_, v, _)| v.squad_id == id);
                let pose = drawn.map_or_else(
                    || standing(world, squad.x, squad.z, squad.facing_yaw),
                    |(_, _, tf)| *tf,
                );
                let plates = unit_lib.as_deref().and_then(|l| l.plates.get(&crate::squad_art_kind(world, squad)));
                (pose, world.vehicle_hull_half(squad), plates, drawn.map(|(e, ..)| e))
            }
            StruckArmor::Wreck { x, z, yaw } => (standing(world, x, z, yaw), WRECK_HALF_M, None, None),
        };
        let to_hull = pose.compute_affine().inverse();
        let aim = to_hull.transform_point3(Vec3::new(strike.at.x, pose.translation.y, strike.at.y));
        let along = to_hull.transform_vector3(strike.flight);
        let r = |n: u32| chance(strike.seed, n);
        let side = struck_side(half, Vec2::new(aim.x, aim.z), Vec2::new(along.x, along.z));
        let plate = plates
            .and_then(|p| p.near(side, r(7), r(8)))
            .unwrap_or_else(|| boxed_plate(half, side, [r(7), r(8)]));
        let kill = matches!(strike.struck, StruckArmor::Wreck { .. });
        let k = strike_scale(strike.bore_mm) * if kill { 1.3 } else { 1.0 };
        let hit = Landing {
            at: pose.transform_point(plate.at),
            normal: pose.rotation * thrown_off(side, plate.normal),
            flight: strike.flight,
            floor: pose.translation.y + 0.04,
            k,
            heavy: kill || strike.bore_mm >= HEAVY_BORE_MM,
            sparks: strike_spark_count(quality, strike.bore_mm, strike.through).min(share),
            full: i < limits.full_strikes,
            quality,
            strike,
        };
        if strike.through {
            spawn_penetration(&mut commands, &shared, &hot, fx.as_deref(), &hit);
            if let Some(hull) = mark_on {
                let big = ((strike.bore_mm - 20.0) / 102.0).clamp(0.0, 1.0);
                let mark = MoltenHit { hull, local: plate.at, age: 0.0, life: 1.0 + 0.8 * big, size: 0.42 * k, step: 0 };
                commands.spawn((
                    Mesh3d(hot.molten_mesh.clone()),
                    MeshMaterial3d(hot.molten[0].clone()),
                    Transform::from_translation(hit.at).with_scale(Vec3::splat(mark.size)),
                    Visibility::default(),
                    bevy::pbr::NotShadowCaster,
                    bevy::pbr::NotShadowReceiver,
                    mark,
                    ArmorFx::Molten,
                    MapScopedEntity,
                ));
            }
        } else {
            spawn_deflection(&mut commands, &shared, &hot, &hit);
        }
        if i < limits.lights
            && let Some(pool) = lights.as_deref_mut()
        {
            let (lumens, range, secs) = if strike.through { (900_000.0, 13.0, 0.12) } else { (450_000.0, 10.0, 0.08) };
            let kill = if kill { 1.6 } else { 1.0 };
            pool.flash(hit.at + hit.normal * 0.5, lumens * k * kill, range * k.sqrt(), secs);
        }
    }
}

/// The pose of a vehicle the sim stands at `(x, z)`.
fn standing(world: &SimWorld, x: f32, z: f32, yaw: f32) -> Transform {
    Transform::from_xyz(x, world.surface_at(x, z), z).with_rotation(Quat::from_rotation_y(yaw))
}

/// Hold the sparks, shells, marks and smoke to the graphics quality's numbers: the ones
/// nearest their end go first.
pub(crate) fn cap_armor_fx(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    sparks: Query<(Entity, &HotSpark)>,
    slugs: Query<(Entity, &DeflectedSlug)>,
    marks: Query<(Entity, &MoltenHit)>,
    puffs: Query<(Entity, &VolumetricPuff), With<ArmorFx>>,
) {
    let limits = armor_fx_limits(battle_fx::quality_of(options.as_deref()));
    let mut gone = Vec::new();
    if sparks.iter().len() > limits.sparks {
        gone.extend(over_cap(sparks.iter().map(|(e, s)| (e, s.age / s.life)).collect(), limits.sparks));
    }
    if slugs.iter().len() > limits.slugs {
        gone.extend(over_cap(slugs.iter().map(|(e, s)| (e, s.age / s.life)).collect(), limits.slugs));
    }
    if marks.iter().len() > limits.marks {
        gone.extend(over_cap(marks.iter().map(|(e, m)| (e, m.age / m.life)).collect(), limits.marks));
    }
    if puffs.iter().len() > limits.puffs {
        gone.extend(over_cap(puffs.iter().map(|(e, p)| (e, p.age / p.spec.max_age)).collect(), limits.puffs));
    }
    for entity in gone {
        if let Some(entity) = commands.get_entity(entity) {
            entity.despawn_recursive();
        }
    }
}
