//! Illumination flares under their parachutes: a mortar's, an Early Warning's, a tripped wire's.
//!
//! The sim keeps the ground a flare lights and for how long; the flare itself is drawn here from
//! those numbers. Its age is the match's own, so it hangs still in a pause, sinks faster in a
//! fast replay, is where it should be after a jump or a late join, and is gone with the ground
//! it lit. Its glow and its light are put on the [`FxCanvas`] each frame and cannot outlive it.
//!
//! Retail's flare (`attrib/ebps/props/mortar_flare_marker_ability_mp`) opens lower than the
//! command camera flies (`paradrop_action/drop_height`), so the player looks down on its canopy.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use poz2_sim::SimWorld;

use crate::battlefield_jump::BattleTime;
use crate::flame_streams::match_secs;
use crate::fx_canvas::{FxCanvas, FxLight, Sheet, Sprite};
use crate::graphics_presets::GraphicsQuality;
use crate::ice_surface::SurfaceHeight as _;
use crate::{
    CombatVfxState, GameOptions, MapScopedEntity, PuffSpec, SharedAssets, SimPoseInterpolation, SimResource, SmokeTone, battle_fx,
    pov_team, spawn_volumetric_puff,
};

/// How high over the ground (m) a mortar's flare opens.
pub(crate) const KIT_FLARE_POP_M: f32 = 18.0;
/// Seconds the canopy takes to fill, and a burnt-out flare to come down and fold.
const OPENING_SECS: f32 = 0.7;
const SPENT_SECS: f32 = 2.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlareKind {
    /// Fired from a mortar or from off the map.
    Mortar,
    /// Shot up by a tripped wire or a flare trap: smaller and lower.
    Trip,
}

impl FlareKind {
    /// Height (m) it opens at and has sunk to when it burns out.
    fn heights(self) -> (f32, f32) {
        match self {
            Self::Mortar => (KIT_FLARE_POP_M, 4.0),
            Self::Trip => (11.0, 7.0),
        }
    }

    fn size(self) -> f32 {
        match self {
            Self::Mortar => 1.0,
            Self::Trip => 0.7,
        }
    }

    /// Peak light (lumens) and its reach (m): the ground the sim uncovers, seen from above.
    fn light(self) -> (f32, f32) {
        match self {
            Self::Mortar => (16_000_000.0, 60.0),
            Self::Trip => (6_000_000.0, 42.0),
        }
    }
}

/// A flare in the air. Its root is the crown of its harness, under which the star swings.
#[derive(Component, Debug, Clone)]
pub(crate) struct ParachuteFlare {
    kind: FlareKind,
    /// The spot it lights.
    x: f32,
    z: f32,
    /// When it opened, on the match's clock, and how long it burns (s).
    opened: f64,
    life: f32,
    seed: f32,
    smoke_owed: f32,
    /// It lives by ground the sim keeps lit, and goes out with it.
    by_sim: bool,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlarePart {
    Canopy,
    Lines,
    Canister,
}

/// Opens a flare over (`x`, `z`) that has `left` of its `life` seconds to burn.
#[allow(clippy::too_many_arguments)]
fn open_flare(commands: &mut Commands, now: f64, kind: FlareKind, x: f32, z: f32, life: f32, left: f32, by_sim: bool) {
    let seed = ((x * 0.137 + z * 0.291 + now as f32 * 0.071).sin() * 43.7).fract().abs();
    let flare = ParachuteFlare { kind, x, z, opened: now - f64::from(life - left), life, seed, smoke_owed: 0.0, by_sim };
    commands.spawn((flare, Transform::default(), Visibility::Hidden, MapScopedEntity));
}

/// A flare the sim keeps no single circle for: one of an Early Warning's.
pub(crate) fn open_called_flare(commands: &mut Commands, world: &SimWorld, x: f32, z: f32) {
    let secs = poz2_sim::KIT_FLARE_REVEAL_SECS;
    open_flare(commands, match_secs(world, None), FlareKind::Mortar, x, z, secs, secs, false);
}

// ---------------------------------------------------------------------------------------
// Shapes
// ---------------------------------------------------------------------------------------

/// Radius (m) of the canopy, and how far under its hem the star burns.
const CANOPY_RADIUS_M: f32 = 1.35;
const LINES_M: f32 = 2.7;
/// Panels of the canopy; a seam and a shroud line between every two.
const PANELS: usize = 12;
const PANEL_CUTS: usize = 6;
const RINGS: usize = 9;
/// Where the lines meet, over the star.
const HARNESS_M: f32 = 0.55;

#[derive(Default)]
struct Shape {
    pos: Vec<[f32; 3]>,
    color: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Shape {
    /// A round bar from `a` to `b`, `sides` faces about.
    fn bar(&mut self, a: Vec3, b: Vec3, radii: (f32, f32), sides: u32, shade: f32) {
        let axis = (b - a).normalize_or(Vec3::Y);
        let (u, v) = axis.any_orthonormal_pair();
        let base = self.pos.len() as u32;
        for (at, r) in [(a, radii.0), (b, radii.1)] {
            for k in 0..sides {
                let (sin, cos) = (k as f32 / sides as f32 * TAU).sin_cos();
                self.pos.push((at + (u * cos + v * sin) * r).to_array());
                self.color.push([shade, shade, shade, 1.0]);
            }
        }
        for k in 0..sides {
            let next = (k + 1) % sides;
            let [p, q, r, s] = [base + k, base + next, base + sides + next, base + sides + k];
            self.idx.extend([p, q, r, p, r, s]);
        }
    }

    fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; self.pos.len()]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.color);
        mesh.insert_indices(Indices::U32(self.idx));
        mesh.compute_smooth_normals();
        mesh
    }
}

/// How far round a panel `cut` is from its seams: 0 on a seam, 1 in the middle.
fn billow(cut: usize) -> f32 {
    ((cut % PANEL_CUTS) as f32 / PANEL_CUTS as f32 * PI).sin()
}

/// A point on the canopy: `ring` 0 at the vent in its crown, `RINGS` at its hem.
fn canopy_point(ring: usize, cut: usize) -> Vec3 {
    let down = ring as f32 / RINGS as f32;
    let (sin, cos) = (0.13 + down * 1.42).sin_cos();
    let full = billow(cut);
    // Cloth bellies out between the seams, the more the lower, and the hem is drawn up there.
    let r = CANOPY_RADIUS_M * sin * (0.93 + 0.09 * full * down);
    let y = CANOPY_RADIUS_M * (0.72 * cos + 0.10 * full * down.powi(4));
    let a = cut as f32 / (PANELS * PANEL_CUTS) as f32 * TAU;
    Vec3::new(a.sin() * r, y + LINES_M, a.cos() * r)
}

/// The dome: panels bellying between dark seams, every second one of a warmer cloth.
pub(crate) fn canopy_mesh() -> Mesh {
    let round = PANELS * PANEL_CUTS;
    let mut shape = Shape::default();
    for ring in 0..=RINGS {
        for cut in 0..=round {
            shape.pos.push(canopy_point(ring, cut).to_array());
            let seam = cut % PANEL_CUTS == 0;
            let cloth = if (cut / PANEL_CUTS).is_multiple_of(2) { [0.95, 0.93, 0.86] } else { [0.80, 0.77, 0.68] };
            let shade = if seam { 0.42 } else if ring == 0 || ring == RINGS { 0.62 } else { 1.0 };
            shape.color.push([cloth[0] * shade, cloth[1] * shade, cloth[2] * shade, 1.0]);
        }
    }
    let row = (round + 1) as u32;
    for ring in 0..RINGS as u32 {
        for cut in 0..round as u32 {
            let k = ring * row + cut;
            shape.idx.extend([k, k + row, k + row + 1, k, k + row + 1, k + 1]);
        }
    }
    shape.mesh()
}

/// A shroud line from every seam at the hem down to the harness, and the riser under it.
pub(crate) fn lines_mesh() -> Mesh {
    let mut shape = Shape::default();
    let harness = Vec3::Y * HARNESS_M;
    for panel in 0..PANELS {
        let hem = canopy_point(RINGS, panel * PANEL_CUTS);
        shape.bar(harness, hem, (0.018, 0.018), 3, 1.0);
        // The seam goes on over the cloth as a cord.
        for ring in 0..RINGS {
            let out = |ring: usize| {
                let p = canopy_point(ring, panel * PANEL_CUTS);
                p + Vec3::new(p.x, 0.3, p.z).normalize_or(Vec3::Y) * 0.012
            };
            shape.bar(out(ring), out(ring + 1), (0.016, 0.016), 3, 0.6);
        }
    }
    shape.bar(harness, Vec3::Y * 0.3, (0.022, 0.022), 5, 0.7);
    shape.mesh()
}

/// The burning canister: a steel tube with a cap and a rim, its mouth down.
pub(crate) fn canister_mesh() -> Mesh {
    let mut shape = Shape::default();
    let at = |y: f32| Vec3::Y * y;
    shape.bar(at(0.06), at(0.40), (0.095, 0.095), 12, 0.5);
    shape.bar(at(0.40), at(0.47), (0.095, 0.03), 12, 0.8);
    shape.bar(at(0.34), at(0.37), (0.112, 0.112), 12, 0.9);
    shape.bar(at(0.05), at(0.11), (0.118, 0.112), 12, 0.25);
    shape.mesh()
}

#[derive(Resource, Default, Clone)]
pub(crate) struct FlareArt {
    meshes: [Handle<Mesh>; 3],
    materials: [Handle<StandardMaterial>; 3],
}

pub(crate) struct ParachuteFlarePlugin;

impl Plugin for ParachuteFlarePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FlareArt>().add_systems(Startup, set_up_flare_art);
    }
}

fn set_up_flare_art(mut art: ResMut<FlareArt>, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<StandardMaterial>>) {
    art.meshes = [canopy_mesh(), lines_mesh(), canister_mesh()].map(|m| meshes.add(m));
    art.materials = [
        StandardMaterial {
            base_color: Color::srgb(0.93, 0.91, 0.84),
            perceptual_roughness: 0.92,
            reflectance: 0.2,
            // Silk: the star under it shows through.
            diffuse_transmission: 0.45,
            cull_mode: None,
            double_sided: true,
            ..default()
        },
        StandardMaterial {
            base_color: Color::srgb(0.62, 0.58, 0.48),
            perceptual_roughness: 0.95,
            cull_mode: None,
            double_sided: true,
            ..default()
        },
        StandardMaterial {
            base_color: Color::srgb(0.46, 0.47, 0.44),
            perceptual_roughness: 0.45,
            metallic: 0.2,
            cull_mode: None,
            double_sided: true,
            ..default()
        },
    ]
    .map(|m| materials.add(m));
}

// ---------------------------------------------------------------------------------------
// Flight
// ---------------------------------------------------------------------------------------

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Light left (0..1) of a flare `age` seconds into its `life`: full for most of the burn, then
/// it gutters.
pub(crate) fn flare_light_fraction(age: f32, life: f32) -> f32 {
    let u = age / life.max(1.0e-3);
    if (0.0..1.0).contains(&u) { smooth(0.0, 0.25, age) * (1.0 - smooth(0.78, 1.0, u)) } else { 0.0 }
}

impl ParachuteFlare {
    fn age(&self, now: f64) -> f32 {
        (now - self.opened) as f32
    }

    /// Where the star is over the ground at `age`, and how the flare hangs: it swings to and fro
    /// under its canopy while the wind carries it.
    pub(crate) fn hangs(&self, age: f32) -> (Vec3, Quat) {
        let (top, low) = self.kind.heights();
        let burn = age.clamp(0.0, self.life);
        // It falls faster until the canopy has filled.
        let sunk = 1.1 * (1.0 - (-burn / 0.8).exp());
        let up = top - sunk - (top - low - 1.1) * burn / self.life;
        let up = up - 1.8 * (age - self.life).max(0.0);
        let ph = self.seed * TAU;
        let wind = Vec2::from_angle(ph) * 1.6 * (burn / self.life - 0.35);
        let calm = 0.6 + 0.4 * (-burn / 5.0).exp();
        let swing = Quat::from_rotation_x(0.16 * calm * (age * TAU / 3.7 + ph).sin())
            * Quat::from_rotation_z(0.13 * calm * (age * TAU / 4.6 + ph * 1.7).sin());
        let turn = Quat::from_rotation_y(ph + 0.12 * age);
        // It swings about the canopy, not about the star.
        let hub = Vec3::Y * LINES_M * self.kind.size();
        let at = Vec3::new(wind.x, up, wind.y) + hub - swing * hub;
        (at, swing * turn)
    }
}

/// One flare the sim has burning: where, of what kind, and its seconds left.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Burning {
    team: u8,
    kind: FlareKind,
    x: f32,
    z: f32,
    life: f32,
    left: f32,
}

/// Whether a wire tripped at (`x`, `z`) still burns.
pub(crate) fn wire_burns_at(world: &SimWorld, x: f32, z: f32) -> bool {
    world.tripwire_flares.iter().any(|f| f.burning_secs.is_some() && (f.x - x).abs() < 0.5 && (f.z - z).abs() < 0.5)
}

/// Every flare the sim has burning. It keeps lit circles, not flares: a mortar's is told by its
/// size and time, and from the circle round a marked vehicle by the mark.
fn burning_flares(world: &SimWorld) -> Vec<Burning> {
    let (kit, trip) = (poz2_sim::KIT_FLARE_REVEAL_SECS, poz2_sim::TRIPWIRE_FLARE_REVEAL_SECS);
    let wires = world.tripwire_flares.iter().filter_map(|f| {
        let left = f.burning_secs?;
        Some(Burning { team: f.team, kind: FlareKind::Trip, x: f.x, z: f.z, life: trip, left })
    });
    let circles = world.recon_reveals.iter().filter_map(|r| {
        let sized = (r.radius - poz2_sim::KIT_FLARE_REVEAL_RADIUS_M).abs() < 1.0e-3;
        let marked = || world.m23.marked.values().any(|m| (m - r.remaining_secs).abs() < 0.3);
        if !sized || r.remaining_secs > kit + 0.01 || wire_burns_at(world, r.x, r.z) || marked() {
            return None;
        }
        Some(Burning { team: r.team, kind: FlareKind::Mortar, x: r.x, z: r.z, life: kit, left: r.remaining_secs })
    });
    wires.chain(circles).collect()
}

/// Hangs a flare over every spot the sim has lit by one, moves and lights those in the air, and
/// takes down those that are spent or were never fired in the match now shown.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_parachute_flares(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    options: Option<Res<GameOptions>>,
    art: Option<Res<FlareArt>>,
    shared: Option<Res<SharedAssets>>,
    mut canvas: Option<ResMut<FxCanvas>>,
    mut vfx: ResMut<CombatVfxState>,
    mut flares: Query<(Entity, &mut ParachuteFlare, &mut Transform, &mut Visibility, Has<Children>), Without<FlarePart>>,
    mut parts: Query<(&ChildOf, &FlarePart, &mut Transform), Without<ParachuteFlare>>,
    mut watched: Local<Option<f64>>,
) {
    let world = &sim.world;
    let now = match_secs(world, interp.as_deref());
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.1) };
    // Whether this is the frame after the last one, not another match or a jump in a replay.
    let ran_on = watched.replace(now).is_some_and(|was| (-0.2..1.0).contains(&(now - was)));
    let viewer = pov_team(sim.fog_pov);
    let quality = battle_fx::quality_of(options.as_deref());

    let mut unseen = burning_flares(world);
    for (entity, flare, ..) in &flares {
        let age = flare.age(now);
        let mine = unseen.iter().position(|b| {
            (b.x - flare.x).abs() < 0.5
                && (b.z - flare.z).abs() < 0.5
                && ((b.life - b.left) - age).abs() < 1.0 + (b.life - flare.life).abs()
        });
        if let Some(i) = mine.filter(|_| flare.by_sim) {
            unseen.swap_remove(i);
        } else if (flare.by_sim && age < flare.life - 0.6) || age < -0.3 || age > flare.life + SPENT_SECS {
            commands.entity(entity).despawn();
        }
    }
    for b in unseen {
        // An enemy's flare is seen from the moment the ground under it is.
        if viewer.is_some_and(|v| v != b.team && b.kind == FlareKind::Mortar && !world.is_point_revealed_to_team(v, b.x, b.z)) {
            continue;
        }
        // A flare trap's circle has a tripped wire's time. Seen as it opens, it is told by that.
        let trip = poz2_sim::TRIPWIRE_FLARE_REVEAL_SECS;
        let trap = ran_on && b.kind == FlareKind::Mortar && (b.left - trip).abs() < 0.3;
        let (kind, life) = if trap { (FlareKind::Trip, trip) } else { (b.kind, b.life) };
        open_flare(&mut commands, now, kind, b.x, b.z, life, b.left.min(life), true);
    }

    let art = art.map(|a| a.clone()).unwrap_or_default();
    for (entity, mut flare, mut place, mut shown, built) in &mut flares {
        let age = flare.age(now);
        if !(-0.3..=flare.life + SPENT_SECS).contains(&age) {
            continue;
        }
        if !built {
            commands.entity(entity).with_children(|root| {
                for (i, part) in [FlarePart::Canopy, FlarePart::Lines, FlarePart::Canister].into_iter().enumerate() {
                    root.spawn((
                        Mesh3d(art.meshes[i].clone()),
                        MeshMaterial3d(art.materials[i].clone()),
                        Transform::default(),
                        bevy::light::NotShadowCaster,
                        part,
                    ));
                }
            });
        }
        let size = flare.kind.size();
        let (at, hangs) = flare.hangs(age);
        let ground = world.surface_at(flare.x, flare.z);
        let mut star = Vec3::new(flare.x, ground, flare.z) + at;
        // A spent one comes to rest instead of going through the ground.
        star.y = star.y.max(ground + 0.15);
        *place = Transform { translation: star, rotation: hangs, scale: Vec3::splat(size) };
        shown.set_if_neq(Visibility::Inherited);
        let Some(canvas) = canvas.as_deref_mut() else { continue };
        let left = flare_light_fraction(age, flare.life);
        if left > 0.0 {
            burn_star(canvas, &flare, star, hangs, age, left, entity.to_bits());
        }
        // Smoke pours off the star and is left behind as it sinks and drifts.
        let Some(shared) = shared.as_deref() else { continue };
        let a_second = match quality {
            GraphicsQuality::UltraLow => 1.4,
            GraphicsQuality::Low => 2.0,
            GraphicsQuality::Medium => 3.5,
            GraphicsQuality::High => 5.5,
        };
        // The shell that threw it out leaves a ball of smoke.
        let burst = if !built && age < OPENING_SECS { 4.0 } else { 0.0 };
        flare.smoke_owed += burst + dt * a_second * if left > 0.05 { 1.0 } else { 0.0 };
        let ph = flare.seed * TAU;
        while flare.smoke_owed >= 1.0 {
            flare.smoke_owed -= 1.0;
            let mut any = || vfx.next_f32() - 0.5;
            let vel = Vec3::new(0.45 * ph.cos() + 0.3 * any(), 1.15 + 0.4 * any(), 0.45 * ph.sin() + 0.3 * any());
            let spec = PuffSpec::new(SmokeTone::CoolGray, 5.0 + 2.0 * any(), 0.28 * size, 2.3 * size)
                .vel(vel)
                .buoyancy(0.10)
                .drag(0.35)
                .fade_in(0.12)
                .opacity(0.42)
                .turbulence(0.7)
                .spin(0.7 * any());
            // Out past the canopy's hem, not up through its cloth.
            let beside = Vec3::new(ph.cos(), 0.35, ph.sin()) * 0.3 * size;
            spawn_volumetric_puff(&mut commands, shared, star + beside, spec, vfx.next_f32());
        }
    }
    // The canopy fills with a jerk, breathes, and folds once the star is out.
    for (parent, part, mut place) in &mut parts {
        let Ok((_, flare, ..)) = flares.get(parent.parent()) else { continue };
        if *part == FlarePart::Canister {
            continue;
        }
        let age = flare.age(now);
        let open = (age / OPENING_SECS).clamp(0.0, 1.0);
        let fill = 0.18 + 0.82 * (1.0 - (1.0 - open).powi(3)) + 0.10 * (open * PI).sin() * open;
        let spent = smooth(0.2, SPENT_SECS, age - flare.life);
        let breath = 1.0 + 0.025 * (age * 2.6 + flare.seed * TAU).sin();
        let wide = fill * breath * (1.0 - 0.45 * spent);
        place.scale = Vec3::new(wide, (1.15 - 0.15 * fill) * (1.0 - 0.7 * spent) / breath, wide);
    }
}

/// The burning star of `flare`, `left` of its light still in it, and the light it throws.
fn burn_star(canvas: &mut FxCanvas, flare: &ParachuteFlare, star: Vec3, hangs: Quat, age: f32, left: f32, key: u64) {
    let size = flare.kind.size();
    let ph = flare.seed * TAU;
    let flicker = 0.90 + 0.06 * (age * 23.0 + ph).sin() + 0.04 * (age * 51.0 + ph * 3.0).cos();
    // Gutters: long dips at the end.
    let flicker = if left < 0.95 { flicker * (0.72 + 0.28 * (age * 9.0).sin()) } else { flicker };
    let pop = 1.0 + 1.6 * (1.0 - smooth(0.0, 0.35, age));
    let glow = |wide: f32, tint: [f32; 3], fade: f32| Sprite {
        at: star,
        size: Vec2::splat(wide * size),
        tint,
        fade: fade * left * flicker,
        ..default()
    };
    canvas.sprite(Sheet::Glow, glow(11.0 * pop, [1.0, 0.72, 0.38], 0.24));
    canvas.sprite(Sheet::Glow, glow(4.2 * pop, [1.6, 1.15, 0.64], 0.75));
    canvas.sprite(Sheet::Glow, Sprite { cover: 0.6, ..glow(1.5 * pop, [11.0, 9.6, 7.0], 1.0) });
    for (turn, wide) in [(0.21, 5.2), (-0.33, 3.6)] {
        canvas.sprite(Sheet::Rays, Sprite { roll: ph + age * turn, ..glow(wide * pop, [1.5, 1.25, 0.85], 0.55) });
    }
    // White-hot drops running off the mouth of the canister.
    for k in 0..9 {
        let turn = age * 1.25 + k as f32 / 9.0 + flare.seed;
        let (u, n) = (turn.fract(), turn.floor() + k as f32 * 17.0);
        let off = Vec2::from_angle(n * 2.4) * (0.15 + 0.5 * (n * 0.618).fract());
        let fall = hangs * Vec3::new(off.x * u, -0.1, off.y * u) - Vec3::Y * 2.6 * u * u;
        canvas.sprite(
            Sheet::Glow,
            Sprite {
                at: star + fall * size,
                size: Vec2::new(0.24, 0.09) * size,
                axis: Some(Vec3::new(off.x, -0.4 - 5.0 * u, off.y)),
                tint: [8.0 - 3.0 * u, 6.0 - 3.6 * u, 3.6 - 3.0 * u],
                fade: (1.0 - u) * left,
                cover: 0.4,
                ..default()
            },
        );
    }
    let (lumens, range) = flare.kind.light();
    canvas.light(FxLight {
        key,
        // Under the star, so that the canister does not take most of it.
        at: star - Vec3::Y * 0.9 * size,
        color: [1.0, 0.80, 0.52],
        lumens: lumens * left * flicker,
        range,
        needed: true,
    });
}

#[cfg(test)]
#[path = "parachute_flare_tests.rs"]
mod tests;
