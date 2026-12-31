//! Knocked-out vehicles that look the part.
//!
//! A wreck was the whole, healthy model painted flat black. Here every wreck is worked out from
//! its id, the same on every client and after every load or seek: how much of its paint is
//! left, where it burned, which plates were holed, whether its ammunition went up and took the
//! turret along or the turret still sits there, askew, its gun drooping, and what was blown off
//! it. Retail has a burnt skin for most vehicles; where that is laid out like the healthy one
//! it shows through round the fires ([`skin_of`]).
//!
//! What burns on it is drawn by [`burn_wrecks`], for whoever sees the spot, and no more of it
//! than the graphics quality allows.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use poz2_sim::{Faction, TankWreck};

use crate::battlefield_jump::BattleTime;
use crate::battle_fx::{self, BuildingFireFxAssets, BuildingFireSheet, BuildingFireSprite};
use crate::engine_helpers::add_shader;
use crate::graphics_presets::GraphicsQuality;
use crate::lobby::GameOptions;
use crate::units::TurretShape;
use crate::{CombatVfxState, PuffSpec, SharedAssets, SimResource, SmokeTone, debris_fx};

const WRECK_SHADER: Handle<Shader> = crate::handle_from_u128(0x941B_11D0_0525_4C3E_9B7F_61D2_A4E8_3310);
const WRECK_WESL: &str = include_str!("tank_wreck.wesl");

/// Registers the wreck material, its shader and the loose pieces. Add after `DefaultPlugins`.
pub(crate) struct TankWreckPlugin;

impl Plugin for TankWreckPlugin {
    fn build(&self, app: &mut App) {
        add_shader(&mut app.world_mut().resource_mut(), &WRECK_SHADER, WRECK_WESL, "tank_wreck.wesl");
        app.add_plugins(MaterialPlugin::<WreckMaterial>::default()).add_systems(Startup, make_wreck_pieces);
    }
}

// ----- The burnt armour ----------------------------------------------------------------

/// A vehicle's own material with the damage of one wreck on it.
pub(crate) type WreckMaterial = ExtendedMaterial<StandardMaterial, WreckExt>;

const SOOT_ZONES: usize = 4;
const SCARS: usize = 5;

pub(crate) use layout::WreckParams;

// `ShaderType` writes checks of its own that rustc takes for dead code.
#[allow(dead_code)]
mod layout {
    use super::{SCARS, SOOT_ZONES, ShaderType, Vec4};

    /// `WreckParams` of the shader, in the space of the part it is on.
    #[derive(ShaderType, Debug, Clone, Copy, PartialEq, Default)]
    pub struct WreckParams {
        /// Seed, how badly it burned (0 to 1), share of retail's wreck skin, how dark the paint is.
        pub look: Vec4,
        /// Centre and radius of what burned.
        pub soot: [Vec4; SOOT_ZONES],
        /// A point on the line of each scar, and its radius.
        pub scar_at: [Vec4; SCARS],
        /// The way it was struck; `w` is 1 for an opening (a hatch, the turret ring).
        pub scar_dir: [Vec4; SCARS],
    }
}

impl WreckParams {
    fn burn(&mut self, at: Vec3, radius: f32) {
        if let Some(free) = self.soot.iter_mut().find(|z| z.w == 0.0) {
            *free = at.extend(radius);
        }
    }

    fn scar(&mut self, at: Vec3, dir: Vec3, radius: f32, opening: bool) {
        if let Some(i) = self.scar_at.iter().position(|s| s.w == 0.0) {
            self.scar_at[i] = at.extend(radius);
            self.scar_dir[i] = dir.normalize().extend(if opening { 1.0 } else { 0.0 });
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub(crate) struct WreckExt {
    #[uniform(100)]
    pub params: WreckParams,
    /// Retail's burnt skin of the vehicle, where it fits.
    #[texture(101)]
    #[sampler(102)]
    pub skin: Option<Handle<Image>>,
}

impl MaterialExtension for WreckExt {
    fn fragment_shader() -> ShaderRef {
        WRECK_SHADER.into()
    }
}

/// `base` as it looks on a wreck.
pub(crate) fn wreck_material(base: &StandardMaterial, mut params: WreckParams, skin: Option<Handle<Image>>) -> WreckMaterial {
    if skin.is_none() {
        params.look.z = 0.0;
    }
    // The light of the snow on a winter coat is of the whole paint, which is gone.
    let base = StandardMaterial { emissive: LinearRgba::BLACK, ..base.clone() };
    WreckMaterial { base, extension: WreckExt { params, skin } }
}

/// Retail wreck skins that are not laid out like the healthy skin: they belong to wreck models
/// of their own, and on the healthy one every plate would be in the wrong place. Measured by
/// `the_wreck_skins_we_lay_on_healthy_models_fit_them`.
const OWN_LAYOUT: &[&str] = &[
    "p47_thunderbolt_wreck_dif",
    "centaur_aa_wreck_dif",
    "churchill_wreck_dif",
    "comet_wreck_dif",
    "cromwell_wreck_dif",
    "opel_blitz_wrecked_dif",
    "sdkfz221_wreck_dif",
    "stug_iii_wreck_dif",
    "tiger_wrecked_dif",
    "kubelwagen_wrecked_dif",
    "panther_ausf_g_wrecked_dif",
];
/// Skins of single parts of a vehicle, which the burnt skin of the whole does not cover.
const PARTS_APART: &[&str] = &["_ammo", "_panels", "_turrets", "_cargo"];

/// The burnt skin among `skins` that goes over the healthy skin `healthy` of the same model.
/// All are texture paths.
pub(crate) fn skin_of<'a>(healthy: &str, skins: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let file = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
    let own = file(healthy);
    if PARTS_APART.iter().any(|part| own.contains(part)) {
        return None;
    }
    let tread = |name: &str| name.contains("tread");
    let alike = |name: &str| name.bytes().zip(own.bytes()).take_while(|(a, b)| a == b).count();
    skins
        .map(|path| (path, file(path)))
        .filter(|(_, name)| {
            *name != own
                && crate::units::is_wreck_material(name)
                && tread(name) == tread(&own)
                && alike(name) >= 3
                && !OWN_LAYOUT.iter().any(|own| name.starts_with(own))
        })
        .max_by_key(|(path, name)| (alike(name), std::cmp::Reverse(*path)))
        .map(|(path, _)| path)
}

// ----- What became of it ---------------------------------------------------------------

/// Numbers that come out the same for the same wreck.
#[derive(Debug, Clone)]
struct Rolls(u32);

impl Rolls {
    fn of(id: u32, stream: u32) -> Self {
        Self(id.wrapping_mul(0x9E37_79B1) ^ stream.wrapping_mul(0x85EB_CA77) ^ 0x5bd1_e995)
    }

    /// `0..1`.
    fn next(&mut self) -> f32 {
        // SplitMix32.
        self.0 = self.0.wrapping_add(0x9E37_79B9);
        let mut z = self.0;
        z = (z ^ (z >> 16)).wrapping_mul(0x21F0_AAAD);
        z = (z ^ (z >> 15)).wrapping_mul(0x735A_2D97);
        ((z ^ (z >> 15)) >> 8) as f32 / 16_777_216.0
    }

    fn within(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next()
    }

    fn side(&mut self) -> f32 {
        if self.next() < 0.5 { -1.0 } else { 1.0 }
    }
}

/// Of all kills, the share whose ammunition goes up.
const COOK_OFF_SHARE: f32 = 0.6;

/// How one wreck was knocked out.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WreckLook {
    /// Its ammunition went up: the turret, if it has one, is off.
    pub cooked_off: bool,
    /// How the hull lies on its broken running gear, before its heading.
    pub list: Quat,
    /// The turret that stayed on: turned and tipped about its ring.
    pub turret_turn: Quat,
    /// How far the gun has sunk at its trunnions (rad).
    pub droop: f32,
    /// The damage to the hull, in hull space, and to the turret, round its ring's axis.
    pub hull: WreckParams,
    pub turret: WreckParams,
    /// Where fire comes out while the ammunition burns, in hull space.
    pub vents: [Vec3; 2],
    pub fire: FirePlan,
}

/// The top of a hull and the ring its turret turned in, in hull space.
fn deck_and_ring(turret: Option<&TurretShape>, hull: (Vec3, Vec3)) -> (f32, Option<Vec3>) {
    let ring = turret.map(|t| t.pivot + Vec3::Y * t.min.y);
    (ring.map_or(hull.0.y + (hull.1.y - hull.0.y) * 0.8, |r| r.y), ring)
}

impl WreckLook {
    /// Of wreck `id`, whose hull is `hull` (min, max) big.
    pub(crate) fn of(id: u32, turret: Option<&TurretShape>, hull: Option<(Vec3, Vec3)>) -> Self {
        let hull = hull.unwrap_or((Vec3::new(-1.4, 0.0, -2.9), Vec3::new(1.4, 2.2, 2.9)));
        let (deck, ring) = deck_and_ring(turret, hull);
        let half_w = 0.5 * (hull.1.x - hull.0.x);
        let mid = 0.5 * (hull.0 + hull.1);
        // Guns reach past the bow: the hull itself is no longer than twice and a bit its width.
        let half_l = (0.5 * (hull.1.z - hull.0.z)).min(half_w * 2.3);
        let mut r = Rolls::of(id, 1);
        let cooked_off = r.next() < COOK_OFF_SHARE;

        let list = Quat::from_rotation_z(r.side() * r.within(0.02, 0.085)) * Quat::from_rotation_x(r.within(-0.035, 0.035));
        let turret_turn = Quat::from_rotation_y(r.side() * r.within(0.18, 1.0))
            * Quat::from_rotation_z(r.side() * r.within(0.02, 0.07))
            * Quat::from_rotation_x(r.within(0.0, 0.05));
        let droop = r.within(0.07, 0.19);

        let badly = if cooked_off { r.within(0.5, 1.0) } else { r.within(0.1, 0.65) };
        let base = |r: &mut Rolls| WreckParams {
            look: Vec4::new(r.next() * 40.0, badly, 0.85, 0.76 - 0.3 * badly - r.within(0.0, 0.1)),
            ..default()
        };
        // Shells come in low, from any side; the front takes most.
        let strike = |r: &mut Rolls| {
            let from = if r.next() < 0.5 { r.within(-0.7, 0.7) } else { r.side() * r.within(0.9, 2.6) };
            -Vec3::new(from.sin(), r.within(0.02, 0.2), from.cos())
        };

        let mut on_hull = base(&mut r);
        let engine = Vec3::new(mid.x, deck - 0.15, mid.z - half_l * r.within(0.45, 0.75));
        on_hull.burn(engine, half_w * (0.8 + 0.8 * badly + r.within(-0.1, 0.1)));
        if cooked_off {
            on_hull.burn(ring.unwrap_or(Vec3::new(mid.x, deck, mid.z)), half_w * r.within(1.2, 1.7));
        }
        for _ in 0..if r.next() < 0.55 { 2 } else { 1 } {
            let at = Vec3::new(
                mid.x + r.within(-0.45, 0.45) * half_w,
                hull.0.y + (deck - hull.0.y) * r.within(0.42, 0.8),
                mid.z + r.within(-0.5, 0.5) * half_l,
            );
            let dir = strike(&mut r);
            on_hull.scar(at, dir, r.within(0.055, 0.12), false);
            // Where it went in, on the box round the hull, it left its soot too.
            let reach = (half_w / dir.x.abs().max(0.01)).min(half_l / dir.z.abs().max(0.01));
            on_hull.burn(at - dir * reach * 0.9, r.within(0.6, 1.1));
        }
        let hatch = Vec3::new(mid.x + r.side() * half_w * 0.36, deck - 0.45, mid.z + half_l * r.within(0.5, 0.66));
        on_hull.scar(hatch, Vec3::NEG_Y, 0.23, true);
        if let (true, Some(ring), Some(t)) = (cooked_off, ring, turret) {
            let wide = t.max.x.min(-t.min.x).min(t.max.z).min(-t.min.z);
            on_hull.scar(ring - Vec3::Y * 0.4, Vec3::NEG_Y, (wide * 0.8).clamp(0.4, half_w * 0.72), true);
        }

        let mut on_turret = base(&mut r);
        let mut turret_hatch = Vec3::new(0.0, deck, 0.0);
        if let Some(t) = turret {
            let (lo, hi) = (t.min, t.max);
            let mid = 0.5 * (lo + hi);
            turret_hatch = Vec3::new(r.side() * hi.x * 0.32, lo.y + (hi.y - lo.y) * 0.45, lo.z * 0.25);
            on_turret.scar(turret_hatch, Vec3::NEG_Y, 0.25, true);
            on_turret.burn(turret_hatch.with_y(hi.y), (hi.x - lo.x) * (0.3 + 0.4 * badly));
            if cooked_off {
                on_turret.burn(Vec3::new(0.0, lo.y, 0.0), (hi.x - lo.x) * r.within(0.6, 0.85));
            }
            if r.next() < 0.7 || !cooked_off {
                let at = Vec3::new(mid.x, lo.y + (hi.y - lo.y) * r.within(0.3, 0.6), r.within(0.0, 0.4) * hi.z);
                let dir = strike(&mut r);
                on_turret.scar(at, dir, r.within(0.05, 0.1), false);
                on_turret.burn(at - dir * hi.x * 0.9, r.within(0.35, 0.6));
            }
        }

        let out_of = match ring {
            Some(ring) if cooked_off => ring,
            Some(_) => turret.map_or(Vec3::ZERO, |t| t.pivot) + turret_hatch,
            None => Vec3::new(mid.x, deck, mid.z),
        };
        Self {
            cooked_off,
            list,
            turret_turn,
            droop,
            hull: on_hull,
            turret: on_turret,
            vents: [out_of, hatch.with_y(deck)],
            fire: FirePlan::of(id, cooked_off),
        }
    }

    /// Where the turret that stayed on sits in the hull.
    pub(crate) fn seated_turret(&self, turret: &TurretShape) -> Transform {
        let ring = Vec3::Y * turret.min.y;
        // Tipped, it rests on the high side of its ring.
        let lift = Vec3::Y * 0.03;
        Transform::from_translation(turret.pivot + ring + lift - self.turret_turn * ring).with_rotation(self.turret_turn)
    }

    /// How the gun lies in the space of its turret (or of the hull, for a gun with no turret):
    /// sunk at the trunnions, which are at `at`.
    pub(crate) fn drooped_gun(&self, at: Vec3) -> Transform {
        let sunk = Quat::from_rotation_x(self.droop);
        Transform::from_translation(at - sunk * at).with_rotation(sunk)
    }
}

// ----- What was blown off --------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum WreckPiece {
    /// A run of broken track, one end curled up.
    Track,
    RoadWheel,
    Tyre,
    /// A skirt or a mudguard, bent.
    Plate,
    HatchLid,
    /// A fuel or water can.
    Can,
    /// A rolled tarpaulin.
    Roll,
}

/// One piece on the ground beside a wreck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Strewn {
    pub piece: WreckPiece,
    /// From the hull's centre, in its own heading (x right, z ahead).
    pub at: Vec2,
    pub rot: Quat,
    /// Its middle over the ground (m).
    pub lift: f32,
    /// How long after the hit it goes, and how long it flies (s).
    pub delay: f32,
    pub flight: f32,
}

/// Most pieces a wreck leaves at each graphics quality.
pub(crate) fn strewn_budget(quality: GraphicsQuality) -> usize {
    match quality {
        GraphicsQuality::UltraLow => 1,
        GraphicsQuality::Low => 3,
        GraphicsQuality::Medium => 6,
        GraphicsQuality::High => 10,
    }
}

/// What lies round wreck `id`. Fewer at a lower quality, but those are the same ones.
pub(crate) fn strewn(id: u32, cooked_off: bool, tracked: bool, hull: Option<(Vec3, Vec3)>, quality: GraphicsQuality) -> Vec<Strewn> {
    use WreckPiece as P;
    let half_w = hull.map_or(1.4, |(lo, hi)| 0.5 * (hi.x - lo.x)).clamp(0.7, 2.2);
    let half_l = hull.map_or(2.9, |(lo, hi)| 0.5 * (hi.z - lo.z)).clamp(1.2, half_w * 2.3);
    let mut r = Rolls::of(id, 2);
    let (running, wheel) = if tracked { (P::Track, P::RoadWheel) } else { (P::Tyre, P::Tyre) };
    let mut out = Vec::new();
    for piece in [running, P::HatchLid, P::Plate, P::Can, wheel, P::Roll, P::Plate, running, P::Can, wheel] {
        let (angle, far, turn, tip, late) = (r.next() * TAU, r.next(), r.next() * TAU, r.within(-1.0, 1.0), r.next());
        let kept = r.next();
        // A wreck that only burned out has lost less.
        if !cooked_off && kept < 0.4 && !out.is_empty() {
            continue;
        }
        // Along the ray from the middle: out of the hull, and on. Tracks fall where they ran.
        let (sin, cos) = angle.sin_cos();
        let edge = (half_w / sin.abs().max(1e-3)).min(half_l / cos.abs().max(1e-3));
        let thrown = if cooked_off { 3.4 } else { 1.5 };
        let at = match piece {
            P::Track => Vec2::new((half_w + 0.35 + 0.6 * far) * sin.signum(), cos * half_l * 0.7),
            _ => Vec2::new(sin, cos) * (edge + 0.45 + thrown * far * far),
        };
        let (flat, lift) = match piece {
            P::Track => (Quat::from_rotation_y(tip * 0.4), 0.03),
            P::RoadWheel | P::Tyre => (Quat::from_rotation_y(turn) * Quat::from_rotation_x(tip * 0.2), 0.10),
            P::Plate => (Quat::from_rotation_y(turn) * Quat::from_rotation_z(tip * 0.12), 0.06),
            P::HatchLid => (Quat::from_rotation_y(turn) * Quat::from_rotation_x(tip * 0.25), 0.07),
            P::Can => (Quat::from_rotation_y(turn) * Quat::from_rotation_z(FRAC_PI_2 * tip.signum()), 0.08),
            P::Roll => (Quat::from_rotation_y(turn), 0.11),
        };
        out.push(Strewn {
            piece,
            at,
            rot: flat,
            lift,
            delay: if cooked_off { late * battle_fx::TANK_COOKOFF_AMMO_DELAY_SECS } else { 0.0 },
            flight: 0.55 + 0.35 * far,
        });
    }
    out.truncate(strewn_budget(quality));
    out
}

/// The pieces' meshes and paints.
#[derive(Resource, Default)]
pub(crate) struct WreckPieces {
    meshes: HashMap<WreckPiece, Handle<Mesh>>,
    steel: Handle<StandardMaterial>,
    rubber: Handle<StandardMaterial>,
    canvas: Handle<StandardMaterial>,
    paint: HashMap<Faction, Handle<StandardMaterial>>,
}

impl WreckPieces {
    pub(crate) fn look_of(&self, piece: WreckPiece, faction: Faction) -> Option<(Handle<Mesh>, Handle<StandardMaterial>)> {
        let paint = match piece {
            WreckPiece::Track => &self.steel,
            WreckPiece::Tyre => &self.rubber,
            WreckPiece::Roll => &self.canvas,
            _ => self.paint.get(&faction)?,
        };
        Some((self.meshes.get(&piece)?.clone(), paint.clone()))
    }
}

/// The mesh of a piece, lying round its own middle.
fn piece_mesh(piece: WreckPiece) -> Mesh {
    let slab = |size: Vec3, at: Transform| Mesh::from(Cuboid::from_size(size)).transformed_by(at);
    let drum = |radius: f32, height: f32, at: Transform| Cylinder::new(radius, height).mesh().resolution(14).build().transformed_by(at);
    let up = |y: f32| Transform::from_xyz(0.0, y, 0.0);
    let parts: Vec<Mesh> = match piece {
        WreckPiece::Track => {
            // Links end to end on the ground, the last ones climbing where the run curls over.
            let (mut at, mut pitch) = (Vec3::new(0.0, 0.0, -0.85), 0.0_f32);
            (0..13)
                .flat_map(|i| {
                    pitch += if i > 8 { 0.62 } else { 0.05 * (i as f32 * 1.9).sin() };
                    let turn = Quat::from_rotation_y(0.05 * (i as f32 * 0.7).sin()) * Quat::from_rotation_x(-pitch);
                    at += turn * Vec3::Z * 0.155;
                    let link = Transform::from_translation(at).with_rotation(turn);
                    [
                        slab(Vec3::new(0.42, 0.035, 0.135), link),
                        slab(Vec3::new(0.36, 0.035, 0.035), link * up(0.03)),
                        slab(Vec3::new(0.05, 0.10, 0.06), link * up(0.05)),
                    ]
                })
                .collect()
        }
        WreckPiece::RoadWheel => vec![
            drum(0.34, 0.14, Transform::IDENTITY),
            drum(0.27, 0.17, Transform::IDENTITY),
            drum(0.09, 0.24, Transform::IDENTITY),
        ],
        WreckPiece::Tyre => vec![
            Mesh::from(Torus { minor_radius: 0.10, major_radius: 0.32 }),
            drum(0.24, 0.05, Transform::IDENTITY),
            drum(0.08, 0.12, Transform::IDENTITY),
        ],
        WreckPiece::Plate => vec![
            slab(Vec3::new(0.62, 0.014, 0.52), Transform::from_xyz(-0.3, 0.0, 0.0)),
            slab(
                Vec3::new(0.50, 0.014, 0.47),
                Transform::from_xyz(0.23, 0.095, 0.02).with_rotation(Quat::from_rotation_z(0.42)),
            ),
            slab(Vec3::new(0.05, 0.05, 0.46), Transform::from_xyz(-0.42, 0.03, 0.0)),
        ],
        WreckPiece::HatchLid => vec![
            drum(0.27, 0.05, Transform::IDENTITY),
            drum(0.20, 0.08, Transform::IDENTITY),
            slab(Vec3::new(0.16, 0.05, 0.12), Transform::from_xyz(0.0, 0.0, -0.30)),
            slab(Vec3::new(0.03, 0.05, 0.16), Transform::from_xyz(0.05, 0.06, 0.05)),
        ],
        WreckPiece::Can => vec![
            slab(Vec3::new(0.16, 0.42, 0.33), Transform::IDENTITY),
            slab(Vec3::new(0.175, 0.03, 0.34), up(0.12)),
            slab(Vec3::new(0.03, 0.05, 0.26), up(0.235)),
        ],
        WreckPiece::Roll => {
            let along = Quat::from_rotation_z(FRAC_PI_2);
            let band = |x: f32| drum(0.122, 0.035, Transform::from_xyz(x, 0.0, 0.0).with_rotation(along));
            vec![drum(0.11, 0.95, Transform::from_rotation(along)), band(-0.27), band(0.25)]
        }
    };
    let mut parts = parts.into_iter();
    let mut mesh = parts.next().expect("a piece has parts");
    for part in parts {
        mesh.merge(&part).expect("boxes with the same attributes");
    }
    mesh
}

/// The colour a side paints its vehicles, scorched.
fn scorched_paint(faction: Faction) -> [f32; 3] {
    match faction {
        Faction::Soviet => [0.17, 0.19, 0.13],
        Faction::Wehrmacht => [0.27, 0.24, 0.18],
        Faction::UsForces => [0.18, 0.18, 0.12],
        Faction::Okw => [0.25, 0.21, 0.15],
        Faction::British => [0.17, 0.16, 0.10],
    }
}

fn make_wreck_pieces(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    use WreckPiece as P;
    let grain = images.add(debris_fx::grain_image(11));
    let mut painted = |rgb: [f32; 3], roughness: f32, metallic: f32| {
        materials.add(StandardMaterial { metallic, ..debris_fx::grained_material(grain.clone(), rgb, roughness) })
    };
    commands.insert_resource(WreckPieces {
        steel: painted([0.20, 0.15, 0.115], 0.8, 0.35),
        rubber: painted([0.055, 0.052, 0.05], 0.95, 0.0),
        canvas: painted([0.23, 0.21, 0.15], 1.0, 0.0),
        paint: [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British]
            .map(|f| (f, painted(scorched_paint(f), 0.86, 0.15)))
            .into(),
        meshes: [P::Track, P::RoadWheel, P::Tyre, P::Plate, P::HatchLid, P::Can, P::Roll]
            .map(|p| (p, meshes.add(piece_mesh(p))))
            .into(),
    });
}

// ----- The fire ------------------------------------------------------------------------

/// How long a wreck burns, in seconds from the hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FirePlan {
    /// Burning ammunition roars out of the ring and the hatches until here; 0: none does.
    pub jet_secs: f32,
    /// Open flames until here.
    pub flame_secs: f32,
    /// Smoke until here.
    pub smoke_secs: f32,
}

impl FirePlan {
    pub(crate) fn of(id: u32, cooked_off: bool) -> Self {
        let mut r = Rolls::of(id, 3);
        if cooked_off {
            let jet_secs = r.within(10.0, 15.0);
            Self { jet_secs, flame_secs: jet_secs + r.within(4.0, 8.0), smoke_secs: r.within(43.0, 47.0) }
        } else {
            Self { jet_secs: 0.0, flame_secs: r.within(8.0, 14.0), smoke_secs: r.within(28.0, 36.0) }
        }
    }

    /// How hard the ammunition burns at `age`, 0 to 1: at once, in gusts as charge after charge
    /// catches, and down to nothing at `jet_secs`.
    pub(crate) fn jet(&self, age: f32) -> f32 {
        let t = age - battle_fx::TANK_COOKOFF_AMMO_DELAY_SECS;
        if t < 0.0 || age >= self.jet_secs {
            return 0.0;
        }
        let gusts = 0.72 + 0.18 * (t * 5.3 + self.jet_secs).sin() + 0.10 * (t * 13.1).sin();
        (1.0 - (age / self.jet_secs).powi(2)) * gusts
    }
}

/// The fire in a wreck.
#[derive(Component, Debug, Clone)]
pub(crate) struct WreckFire {
    pub wreck_id: u32,
    pub plan: FirePlan,
    /// Seconds since the hit.
    pub age: f32,
    /// Where the jets come out, from the wreck's foot, in world axes.
    pub vents: [Vec3; 2],
    smoke_timer: f32,
    flame_timer: f32,
    beat: u32,
}

impl WreckFire {
    /// `fresh`: it was hit just now. A wreck that already stood there when the map was first
    /// drawn has burned down to smoke.
    pub(crate) fn new(w: &TankWreck, look: &WreckLook, fresh: bool) -> Self {
        let heading = Quat::from_rotation_y(w.yaw) * look.list;
        Self {
            wreck_id: w.id,
            plan: look.fire,
            age: if fresh { 0.0 } else { look.fire.flame_secs },
            vents: look.vents.map(|v| heading * v),
            smoke_timer: 0.0,
            flame_timer: 0.0,
            beat: 0,
        }
    }
}

/// How many wrecks burn at once at each graphics quality; the latest ones do.
pub(crate) fn burning_budget(quality: GraphicsQuality) -> usize {
    match quality {
        GraphicsQuality::UltraLow => 1,
        GraphicsQuality::Low => 2,
        GraphicsQuality::Medium => 5,
        GraphicsQuality::High => 12,
    }
}

/// Seconds between two beats of flame, and what the pause between puffs is multiplied by.
fn fire_pace(quality: GraphicsQuality) -> (f32, f32) {
    match quality {
        GraphicsQuality::UltraLow => (debris_fx::VEHICLE_FIRE_BEAT_SECS * 3.2, 3.2),
        GraphicsQuality::Low => (debris_fx::VEHICLE_FIRE_BEAT_SECS * 2.4, 2.4),
        GraphicsQuality::Medium => (debris_fx::VEHICLE_FIRE_BEAT_SECS * 1.4, 1.4),
        GraphicsQuality::High => (debris_fx::VEHICLE_FIRE_BEAT_SECS, 1.0),
    }
}

/// One beat of ammunition burning out of the opening at `at`, `force` 0 to 1 hard: a tall
/// tongue driven straight up, the ball of fire at its foot, glowing embers and, but for low
/// graphics, sparks thrown wide that come down again. Returns the sprites spawned.
fn jet_beat(
    commands: &mut Commands,
    fx: &BuildingFireFxAssets,
    at: Vec3,
    force: f32,
    beat: u32,
    quality: GraphicsQuality,
    rand: &mut dyn FnMut() -> f32,
) -> usize {
    let mut spawned = 0;
    let mut put = |sheet, life: f32, size: Vec2, grow: f32, vel: Vec3, buoyancy: f32, drag: f32, seed: f32, pos: Vec3| {
        let sprite = BuildingFireSprite {
            sheet,
            age: 0.0,
            life,
            vel,
            buoyancy,
            drag,
            start_size: size,
            end_size: size * grow,
            frame: 0,
            step: 0,
            seed,
        };
        battle_fx::spawn_building_fire_sprite(commands, fx, pos, sprite);
        spawned += 1;
    };
    let lean = Vec3::new(rand() - 0.5, 0.0, rand() - 0.5);
    let tall = (1.3 + 2.0 * force) * (0.85 + 0.3 * rand());
    let speed = 2.5 + 5.0 * force;
    put(
        BuildingFireSheet::Flame,
        0.26 + 0.14 * rand(),
        Vec2::new(tall * 0.42, tall),
        1.2,
        lean * 0.8 + Vec3::Y * speed,
        0.5,
        1.4,
        rand(),
        at + lean * 0.25 + Vec3::Y * tall * 0.36,
    );
    if beat.is_multiple_of(2) {
        let d = (0.6 + 0.7 * force) * (0.85 + 0.3 * rand());
        let rise = Vec3::Y * (1.2 + 2.2 * force);
        put(BuildingFireSheet::Fireball, 0.42 + 0.2 * rand(), Vec2::splat(d), 1.7, lean + rise, 0.8, 0.9, rand(), at + Vec3::Y * d * 0.25);
    }
    let sparks = match quality {
        GraphicsQuality::UltraLow | GraphicsQuality::Low => usize::from(beat.is_multiple_of(3)),
        GraphicsQuality::Medium => 1,
        GraphicsQuality::High => 1 + usize::from(force > 0.35) + usize::from(force > 0.7),
    };
    for _ in 0..sparks {
        let round = rand() * TAU;
        // Half of them float up with the heat; the rest are thrown out and fall.
        let thrown = rand() < 0.5 && quality > GraphicsQuality::Low;
        let (out, rise, buoyancy) = if thrown { (2.0 + 2.5 * rand(), 4.0 + 5.0 * force, -9.0) } else { (0.7, 2.5 + 3.0 * force, 0.5) };
        put(
            BuildingFireSheet::Embers,
            0.8 + 0.7 * rand(),
            Vec2::splat(0.07 + 0.09 * rand()),
            0.4,
            Vec3::new(round.cos() * out, rise * (0.7 + 0.5 * rand()), round.sin() * out),
            buoyancy,
            0.3,
            rand(),
            at,
        );
    }
    spawned
}

/// Burn every wreck down: ammunition roaring out of the ring and the hatches, flames over the
/// engine deck, then dark smoke that thins away. A fire goes on out of sight, but it is drawn
/// only for a viewer who sees the spot.
pub(crate) fn burn_wrecks(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    options: Option<Res<GameOptions>>,
    fires: Option<Res<BuildingFireFxAssets>>,
    mut vfx: ResMut<CombatVfxState>,
    mut wrecks: Query<(&mut WreckFire, &GlobalTransform)>,
) {
    let dt = time.frame_secs(0.06);
    let viewer = crate::pov_team(sim.fog_pov);
    let quality = battle_fx::quality_of(options.as_deref());
    let (flame_beat, smoke_pause) = fire_pace(quality);
    let mut burning: Vec<_> = wrecks
        .iter_mut()
        .filter_map(|(mut fire, at)| {
            fire.age += dt;
            let foot = at.translation();
            let seen = viewer.is_none_or(|v| sim.world.is_point_revealed_to_team(v, foot.x, foot.z));
            (seen && fire.age < fire.plan.smoke_secs).then_some((fire, foot))
        })
        .collect();
    burning.sort_by(|a, b| a.0.age.total_cmp(&b.0.age).then(b.0.wreck_id.cmp(&a.0.wreck_id)));
    for (mut fire, foot) in burning.into_iter().take(burning_budget(quality)) {
        let (age, plan) = (fire.age, fire.plan);
        let jet = plan.jet(age);
        if let Some(fx) = fires.as_deref()
            && age < plan.flame_secs
        {
            fire.flame_timer -= dt;
            if fire.flame_timer <= 0.0 {
                fire.flame_timer = flame_beat;
                fire.beat = fire.beat.wrapping_add(1);
                let rand = &mut || vfx.next_f32();
                if jet > 0.0 {
                    // The hatch gets what the ring leaves it.
                    let (vent, force) = if fire.beat.is_multiple_of(3) { (fire.vents[1], jet * 0.55) } else { (fire.vents[0], jet) };
                    jet_beat(&mut commands, fx, foot + vent, force, fire.beat, quality, rand);
                }
                if jet == 0.0 || fire.beat.is_multiple_of(2) {
                    let size = 1.3 - 0.8 * age / plan.flame_secs;
                    debris_fx::vehicle_fire_beat(&mut commands, fx, foot + Vec3::Y * 1.2, Vec3::ZERO, size, fire.beat, rand);
                }
            }
        }
        fire.smoke_timer -= dt;
        if fire.smoke_timer > 0.0 {
            continue;
        }
        let mut roll = || vfx.next_f32();
        // How much is left of it: thick at first, thin and slow at the end.
        let left = (1.0 - age / plan.smoke_secs).clamp(0.0, 1.0);
        fire.smoke_timer = (0.3 + 0.22 * roll() + 0.35 * (1.0 - left)) * smoke_pause;
        let (jx, jz) = ((roll() - 0.5) * 1.1, (roll() - 0.5) * 1.1);
        let spec = PuffSpec::new(SmokeTone::DarkSoot, 3.6 + 1.6 * roll(), 1.1 + 0.4 * left, 4.0 + 2.6 * left + 1.6 * roll())
            .vel(Vec3::new(0.8 + jx * 0.4, 1.7 + 1.2 * left + 1.1 * roll(), 0.4 + jz * 0.4))
            .buoyancy(0.45)
            .drag(0.22)
            .opacity(0.3 + 0.7 * left)
            .turbulence(0.55)
            .spin((roll() - 0.5) * 0.7)
            .stretch(1.35);
        let from = foot + Vec3::new(jx, 1.5, jz);
        let seed = roll();
        crate::spawn_volumetric_puff(&mut commands, &shared, from, spec, seed);
    }
}

#[cfg(test)]
mod tests {
    use bevy::camera::primitives::MeshAabb;
    use bevy::render::render_resource::{ShaderModuleDescriptor, ShaderSource};
    use poz2_art::{RgmModel, RgtTexture};

    use super::*;
    use crate::building_texture_audit::modded_vfs;
    use crate::terrain::m43_tests::{compose, gpu};
    use crate::test_pictures::Stage;

    const HULL: (Vec3, Vec3) = (Vec3::new(-1.45, 0.0, -3.0), Vec3::new(1.45, 2.7, 3.4));
    const TURRET: TurretShape =
        TurretShape { pivot: Vec3::new(0.0, 0.0, 0.2), min: Vec3::new(-1.1, 1.7, -1.2), max: Vec3::new(1.1, 2.6, 1.3) };

    fn look(id: u32) -> WreckLook {
        WreckLook::of(id, Some(&TURRET), Some(HULL))
    }

    #[test]
    fn every_wreck_is_its_own_and_the_same_every_time() {
        let all: Vec<WreckLook> = (0..400).map(look).collect();
        assert_eq!(all, (0..400).map(look).collect::<Vec<_>>());
        assert!(all.windows(2).all(|w| w[0] != w[1] && w[0].hull != w[1].hull), "no two alike");
        let cooked = all.iter().filter(|l| l.cooked_off).count();
        assert!((200..280).contains(&cooked), "{cooked} of 400 went up");
        for l in &all {
            assert!((0.35..0.8).contains(&l.hull.look.w), "paint is left, and it is dulled: {}", l.hull.look.w);
            // Fire has not been everywhere: less than half of the hull's length is in any one zone.
            assert!(l.hull.soot.iter().all(|z| z.w < 2.9), "{:?}", l.hull.soot);
            assert!(l.hull.soot[0].w > 0.0 && l.hull.scar_at[0].w > 0.0, "something burned and something was holed");
            let shell_holes = |p: &WreckParams| (0..SCARS).filter(|&i| p.scar_at[i].w > 0.0 && p.scar_dir[i].w == 0.0).count();
            assert!((1..=3).contains(&(shell_holes(&l.hull) + shell_holes(&l.turret))));
            let open = |p: &WreckParams, dir: Vec3| p.scar_dir.iter().any(|d| d.w == 1.0 && d.truncate() == dir);
            assert!(open(&l.hull, Vec3::NEG_Y) && open(&l.turret, Vec3::NEG_Y), "hatches stand open");
        }
    }

    #[test]
    fn a_turret_that_stays_sits_askew_on_its_ring_with_its_gun_down() {
        for l in (0..200).map(look).filter(|l| !l.cooked_off) {
            let seat = l.seated_turret(&TURRET);
            let ring = seat.transform_point(Vec3::Y * TURRET.min.y);
            assert!(ring.distance(TURRET.pivot + Vec3::Y * TURRET.min.y) < 0.05, "the ring is where it was: {ring}");
            let ahead = seat.rotation * Vec3::Z;
            assert!(ahead.x.abs() > 0.15, "it does not look ahead");
            assert!((seat.rotation * Vec3::Y).y > 0.98, "and has not fallen off");
            let trunnions = Vec3::new(0.0, 2.1, 0.9);
            let gun = l.drooped_gun(trunnions);
            assert!(gun.transform_point(trunnions).distance(trunnions) < 1e-4, "the gun hangs by its trunnions");
            let muzzle = gun.transform_point(Vec3::new(0.0, 2.1, 4.0));
            assert!((0.2..0.7).contains(&(2.1 - muzzle.y)), "the muzzle is down {} m", 2.1 - muzzle.y);
        }
    }

    #[test]
    fn what_was_blown_off_lies_clear_of_the_hull() {
        for id in 0..200 {
            let high = strewn(id, true, true, Some(HULL), GraphicsQuality::High);
            assert_eq!(high.len(), 10);
            assert!(high.iter().any(|b| b.piece == WreckPiece::Track) && high.iter().any(|b| b.piece == WreckPiece::HatchLid));
            for b in &high {
                assert!(b.at.x.abs() > 1.45 || b.at.y.abs() > 2.9, "{b:?} is in the hull");
                assert!(b.at.length() < 9.0, "{b:?} is still by the wreck");
            }
            let low = strewn(id, true, true, Some(HULL), GraphicsQuality::Low);
            assert_eq!(low, high[..3], "low graphics drop pieces, they do not move them");
            let car = strewn(id, false, false, Some(HULL), GraphicsQuality::High);
            assert!(car.iter().all(|b| !matches!(b.piece, WreckPiece::Track | WreckPiece::RoadWheel)), "a car has tyres");
            assert!(!car.is_empty() && car.len() <= high.len());
        }
        for piece in [
            WreckPiece::Track,
            WreckPiece::RoadWheel,
            WreckPiece::Tyre,
            WreckPiece::Plate,
            WreckPiece::HatchLid,
            WreckPiece::Can,
            WreckPiece::Roll,
        ] {
            let bounds = piece_mesh(piece).get_aabb().unwrap();
            assert!((0.2..1.5).contains(&bounds.half_extents.max_element()), "{piece:?}: {:?}", bounds.half_extents);
        }
    }

    #[test]
    fn ammunition_burns_ten_to_fifteen_seconds_and_smoke_hangs_on() {
        for id in 0..200 {
            let plan = FirePlan::of(id, true);
            assert!((10.0..=15.0).contains(&plan.jet_secs) && (40.0..=50.0).contains(&plan.smoke_secs), "{plan:?}");
            assert!(plan.jet_secs < plan.flame_secs && plan.flame_secs < plan.smoke_secs);
            assert_eq!(plan.jet(0.1), 0.0, "the first blast comes before it");
            assert!(plan.jet(1.0) > 0.4 && plan.jet(plan.jet_secs * 0.5) > 0.25, "it roars");
            assert!(plan.jet(plan.jet_secs - 0.05) < 0.05 && plan.jet(plan.jet_secs) == 0.0, "and dies down");
            assert!((0..150).all(|i| (0.0..=1.0).contains(&plan.jet(i as f32 * 0.1))));
            let burned_out = FirePlan::of(id, false);
            assert!((0..400).all(|i| burned_out.jet(i as f32 * 0.1) == 0.0));
            assert!(burned_out.smoke_secs < plan.smoke_secs);
        }
        assert!(GraphicsQuality::ALL.windows(2).all(|q| burning_budget(q[0]) < burning_budget(q[1]) && fire_pace(q[0]).0 > fire_pace(q[1]).0));
    }

    #[test]
    fn a_wreck_skin_is_found_by_its_name() {
        let panther = ["art\\x\\panther_dif.rgt", "art\\x\\panther_wreck_dif.rgt", "art\\x\\panther_tread_wreck_dif.rgt"];
        assert_eq!(skin_of("art\\x\\panther_dif.rgt", panther.into_iter()), Some(panther[1]));
        assert_eq!(skin_of("art\\x\\panther_tread_dif.rgt", panther.into_iter()), Some(panther[2]));
        assert_eq!(skin_of("art\\x\\mg42_dif.rgt", panther.into_iter()), None, "a gun hung on it has none");
    }

    /// Mean brightness of a texture in 64 × 64 fields.
    fn fields(t: &RgtTexture) -> Vec<f32> {
        const N: usize = 64;
        let (px, w, h) = (t.decode_rgba8(), t.width as usize, t.height as usize);
        let (mut sum, mut count) = (vec![0.0_f32; N * N], vec![0.0_f32; N * N]);
        for (i, c) in px.as_chunks::<4>().0.iter().enumerate() {
            let k = (i / w * N / h) * N + (i % w) * N / w;
            sum[k] += 0.3 * f32::from(c[0]) + 0.6 * f32::from(c[1]) + 0.1 * f32::from(c[2]);
            count[k] += 1.0;
        }
        sum.iter().zip(count).map(|(s, n)| s / n.max(1.0)).collect()
    }

    fn likeness(a: &[f32], b: &[f32]) -> f32 {
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        let (ma, mb) = (mean(a), mean(b));
        let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(b) {
            ab += (x - ma) * (y - mb);
            aa += (x - ma).powi(2);
            bb += (y - mb).powi(2);
        }
        ab / (aa * bb).sqrt().max(1e-6)
    }

    /// Every burnt skin [`skin_of`] lays on a healthy model has its hatches and plates where the
    /// healthy skin has them.
    #[test]
    fn the_wreck_skins_we_lay_on_healthy_models_fit_them() {
        let Some(vfs) = modded_vfs() else { return };
        let read = |path: &str| RgtTexture::parse(&vfs.read(path).ok()?).ok();
        let mut models: Vec<String> = vfs.iter().map(|e| e.vfs_path.to_string()).collect();
        models.retain(|p| p.contains("art/armies/") && p.contains("/vehicles/") && p.ends_with(".rgm") && !p.contains("/skins/"));
        models.sort();
        let (mut fit, mut wrong) = (Vec::new(), Vec::new());
        for path in &models {
            let Some(model) = vfs.read(path).ok().and_then(|b| RgmModel::parse(&b).ok()) else { continue };
            let paths: Vec<String> =
                model.materials.values().filter_map(|m| crate::props::resolve_prop_rgt(&vfs, m.diffuse_tex.as_deref()?)).collect();
            for healthy in &paths {
                let Some(skin) = skin_of(healthy, paths.iter().map(String::as_str)) else { continue };
                if fit.iter().chain(&wrong).any(|(h, s, _)| h == healthy && s == skin) || crate::units::is_wreck_material(healthy) {
                    continue;
                }
                let (Some(a), Some(b)) = (read(healthy), read(skin)) else { continue };
                let like = likeness(&fields(&a), &fields(&b));
                if like < 0.45 { &mut wrong } else { &mut fit }.push((healthy.clone(), skin.to_string(), like));
            }
        }
        for (h, s, l) in &wrong {
            println!("WRONG {l:.2} {h} {s}");
        }
        for (h, s, l) in &fit {
            println!("FIT {l:.2} {h} {s}");
        }
        assert!(wrong.is_empty(), "{} skins are laid out another way", wrong.len());
        assert!(fit.len() >= 30, "most vehicles have one: {}", fit.len());
    }

    /// The bevy_pbr items `tank_wreck.wesl` imports, so naga can type-check our own code.
    const BEVY_STUBS: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(4) world_tangent: vec4<f32>,
    @location(6) @interpolate(flat) instance_index: u32,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
struct StandardMaterial {
    base_color: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    reflectance: vec3<f32>,
    flags: u32,
    alpha_cutoff: f32,
}
struct PbrInput {
    material: StandardMaterial,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
    diffuse_occlusion: vec3<f32>,
    specular_occlusion: f32,
}
struct View {
    clip_from_world: mat4x4<f32>,
    mip_bias: f32,
}
@group(0) @binding(0) var<uniform> view: View;
fn get_world_from_local(instance_index: u32) -> mat4x4<f32> {
    return view.clip_from_world;
}
fn alpha_discard(material_flags: u32, alpha_cutoff: f32, output_color: vec4<f32>) -> vec4<f32> {
    return output_color;
}
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    var p: PbrInput;
    p.world_position = in.world_position;
    p.world_normal = in.world_normal;
    p.N = in.world_normal;
    return p;
}
fn apply_pbr_lighting(in: PbrInput) -> vec4<f32> {
    return in.material.base_color;
}
fn main_pass_post_lighting_processing(pbr_input: PbrInput, input_color: vec4<f32>) -> vec4<f32> {
    return input_color;
}
"#;

    #[test]
    fn the_wreck_shader_compiles_for_dx12_and_vulkan() {
        use naga::back::{hlsl, spv};
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let src = compose(&format!("{WRECK_WESL}\n{BEVY_STUBS}"), &[]);
        let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        let info = Validator::new(ValidationFlags::all(), Capabilities::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("naga validation failed: {e:?}"));
        for model in [hlsl::ShaderModel::V5_1, hlsl::ShaderModel::V6_0] {
            let options = hlsl::Options { shader_model: model, ..Default::default() };
            hlsl::Writer::new(&mut String::new(), &options, &hlsl::PipelineOptions::default()).write(&module, &info, None).expect("HLSL");
        }
        spv::write_vec(&module, &info, &spv::Options::default(), None).expect("SPIR-V");
        assert!(WRECK_WESL.contains(&format!("const SOOT_ZONES: u32 = {SOOT_ZONES}u;")));
        assert!(WRECK_WESL.contains(&format!("const SCARS: u32 = {SCARS}u;")));
        let Some(device) = gpu() else { return };
        let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            device.create_and_validate_shader_module(ShaderModuleDescriptor {
                label: Some("tank_wreck (test)"),
                source: ShaderSource::Wgsl(src.into()),
            })
        }));
        assert!(compiled.is_ok(), "tank_wreck.wesl failed to compile (see the wgpu error above)");
    }

    /// Bevy's own renderer draws the side of an olive hull from the front of a shell hole: the
    /// hole is black, soot lies where it burned, and the far end still wears its paint. The part
    /// stands turned and off the origin, and the damage has to go with it.
    #[test]
    fn a_wreck_is_holed_and_burnt_in_places_and_painted_in_others() {
        let Some(mut stage) = Stage::new(256, 64, |app| {
            app.add_plugins(MaterialPlugin::<WreckMaterial>::default());
            add_shader(&mut app.world_mut().resource_mut(), &WRECK_SHADER, WRECK_WESL, "tank_wreck.wesl");
        }) else {
            return;
        };
        let world = stage.app.world_mut();
        world.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 1_500.0, ..default() });
        let place = Transform::from_xyz(3.0, 0.5, -2.0).with_rotation(Quat::from_rotation_y(0.7));
        let mut params = WreckParams { look: Vec4::new(3.0, 0.0, 0.0, 0.7), ..default() };
        params.scar(Vec3::new(2.5, 0.0, 0.0), Vec3::NEG_Z, 0.3, false);
        params.burn(Vec3::new(-0.5, 0.0, 0.0), 1.4);
        let mut mesh = Mesh::from(Cuboid::new(8.0, 2.0, 0.5));
        mesh.generate_tangents().unwrap();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let base = StandardMaterial { base_color: Color::srgb(0.45, 0.55, 0.25), perceptual_roughness: 0.9, ..default() };
        let paint = world.resource_mut::<Assets<WreckMaterial>>().add(wreck_material(&base, params, None));
        world.spawn((Mesh3d(mesh), MeshMaterial3d(paint), place));
        let eye = place * Transform::from_xyz(0.0, 0.0, 5.0);
        let camera = stage.look(eye, 8.0, 2.0);
        let picture = stage.shoot();
        // Mean colour of a patch round `x` metres along the hull.
        let patch = |x: f32, half: i32| {
            let cx = ((x + 4.0) * 32.0) as i32;
            let mut sum = [0; 3];
            for (dx, dy) in (-half..=half).flat_map(|a| (-half..=half).map(move |b| (a, b))) {
                let c = picture.at((cx + dx) as u32, (32 + dy) as u32);
                (0..3).for_each(|k| sum[k] += c[k]);
            }
            sum.map(|s| s / ((2 * half + 1) * (2 * half + 1)))
        };
        let (hole, soot, paint) = (patch(2.5, 3), patch(-0.5, 8), patch(-3.3, 8));
        println!("hole {hole:?} soot {soot:?} paint {paint:?}");
        assert!(hole[1] < 25, "you look into the hole: {hole:?}");
        assert!(paint[1] > 60 && paint[1] > paint[2] + 15, "olive paint is left at the far end: {paint:?}");
        assert!(soot[1] * 2 < paint[1], "soot {soot:?} on paint {paint:?}");
        assert!(soot[1] > hole[1], "but soot is no hole");

        // The match's camera draws depth and normals first, and into HDR, with the sun casting
        // shadows: the wreck is drawn there as well.
        let world = stage.app.world_mut();
        world.spawn((DirectionalLight { shadow_maps_enabled: true, illuminance: 2_000.0, ..default() }, eye));
        world.entity_mut(camera).insert(bevy::camera::Hdr);
        crate::ambient_occlusion::set_ambient_occlusion(
            &mut world.commands().entity(camera),
            true,
            crate::graphics_presets::Smoothing::Samples,
        );
        world.flush();
        let picture = stage.shoot();
        let (hole, paint) = (picture.at(208, 32), picture.at(22, 32));
        println!("hole {hole:?} paint {paint:?}");
        assert!(hole[1] < 25 && paint[1] > 60, "hole {hole:?}, paint {paint:?}");
    }

    /// Real tanks, healthy and as six wrecks each, drawn by Bevy's own renderer from above and
    /// to the side: every wreck is darker than the tank, none is one black shape, and they
    /// differ.
    #[test]
    fn a_real_tank_is_burnt_and_not_blacked_out() {
        use crate::units::{PreloadedUnitArt, UnitArtKind, UnitRenderLibrary, retail_rgm_of};
        let Some(vfs) = modded_vfs() else { return };
        let Some(mut stage) = Stage::new(256, 256, |app| {
            app.add_plugins(MaterialPlugin::<WreckMaterial>::default());
            add_shader(&mut app.world_mut().resource_mut(), &WRECK_SHADER, WRECK_WESL, "tank_wreck.wesl");
        }) else {
            return;
        };
        let kinds = [UnitArtKind::SovietTank, UnitArtKind::GermanTank, UnitArtKind::GermanPanther];
        let targets = kinds.into_iter().filter_map(|k| retail_rgm_of(k).map(|p| (k, p)));
        let mut art = PreloadedUnitArt::load_targets(&vfs, targets);
        let world = stage.app.world_mut();
        world.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 700.0, ..default() });
        world.spawn((
            DirectionalLight { illuminance: 9_000.0, ..default() },
            Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let lib = world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    let mut poses = world.resource_mut::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
                    UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut *images, &mut poses)
                })
            })
        });
        let eye = Transform::from_xyz(7.0, 8.0, 7.0).looking_at(Vec3::Y, Vec3::Y);
        stage.look(eye, 9.0, 9.0);
        for kind in kinds {
            let parts = lib.parts.get(&kind).unwrap_or_else(|| panic!("{kind:?} is loaded"));
            let skins = parts.iter().filter(|(_, m)| lib.wreck_skins.contains_key(&m.id())).count();
            assert_eq!(skins > 0, kind != UnitArtKind::GermanPanther, "{kind:?}: {skins} parts have a burnt skin that fits");
            let mut shown = Vec::new();
            for id in std::iter::once(None).chain((1..=6).map(Some)) {
                let look = id.map(|id| WreckLook::of(id, lib.turrets.get(&kind), lib.bounds.get(&kind).copied()));
                let world = stage.app.world_mut();
                let mut drawn = Vec::new();
                for (i, (mesh, paint)) in parts.iter().enumerate() {
                    let (role, pivot) = lib.part_roles[&kind][i];
                    let at = Transform::from_translation(Vec3::from_array(pivot));
                    let part = world.spawn((Mesh3d(mesh.clone()), at)).id();
                    if let Some(look) = &look {
                        let base = world.resource::<Assets<StandardMaterial>>().get(paint).unwrap().clone();
                        let damage = if role == poz2_art::MeshPartKind::Body { look.hull } else { look.turret };
                        let burnt = wreck_material(&base, damage, lib.wreck_skins.get(&paint.id()).cloned());
                        let burnt = world.resource_mut::<Assets<WreckMaterial>>().add(burnt);
                        world.entity_mut(part).insert(MeshMaterial3d(burnt));
                    } else {
                        world.entity_mut(part).insert(MeshMaterial3d(paint.clone()));
                    }
                    drawn.push(part);
                }
                let picture = stage.shoot();
                let grey = |x, y| picture.at(x, y).iter().sum::<i32>() / 3;
                shown.push((0..256).flat_map(|y| (0..256).map(move |x| (x, y))).map(|(x, y)| grey(x, y)).collect::<Vec<i32>>());
                for part in drawn {
                    stage.app.world_mut().despawn(part);
                }
            }
            let tank: Vec<usize> = (0..shown[0].len()).filter(|&i| shown[0][i] > 8).collect();
            assert!(tank.len() > 8_000, "{kind:?} is in the picture: {} pixels", tank.len());
            let mean = |p: &[i32]| tank.iter().map(|&i| p[i]).sum::<i32>() as f32 / tank.len() as f32;
            let healthy = mean(&shown[0]);
            let mut burnt = Vec::new();
            for p in &shown[1..] {
                let share = tank.iter().filter(|&&i| p[i] * 10 < shown[0][i] * 6).count() as f32 / tank.len() as f32;
                println!("{kind:?}: {:.0} of {healthy:.0} bright, {:.0}% burnt", mean(p), share * 100.0);
                assert!((0.45..0.9).contains(&(mean(p) / healthy)), "{kind:?}: dulled, not blacked out");
                assert!((0.05..0.75).contains(&share), "{kind:?}: burnt in places, and paint is left");
                burnt.push(share);
            }
            let (least, most) = burnt.iter().fold((1.0_f32, 0.0_f32), |(a, b), &s| (a.min(s), b.max(s)));
            assert!(most - least > 0.08, "{kind:?}: each burned its own way: {burnt:?}");
        }
    }
}
