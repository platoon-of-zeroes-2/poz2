//! Clods, broken stone and burning vehicles that hold up when one looks closely.
//!
//! What a mortar bomb threw up was a handful of flat brown boxes 0.3 to 0.6 m long, and a
//! burning hull wore two crossed cards of a 64-pixel flame. Earth now flies as many small lumps
//! ([`clod_mesh`]) with a grain of their own ([`grain_image`]), few of them big
//! ([`clod_size_m`]), and a hull burns with retail's own flipbooks, laid over each other:
//! tongues of flame, the rolling fire at their foot, embers and soot ([`vehicle_fire_beat`]).

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::battle_fx::{BuildingFireFxAssets, BuildingFireSheet, BuildingFireSprite, spawn_building_fire_sprite};
use crate::{CombatVfxParticle, CombatVfxState, MapScopedEntity};

/// Different lumps of earth, and as many of stone.
pub(crate) const LUMPS: usize = 4;

/// Repeatable noise in `0..1`.
pub(crate) fn chance(seed: u32, k: u32) -> f32 {
    let mut h = seed.wrapping_mul(0x9E37_79B1) ^ k.wrapping_mul(0x85EB_CA77).wrapping_add(0x27D4_EB2F);
    h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 13)).wrapping_mul(0x1656_67B1);
    ((h ^ (h >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

/// A ball of `4^cuts * 20` triangles, its corners shared.
fn ball(cuts: u32) -> (Vec<Vec3>, Vec<u32>) {
    let g = (1.0 + 5.0f32.sqrt()) * 0.5;
    let mut at: Vec<Vec3> = [
        [-1.0, g, 0.0], [1.0, g, 0.0], [-1.0, -g, 0.0], [1.0, -g, 0.0], [0.0, -1.0, g], [0.0, 1.0, g],
        [0.0, -1.0, -g], [0.0, 1.0, -g], [g, 0.0, -1.0], [g, 0.0, 1.0], [-g, 0.0, -1.0], [-g, 0.0, 1.0],
    ]
    .map(|p| Vec3::from_array(p).normalize())
    .to_vec();
    #[rustfmt::skip]
    let mut tris: Vec<u32> = vec![
        0, 11, 5, 0, 5, 1, 0, 1, 7, 0, 7, 10, 0, 10, 11, 1, 5, 9, 5, 11, 4, 11, 10, 2, 10, 7, 6, 7, 1, 8,
        3, 9, 4, 3, 4, 2, 3, 2, 6, 3, 6, 8, 3, 8, 9, 4, 9, 5, 2, 4, 11, 6, 2, 10, 8, 6, 7, 9, 8, 1,
    ];
    for _ in 0..cuts {
        let mut halves: HashMap<(u32, u32), u32> = HashMap::new();
        let mut next = Vec::with_capacity(tris.len() * 4);
        for t in tris.chunks(3) {
            let mid = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|(a, b)| {
                *halves.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    at.push((at[a as usize] + at[b as usize]).normalize());
                    at.len() as u32 - 1
                })
            });
            next.extend_from_slice(&[t[0], mid[0], mid[2], t[1], mid[1], mid[0], t[2], mid[2], mid[1], mid[0], mid[1], mid[2]]);
        }
        tris = next;
    }
    (at, tris)
}

/// The corners of a lump about 1 m across, shared, and its triangles.
fn lump(seed: u32, angular: bool) -> (Vec<Vec3>, Vec<u32>) {
    let (mut at, tris) = ball(if angular { 1 } else { 2 });
    // Longer than wide and lower than both.
    let build = Vec3::new(0.85 + 0.3 * chance(seed, 1), 0.55 + 0.25 * chance(seed, 2), 0.70 + 0.25 * chance(seed, 3));
    let waves: Vec<(Vec3, f32, f32)> = (0..6)
        .map(|k| {
            let n = |i: u32| chance(seed, 10 + k * 5 + i) * 2.0 - 1.0;
            (Vec3::new(n(0), n(1), n(2)).normalize_or(Vec3::Y) * (2.0 + k as f32 * 1.3), n(3) * TAU, 0.13 / (1.0 + 0.45 * k as f32))
        })
        .collect();
    // Broken stone has been split along a few planes.
    let cuts: Vec<(Vec3, f32)> = (0..7)
        .map(|k| {
            let n = |i: u32| chance(seed, 60 + k * 4 + i) * 2.0 - 1.0;
            (Vec3::new(n(0), n(1), n(2)).normalize_or(Vec3::Y), 0.66 + 0.16 * chance(seed, 95 + k))
        })
        .collect();
    for p in &mut at {
        let mut r = 1.0 + waves.iter().map(|(w, phase, amp)| (w.dot(*p) + phase).sin() * amp).sum::<f32>() * if angular { 0.5 } else { 1.0 };
        if angular {
            for (n, d) in &cuts {
                let along = n.dot(*p);
                if along > 1.0e-3 {
                    r = r.min(d / along);
                }
            }
        }
        *p *= r * build * 0.5;
    }
    (at, tris)
}

/// Corners, normals, texture coordinates and triangles of one lump, ready to be moved and
/// joined with others.
#[derive(Debug, Clone, Default)]
pub(crate) struct LumpGeometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl LumpGeometry {
    /// Rounded earth keeps its corners shared and smooth; broken stone (`angular`) has a flat
    /// normal to each face.
    pub(crate) fn new(seed: u32, angular: bool) -> Self {
        let (at, tris) = lump(seed, angular);
        let mut out = Self::default();
        // A box projection: no pole for the grain to pinch at.
        let uv = |p: Vec3, n: Vec3| {
            let a = n.abs();
            let q = if a.y >= a.x && a.y >= a.z { Vec2::new(p.x, p.z) } else if a.x >= a.z { Vec2::new(p.z, p.y) } else { Vec2::new(p.x, p.y) };
            (q + 0.5).to_array()
        };
        if angular {
            for t in tris.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| at[t[k] as usize]);
                let n = (b - a).cross(c - a).normalize_or(Vec3::Y);
                for p in [a, b, c] {
                    out.indices.push(out.positions.len() as u32);
                    out.positions.push(p.to_array());
                    out.normals.push(n.to_array());
                    out.uvs.push(uv(p, n));
                }
            }
        } else {
            let mut normals = vec![Vec3::ZERO; at.len()];
            for t in tris.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| at[t[k] as usize]);
                for &i in t {
                    normals[i as usize] += (b - a).cross(c - a);
                }
            }
            for (p, n) in at.iter().zip(&normals) {
                let n = n.normalize_or(Vec3::Y);
                out.positions.push(p.to_array());
                out.normals.push(n.to_array());
                out.uvs.push(uv(*p, p.normalize_or(Vec3::Y)));
            }
            out.indices = tris;
        }
        out
    }

    /// Adds `other`, moved by `by`.
    pub(crate) fn join(&mut self, other: &Self, by: Transform) {
        let base = self.positions.len() as u32;
        let squash = by.scale.max(Vec3::splat(1.0e-4)).recip();
        self.positions.extend(other.positions.iter().map(|p| by.transform_point(Vec3::from_array(*p)).to_array()));
        self.normals.extend(other.normals.iter().map(|n| (by.rotation * (Vec3::from_array(*n) * squash)).normalize_or(Vec3::Y).to_array()));
        self.uvs.extend_from_slice(&other.uvs);
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    pub(crate) fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

pub(crate) fn clod_mesh(k: usize) -> Mesh {
    LumpGeometry::new(101 + k as u32 * 17, false).mesh()
}

pub(crate) fn stone_mesh(k: usize) -> Mesh {
    LumpGeometry::new(907 + k as u32 * 31, true).mesh()
}

const GRAIN_PX: usize = 128;

/// Crumbs, pits and grit in shades of grey around 0.8, to be multiplied by a colour.
fn grain_pixels(seed: u32) -> Vec<u8> {
    // Value noise that joins up with itself at the edges.
    let noise = |x: f32, y: f32, cells: u32, salt: u32| {
        let (fx, fy) = (x * cells as f32, y * cells as f32);
        let (ix, iy) = (fx as u32, fy as u32);
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (tx, ty) = (s(fx.fract()), s(fy.fract()));
        let at = |i: u32, j: u32| chance(seed ^ salt, ((iy + j) % cells) * 4096 + (ix + i) % cells);
        let a = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
        let b = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
        a + (b - a) * ty
    };
    let mut data = Vec::with_capacity(GRAIN_PX * GRAIN_PX * 4);
    for y in 0..GRAIN_PX {
        for x in 0..GRAIN_PX {
            let (u, v) = (x as f32 / GRAIN_PX as f32, y as f32 / GRAIN_PX as f32);
            let body = noise(u, v, 5, 1) * 0.45 + noise(u, v, 13, 2) * 0.33 + noise(u, v, 37, 3) * 0.22;
            let grit = noise(u, v, 64, 4);
            let pit = if noise(u, v, 21, 5) < 0.2 { 0.72 } else { 1.0 };
            let l = (0.52 + 0.56 * body + if grit > 0.86 { 0.16 } else { 0.0 }) * pit;
            let l = (l.clamp(0.0, 1.0) * 255.0).round() as u8;
            data.extend_from_slice(&[l, l, l, 255]);
        }
    }
    data
}

pub(crate) fn grain_image(seed: u32) -> Image {
    let mut image = Image::new(
        Extent3d { width: GRAIN_PX as u32, height: GRAIN_PX as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        grain_pixels(seed),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
    image.sampler = crate::props::repeating_sampler();
    image
}

/// Matte earth or stone of colour `rgb` with the grain `grain`.
pub(crate) fn grained_material(grain: Handle<Image>, rgb: [f32; 3], roughness: f32) -> StandardMaterial {
    // The grain takes a fifth of the light away.
    let lift = |c: f32| (c * 1.12).min(1.0);
    StandardMaterial {
        base_color: Color::srgb(lift(rgb[0]), lift(rgb[1]), lift(rgb[2])),
        base_color_texture: Some(grain),
        perceptual_roughness: roughness,
        reflectance: 0.25,
        ..default()
    }
}

/// How big (m) a clod is, for `roll` in `0..1`: crumbs mostly, and here and there a lump.
pub(crate) fn clod_size_m(roll: f32) -> f32 {
    0.03 + 0.15 * roll.clamp(0.0, 1.0).powi(3)
}

/// A spray of clods.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Clods {
    pub count: usize,
    /// Speed outward and upward (m/s): at least, and up to so much more.
    pub out: (f32, f32),
    pub up: (f32, f32),
    pub life: (f32, f32),
    /// How big they are next to a mortar bomb's.
    pub big: f32,
}

/// Throws `clods` from `from`, each its own shape, turned its own way.
pub(crate) fn throw_clods(
    commands: &mut Commands,
    shapes: &[Handle<Mesh>; LUMPS],
    material: &Handle<StandardMaterial>,
    vfx: &mut CombatVfxState,
    from: Vec3,
    clods: Clods,
) {
    for i in 0..clods.count {
        let a = (i as f32 + vfx.next_f32()) / clods.count as f32 * TAU;
        let size = clod_size_m(vfx.next_f32()) * clods.big;
        // Crumbs are flung farther than lumps.
        let light = 1.15 - (size / 0.36).min(0.45);
        let out = (clods.out.0 + clods.out.1 * vfx.next_f32()) * light;
        let up = (clods.up.0 + clods.up.1 * vfx.next_f32()) * light;
        let turned = Quat::from_euler(EulerRot::XYZ, vfx.next_f32() * TAU, vfx.next_f32() * TAU, 0.0);
        commands.spawn((
            Mesh3d(shapes[i % LUMPS].clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(from).with_rotation(turned).with_scale(Vec3::splat(size)),
            bevy::pbr::NotShadowCaster,
            CombatVfxParticle {
                vel: Vec3::new(a.cos() * out, up, a.sin() * out),
                age: 0.0,
                max_age: clods.life.0 + clods.life.1 * vfx.next_f32(),
                start_scale: size,
                end_scale: size * 0.8,
                gravity: 15.0,
                spin: (vfx.next_f32() - 0.5) * 14.0,
            },
            MapScopedEntity,
        ));
    }
}

// ----- Burning vehicles ------------------------------------------------------------

/// Seconds between two beats of a burning hull.
pub(crate) const VEHICLE_FIRE_BEAT_SECS: f32 = 0.09;

/// One beat of fire on a hull at `at` (its engine deck, or the middle of a wreck): a tongue of
/// flame, on every third the rolling fire it stands in, on some a few embers, and the soot that
/// comes off the top. `size` is 1 for a hull that is still driving. `beat` counts them, `rand`
/// yields `0..1`; `drift` is the pull of the moving hull. Returns the sprites spawned.
#[allow(clippy::too_many_arguments)]
pub(crate) fn vehicle_fire_beat(
    commands: &mut Commands,
    fx: &BuildingFireFxAssets,
    at: Vec3,
    drift: Vec3,
    size: f32,
    beat: u32,
    rand: &mut dyn FnMut() -> f32,
) -> usize {
    let size = size.clamp(0.3, 2.5);
    let mut spawned = 0;
    let mut put = |sheet, life: f32, dims: Vec2, grow: f32, vel: Vec3, buoyancy: f32, drag: f32, seed: f32, pos: Vec3| {
        let sprite = BuildingFireSprite {
            sheet,
            age: 0.0,
            life,
            vel: vel + drift,
            buoyancy,
            drag,
            start_size: dims,
            end_size: dims * grow,
            frame: 0,
            step: 0,
            seed,
        };
        spawn_building_fire_sprite(commands, fx, pos, sprite);
        spawned += 1;
    };
    let mut off = |reach: f32| Vec3::new((rand() - 0.5) * reach, 0.0, (rand() - 0.5) * reach) * size;
    let (tongue, heart, puff) = (off(0.9), off(0.5), off(0.6));
    let h = (0.85 + 0.75 * rand()) * size;
    put(
        BuildingFireSheet::Flame,
        0.42 + 0.26 * rand(),
        Vec2::new(h * 0.66, h),
        1.25,
        Vec3::new(0.18, 0.9 + 0.5 * rand(), 0.08),
        1.2,
        0.5,
        rand(),
        at + tongue + Vec3::Y * h * 0.34,
    );
    if beat.is_multiple_of(3) {
        let d = (0.75 + 0.35 * rand()) * size;
        put(
            BuildingFireSheet::Fireball,
            0.6 + 0.2 * rand(),
            Vec2::splat(d),
            1.5,
            Vec3::new(0.15, 1.1, 0.06),
            0.9,
            0.6,
            rand(),
            at + heart + Vec3::Y * d * 0.3,
        );
    }
    if rand() < 0.3 {
        let a = rand() * TAU;
        put(
            BuildingFireSheet::Embers,
            0.9 + 0.7 * rand(),
            Vec2::splat((0.10 + 0.08 * rand()) * size.sqrt()),
            0.5,
            Vec3::new(a.cos() * 0.7 + 0.25, 1.9 + 1.4 * rand(), a.sin() * 0.7 + 0.1),
            0.6,
            0.4,
            rand(),
            at + tongue,
        );
    }
    if beat.is_multiple_of(4) {
        let d = (0.8 + 0.3 * rand()) * size;
        put(
            BuildingFireSheet::Smoke,
            2.2 + 0.8 * rand(),
            Vec2::splat(d),
            3.4,
            Vec3::new(0.3, 1.7 + 0.5 * rand(), 0.14),
            0.5,
            0.25,
            rand(),
            at + puff + Vec3::Y * 0.75 * size,
        );
    }
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{ExplosionFxLayer, RetailExplosionFxTextures};
    use bevy::ecs::world::CommandQueue;

    #[test]
    fn m87_clods_are_small_rough_lumps_and_no_two_alike() {
        let sizes: Vec<f32> = (0..=100).map(|k| clod_size_m(k as f32 / 100.0)).collect();
        assert!(sizes.is_sorted() && sizes[0] >= 0.02 && sizes[100] <= 0.2, "{} .. {}", sizes[0], sizes[100]);
        assert!(sizes[50] < 0.06, "most are crumbs: {}", sizes[50]);
        for angular in [false, true] {
            let all: Vec<LumpGeometry> = (0..LUMPS as u32).map(|k| LumpGeometry::new(101 + k * 17, angular)).collect();
            for (i, g) in all.iter().enumerate() {
                let faces = g.indices.len() / 3;
                assert!(if angular { faces == 80 } else { faces == 320 }, "{faces} faces");
                assert_eq!([g.normals.len(), g.uvs.len()], [g.positions.len(); 2]);
                let reach: Vec<f32> = g.positions.iter().map(|p| Vec3::from_array(*p).length()).collect();
                let (lo, hi) = (reach.iter().copied().fold(9.0, f32::min), reach.iter().copied().fold(0.0, f32::max));
                assert!(hi < 0.75 && hi > 0.3 && hi / lo > 1.4, "neither a ball nor a needle: {lo} {hi}");
                // Every face looks outward.
                for t in g.indices.chunks(3) {
                    let [a, b, c] = [0, 1, 2].map(|k| Vec3::from_array(g.positions[t[k] as usize]));
                    assert!((b - a).cross(c - a).dot(a + b + c) > 0.0, "{i}: inside out");
                }
                assert!(all[..i].iter().all(|o| o.positions != g.positions));
            }
        }
        let grain = grain_pixels(3);
        let lights: Vec<u8> = grain.chunks(4).map(|p| p[0]).collect();
        let (lo, hi) = (*lights.iter().min().unwrap(), *lights.iter().max().unwrap());
        assert!(hi - lo > 90, "a flat colour: {lo}..{hi}");
    }

    #[test]
    fn m87_a_burning_hull_wears_flames_fire_embers_and_soot() {
        let (mut meshes, mut mats, mut images) = (Assets::<Mesh>::default(), Assets::default(), Assets::default());
        let fx = BuildingFireFxAssets::build(None, &mut meshes, &mut mats, &mut images);
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        let mut k = 0;
        let mut rand = || {
            k += 1;
            chance(5, k)
        };
        let at = Vec3::new(4.0, 2.0, -3.0);
        let mut put = 0;
        for beat in 0..24 {
            put += vehicle_fire_beat(&mut Commands::new(&mut queue, &world), &fx, at, Vec3::ZERO, 1.0, beat, &mut rand);
        }
        queue.apply(&mut world);
        let all: Vec<(BuildingFireSprite, Vec3)> =
            world.query::<(&BuildingFireSprite, &Transform)>().iter(&world).map(|(s, t)| (s.clone(), t.translation)).collect();
        assert_eq!(all.len(), put);
        for sheet in BuildingFireSheet::ALL {
            let of: Vec<_> = all.iter().filter(|(s, _)| s.sheet == sheet).collect();
            assert!(!of.is_empty(), "no {sheet:?}");
            for (s, p) in of {
                assert!((p.xz() - at.xz()).length() < 1.0 && p.y >= at.y, "{sheet:?} beside the hull: {p}");
                assert!(s.start_size.max_element() < 2.0 && s.vel.y > 0.0, "{s:?}");
            }
        }
        // A flame overlaps the next ones: the fire never goes out between two beats.
        assert!(all.iter().filter(|(s, _)| s.sheet == BuildingFireSheet::Flame).all(|(s, _)| s.life > 4.0 * VEHICLE_FIRE_BEAT_SECS));
    }

    #[test]
    fn m87_a_mortar_bomb_throws_soil_in_layers_that_fade_smoothly() {
        use crate::battle_fx::{FX_FADE_STEPS, explosion_fx_recipe, fx_step_alpha};
        use crate::munitions::{Munition, munition_fx_recipe};
        for recipe in [explosion_fx_recipe(poz2_sim::combat::ordnance_classes::OrdnanceClass::MortarOrGrenade, 4.0, false), munition_fx_recipe(Munition::Mortar, false)] {
            let earth = recipe.layer(ExplosionFxLayer::DirtBlast).expect("a cloud of earth");
            let spray = recipe.layer(ExplosionFxLayer::SoilSpray).expect("a spray of soil");
            assert!(spray.rise_mps > 0.0 && spray.gravity > earth.gravity, "it falls back: {spray:?}");
            assert!(recipe.layer(ExplosionFxLayer::SmokeCloud).is_some());
        }
        assert!(explosion_fx_recipe(poz2_sim::combat::ordnance_classes::OrdnanceClass::MortarOrGrenade, 4.0, true).layer(ExplosionFxLayer::SoilSpray).is_none(), "on snow");
        // One step of the fade is hardly seen.
        assert!((0..FX_FADE_STEPS - 1).all(|k| fx_step_alpha(k) - fx_step_alpha(k + 1) < 0.07));
        assert!(!ExplosionFxLayer::SoilSpray.additive());
        let mut images = Assets::<Image>::default();
        assert!(RetailExplosionFxTextures::load(None, &mut images).get(ExplosionFxLayer::SoilSpray).is_some());
    }
}
