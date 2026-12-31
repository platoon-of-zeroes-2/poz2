//! Retail explosion tiers, munition sprites, camera shake and the
//! directional air-strike aircraft.
//!
//! * BUG-097: every blast draws layered camera-facing retail `fx/textures` sprites
//!   ([`units::RetailExplosionFxTextures`]) sized by its sim [`OrdnanceClass`]
//!   ([`explosion_fx_recipe`]): flash, fireball, dirt or snow blast, smoke cloud, sparks,
//!   a ground shockwave for the big ones, debris and camera shake for the colossal tier.
//! * BUG-103: cannon rounds carry a retail tracer ribbon, shell trail and muzzle flash;
//!   rockets an exhaust flame sprite and a smoke trail; heavy shells a thin shell trail.
//! * BUG-096: [`sync_directional_strikes`] flies each `ActiveDirectionalStrike` down its
//!   corridor (dive, bank, spinning propeller) and fires its guns, rockets or bombs at
//!   the sim's impact points; the sim's stand-in shells stay hidden.

use crate::ice_surface::SurfaceHeight;
use super::*;
use crate::air_aim::Border;
use crate::aircraft_flight::{Flight, Orders, Pilot, Skyline, Trim};
use crate::units::{ExplosionFxLayer, FxSheetLayout, RetailAircraftArt, RetailExplosionFxTextures};
use crate::debris_fx::LUMPS;
use crate::graphics_presets::GraphicsQuality;
use poz2_sim::combat::ordnance_classes::{ClassifiedExplosion, OrdnanceClass};
use poz2_sim::commanders::directional_air_strikes::{ActiveDirectionalStrike, AircraftKind};

// =======================================================================================
// Sprite assets
// =======================================================================================

/// Alpha steps each layer's material is built in; a sprite swaps step as it fades.
pub(crate) const FX_FADE_STEPS: usize = 16;

/// The quad and the per-layer fade materials every M55 sprite draws with.
#[derive(Resource, Clone)]
pub(crate) struct ExplosionFxAssets {
    /// A 1x1 quad in the XY plane, facing +Z (whole texture).
    pub quad: Handle<Mesh>,
    /// M58: one quad per sheet cell of each layer (play order), sized to the cell's
    /// aspect; streak layers lay the cell's long `U` side along local `Y`.
    pub frames: HashMap<ExplosionFxLayer, Vec<Handle<Mesh>>>,
    /// M58: how each layer's texture is cut into cells.
    pub layouts: HashMap<ExplosionFxLayer, FxSheetLayout>,
    /// [`FX_FADE_STEPS`] materials per layer, step 0 fully opaque.
    pub mats: HashMap<ExplosionFxLayer, Vec<Handle<StandardMaterial>>>,
    /// Layers drawn with the retail sprite (the rest are procedural).
    pub retail_layers: usize,
}

/// Colour (sRGB) of the matter layers: dirt, snow, dust and smoke, never brighter than what
/// they are made of. Retail sprites are mostly grey-scale, so this is the colour they show.
/// The layers that burn take [`fx_layer_heat`] instead.
pub(crate) fn fx_layer_tint(layer: ExplosionFxLayer) -> [f32; 3] {
    use ExplosionFxLayer as L;
    match layer {
        L::DirtBlast => [0.50, 0.42, 0.33],
        L::SoilSpray => [0.36, 0.29, 0.21],
        L::SnowBlast => [0.86, 0.90, 0.95],
        L::SmokeCloud => [0.40, 0.345, 0.285],
        L::Shockwave => [0.70, 0.66, 0.58],
        L::RocketTrail => [0.70, 0.69, 0.67],
        L::ShellTrail => [0.72, 0.72, 0.71],
        L::OilySmoke => [0.150, 0.132, 0.116],
        _ => [1.0, 1.0, 1.0],
    }
}

/// The linear colour of a burning layer when it is fresh and when it is nearly out, brighter
/// than white at first so the tone curve rolls it off the way film does: a white-gold heart
/// that cools through orange to a dull red. An unlit material draws no `emissive`, so the
/// heat has to be in the base colour. `None` for dirt, snow, dust and smoke.
pub(crate) fn fx_layer_heat(layer: ExplosionFxLayer) -> Option<[[f32; 3]; 2]> {
    use ExplosionFxLayer as L;
    // data-driven-ok: our own exposure of the retail sprites, no retail field holds it.
    Some(match layer {
        L::Flash => [[4.4, 3.2, 1.5], [2.4, 1.05, 0.16]],
        L::Fireball => [[3.0, 1.50, 0.26], [0.95, 0.20, 0.0]],
        L::Sparks => [[4.0, 2.2, 0.50], [1.8, 0.48, 0.03]],
        L::RocketFlame => [[3.4, 1.8, 0.42], [1.5, 0.42, 0.03]],
        L::Tracer => [[2.7, 1.62, 0.66], [1.5, 0.62, 0.17]],
        L::MuzzleFlash => [[3.6, 2.35, 1.05], [1.9, 0.62, 0.14]],
        _ => return None,
    })
}

/// The colour ramp `hot` to `cool` at `heat` (1 fresh, 0 burnt out). It cools fast at first,
/// so most of a fireball's life is orange and only its birth is near white.
pub(crate) fn cooled(hot: [f32; 3], cool: [f32; 3], heat: f32) -> LinearRgba {
    let h = heat.clamp(0.0, 1.0).powf(1.5);
    LinearRgba::rgb(cool[0] + (hot[0] - cool[0]) * h, cool[1] + (hot[1] - cool[1]) * h, cool[2] + (hot[2] - cool[2]) * h)
}

/// The colour a sprite of `layer` is multiplied by at fade step `step`: burning layers cool as
/// they fade, matter keeps its colour. The steps are the materials the sprite already swaps
/// through, so the cooling costs nothing.
pub(crate) fn fx_step_colour(layer: ExplosionFxLayer, step: usize) -> LinearRgba {
    match fx_layer_heat(layer) {
        Some([hot, cool]) => cooled(hot, cool, fx_step_alpha(step)),
        None => {
            let [r, g, b] = fx_layer_tint(layer);
            let c = Color::srgb(r, g, b).to_linear();
            // Smoke and flung earth let the daylight through as they thin out.
            let thin = 1.0 + 0.5 * (1.0 - fx_step_alpha(step));
            LinearRgba::rgb((c.red * thin).min(1.0), (c.green * thin).min(1.0), (c.blue * thin).min(1.0))
        }
    }
}

/// Peak opacity of a layer's sprite.
pub(crate) fn fx_layer_peak_alpha(layer: ExplosionFxLayer) -> f32 {
    use ExplosionFxLayer as L;
    match layer {
        L::SmokeCloud => 0.82,
        L::OilySmoke => 0.9,
        L::DirtBlast | L::SnowBlast => 0.9,
        L::SoilSpray => 1.0,
        L::Shockwave => 0.55,
        L::RocketTrail => 0.55,
        L::ShellTrail => 0.4,
        _ => 1.0,
    }
}

/// Opacity factor (`1` at step 0) of fade step `step`.
pub(crate) fn fx_step_alpha(step: usize) -> f32 {
    1.0 - step.min(FX_FADE_STEPS - 1) as f32 / FX_FADE_STEPS as f32
}

/// The fade step closest to opacity factor `alpha` (0..1).
pub(crate) fn fx_fade_step(alpha: f32) -> usize {
    let a = alpha.clamp(0.0, 1.0);
    (((1.0 - a) * FX_FADE_STEPS as f32).round() as usize).min(FX_FADE_STEPS - 1)
}

/// Opacity factor of a sprite of `layer` at life fraction `u`: smoke, dirt and trails
/// fade in quickly and thin out; glowing layers start at full strength and die fast.
pub(crate) fn fx_layer_alpha(layer: ExplosionFxLayer, u: f32) -> f32 {
    use ExplosionFxLayer as L;
    let u = u.clamp(0.0, 1.0);
    match layer {
        L::SmokeCloud | L::OilySmoke | L::DirtBlast | L::SoilSpray | L::SnowBlast | L::RocketTrail | L::ShellTrail => {
            let fade_in = (u / 0.08).min(1.0);
            fade_in * (1.0 - u).powf(1.2)
        }
        _ => (1.0 - u).powf(1.6),
    }
}

/// Layers drawn as a streak along an axis ([`ExplosionFxSprite::axis`] or a parent's
/// `look_to`): their retail textures run along `U`, so the quad turns the cell to lay
/// `U` along the streak's local `Y`.
pub(crate) fn fx_layer_is_streak(layer: ExplosionFxLayer) -> bool {
    matches!(layer, ExplosionFxLayer::Tracer | ExplosionFxLayer::ShellTrail)
}

/// Width and height of a puff quad showing a cell of aspect `aspect` (w / h) at the
/// area of a unit square, the aspect held to 1:2..2:1 so a long strip never turns into a
/// needle.
pub(crate) fn fx_puff_quad_size(aspect: f32) -> Vec2 {
    let a = if aspect.is_finite() && aspect > 0.0 { aspect.clamp(0.5, 2.0) } else { 1.0 };
    Vec2::new(a.sqrt(), 1.0 / a.sqrt())
}

/// A quad of `size` in the XY plane facing +Z showing the `uv_min..uv_max` cell; with
/// `streak` the cell's `U` runs up local `Y` (bottom `uv_min.x`, top `uv_max.x`) and its
/// `V` across local `X`.
pub(crate) fn fx_cell_quad(uv_min: Vec2, uv_max: Vec2, size: Vec2, streak: bool) -> Mesh {
    let (hx, hy) = (size.x * 0.5, size.y * 0.5);
    // Corners: bottom-left, bottom-right, top-right, top-left.
    let corners = [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let mut positions = Vec::with_capacity(4);
    let mut uvs = Vec::with_capacity(4);
    for (x, y) in corners {
        positions.push([x * hx, y * hy, 0.0]);
        let (fx, fy) = (x * 0.5 + 0.5, y * 0.5 + 0.5);
        let (fu, fv) = if streak { (fy, fx) } else { (fx, 1.0 - fy) };
        uvs.push([uv_min.x + (uv_max.x - uv_min.x) * fu, uv_min.y + (uv_max.y - uv_min.y) * fv]);
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    mesh
}

impl ExplosionFxAssets {
    pub(crate) fn build(
        tex: &RetailExplosionFxTextures,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        let quad = meshes.add(Rectangle::new(1.0, 1.0));
        let mut mats = HashMap::new();
        let mut frames = HashMap::new();
        let mut layouts = HashMap::new();
        for layer in ExplosionFxLayer::ALL {
            let layout = tex.layout(layer);
            let streak = fx_layer_is_streak(layer);
            let size = if streak { Vec2::ONE } else { fx_puff_quad_size(tex.cell_aspect(layer)) };
            let quads = (0..layout.frames())
                .map(|f| {
                    let (lo, hi) = layout.cell_uv(f);
                    meshes.add(fx_cell_quad(lo, hi, size, streak))
                })
                .collect();
            frames.insert(layer, quads);
            layouts.insert(layer, layout);
            let peak = fx_layer_peak_alpha(layer);
            let steps = (0..FX_FADE_STEPS)
                .map(|step| {
                    let a = peak * fx_step_alpha(step);
                    materials.add(StandardMaterial {
                        base_color: fx_step_colour(layer, step).with_alpha(a).into(),
                        base_color_texture: tex.get(layer),
                        unlit: true,
                        alpha_mode: if layer.additive() { AlphaMode::Add } else { AlphaMode::Blend },
                        cull_mode: None,
                        double_sided: true,
                        fog_enabled: true,
                        ..default()
                    })
                })
                .collect();
            mats.insert(layer, steps);
        }
        let retail_layers = ExplosionFxLayer::ALL.iter().filter(|l| tex.is_retail(**l)).count();
        Self { quad, frames, layouts, mats, retail_layers }
    }

    /// The sheet layout of `layer`.
    pub(crate) fn layout(&self, layer: ExplosionFxLayer) -> FxSheetLayout {
        self.layouts.get(&layer).copied().unwrap_or(FxSheetLayout::SINGLE)
    }

    /// The quad showing play-order frame `frame` of `layer` (never the whole sheet).
    pub(crate) fn frame_mesh(&self, layer: ExplosionFxLayer, frame: u32) -> Handle<Mesh> {
        self.frames
            .get(&layer)
            .and_then(|v| v.get(frame as usize).or_else(|| v.first()))
            .cloned()
            .unwrap_or_else(|| self.quad.clone())
    }

    /// The material of `layer` at opacity factor `alpha`.
    pub(crate) fn material(&self, layer: ExplosionFxLayer, alpha: f32) -> Option<Handle<StandardMaterial>> {
        self.mats.get(&layer)?.get(fx_fade_step(alpha)).cloned()
    }
}

/// Startup: decode the retail FX sprites (procedural without an install) and build the
/// fade materials.
pub(crate) fn setup_explosion_fx_assets(
    mut commands: Commands,
    vfs_res: Option<Res<VfsResource>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let vfs = vfs_res.as_ref().map(|v| v.vfs.as_ref());
    let tex = RetailExplosionFxTextures::load(vfs, &mut images);
    let assets = ExplosionFxAssets::build(&tex, &mut meshes, &mut materials);
    info!(
        "M55 FX: {} of {} explosion sprite layers from the retail archive",
        assets.retail_layers,
        ExplosionFxLayer::ALL.len()
    );
    commands.insert_resource(tex);
    commands.insert_resource(assets);
}

// =======================================================================================
// BUG-097: explosion tiers
// =======================================================================================

/// One layer of a blast recipe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FxLayerSpec {
    pub layer: ExplosionFxLayer,
    pub count: usize,
    /// Starting size (m) and its growth over the sprite's life.
    pub size_m: f32,
    pub grow: f32,
    pub life_secs: f32,
    /// Launch speed up and out (m/s).
    pub rise_mps: f32,
    pub spread_mps: f32,
    pub delay_secs: f32,
    pub gravity: f32,
    /// Spawn height over the ground (m).
    pub lift_m: f32,
}

/// Everything one blast draws.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExplosionFxRecipe {
    pub class: OrdnanceClass,
    pub layers: Vec<FxLayerSpec>,
    /// Chunks of earth and wreckage thrown out.
    pub debris: usize,
    /// Multiplier on the blast's point-light flash.
    pub flash_scale: f32,
    /// Camera trauma (0..1) at the blast; 0 for no shake.
    pub shake: f32,
    /// How far and how big the thrown chunks fly (1 = a mortar bomb).
    pub debris_scale: f32,
}

impl ExplosionFxRecipe {
    /// Burst in water: no dirt or snow and no clods, the surface plume throws up the geyser.
    pub(crate) fn drown(&mut self) {
        self.layers.retain(|l| {
            !matches!(l.layer, ExplosionFxLayer::DirtBlast | ExplosionFxLayer::SoilSpray | ExplosionFxLayer::SnowBlast)
        });
        self.debris = 0;
    }
}

#[cfg(test)]
impl ExplosionFxRecipe {
    pub(crate) fn sprite_count(&self) -> usize {
        self.layers.iter().map(|l| l.count).sum()
    }

    pub(crate) fn layer(&self, layer: ExplosionFxLayer) -> Option<&FxLayerSpec> {
        self.layers.iter().find(|l| l.layer == layer)
    }

    pub(crate) fn max_size_m(&self) -> f32 {
        self.layers.iter().map(|l| l.size_m * l.grow).fold(0.0, f32::max)
    }
}

/// Size multiplier of each yield tier.
pub(crate) fn explosion_tier_scale(class: OrdnanceClass) -> f32 {
    match class {
        OrdnanceClass::SmallArms => 0.4,
        OrdnanceClass::MortarOrGrenade => 1.0,
        OrdnanceClass::CannonShell => 1.1,
        OrdnanceClass::RocketSalvo => 1.3,
        OrdnanceClass::SatchelOrMine => 1.45,
        OrdnanceClass::HeavyArtillery => 2.0,
        OrdnanceClass::Colossal => 3.2,
    }
}

/// The layered sprites of a blast of `class` and sim `radius` on snow or not.
pub(crate) fn explosion_fx_recipe(class: OrdnanceClass, radius: f32, snow: bool) -> ExplosionFxRecipe {
    use ExplosionFxLayer as L;
    use OrdnanceClass as C;
    let s = explosion_tier_scale(class);
    let k = s * (radius / 4.0).clamp(0.7, 1.5);
    // Sprite counts per layer: (fireball, ground blast, smoke, sparks).
    let (fire_n, ground_n, smoke_n, spark_n) = match class {
        C::SmallArms => (0, 1, 0, 0),
        C::MortarOrGrenade => (1, 3, 2, 1),
        C::CannonShell => (2, 3, 2, 1),
        C::RocketSalvo => (2, 3, 3, 3),
        C::SatchelOrMine => (2, 4, 3, 1),
        C::HeavyArtillery => (3, 6, 5, 2),
        C::Colossal => (6, 10, 9, 4),
    };
    let mut layers = vec![FxLayerSpec {
        layer: L::Flash,
        count: 1,
        size_m: 2.4 * k,
        grow: 1.6,
        life_secs: 0.1 + 0.03 * s,
        rise_mps: 0.0,
        spread_mps: 0.0,
        delay_secs: 0.0,
        gravity: 0.0,
        lift_m: (0.9 * k).min(3.0),
    }];
    if fire_n > 0 {
        layers.push(FxLayerSpec {
            layer: L::Fireball,
            count: fire_n,
            size_m: 1.5 * k,
            grow: 2.0,
            life_secs: 0.35 + 0.12 * s,
            rise_mps: 1.5 + 0.6 * s,
            spread_mps: 1.0 * k,
            delay_secs: 0.0,
            gravity: 0.0,
            lift_m: 0.8 * k,
        });
    }
    layers.push(FxLayerSpec {
        layer: if snow { L::SnowBlast } else { L::DirtBlast },
        count: ground_n,
        size_m: 1.2 * k,
        grow: 2.6,
        life_secs: 1.1 + 0.25 * s,
        rise_mps: 4.5 * k.sqrt(),
        spread_mps: 2.2 * k,
        delay_secs: 0.02,
        gravity: 5.0,
        lift_m: 0.4,
    });
    if !snow {
        // M87: crumbs and grit flying through the cloud, sharp where the cloud is soft.
        layers.push(FxLayerSpec {
            layer: L::SoilSpray,
            count: ground_n.div_ceil(2),
            size_m: 1.3 * k,
            grow: 2.3,
            life_secs: 0.8 + 0.2 * s,
            rise_mps: 6.0 * k.sqrt(),
            spread_mps: 1.4 * k,
            delay_secs: 0.0,
            gravity: 9.0,
            lift_m: 0.5,
        });
    }
    if smoke_n > 0 {
        layers.push(FxLayerSpec {
            layer: L::SmokeCloud,
            count: smoke_n,
            size_m: 2.0 * k,
            grow: 2.4,
            life_secs: 3.0 + 1.5 * s,
            rise_mps: 0.9 + 0.2 * s,
            spread_mps: 0.8 * k,
            delay_secs: 0.08,
            gravity: 0.0,
            lift_m: 1.2 * k,
        });
    }
    if spark_n > 0 {
        layers.push(FxLayerSpec {
            layer: L::Sparks,
            count: spark_n,
            size_m: 1.2 * k,
            grow: 1.8,
            life_secs: 0.35 + 0.05 * s,
            rise_mps: 2.0 * s,
            spread_mps: 3.0 * k,
            delay_secs: 0.0,
            gravity: 3.0,
            lift_m: 0.7 * k,
        });
    }
    if matches!(class, C::SatchelOrMine | C::HeavyArtillery | C::Colossal) {
        layers.push(FxLayerSpec {
            layer: L::Shockwave,
            count: 1,
            size_m: 1.0 * k,
            grow: 7.0,
            life_secs: 0.45 + 0.05 * s,
            rise_mps: 0.0,
            spread_mps: 0.0,
            delay_secs: 0.0,
            gravity: 0.0,
            lift_m: 0.15,
        });
    }
    let debris = match class {
        C::SmallArms | C::MortarOrGrenade => 0,
        C::CannonShell | C::RocketSalvo => 4,
        C::SatchelOrMine => 6,
        C::HeavyArtillery => 10,
        C::Colossal => 24,
    };
    let shake = match class {
        C::Colossal => 1.0,
        C::HeavyArtillery => 0.35,
        _ => 0.0,
    };
    ExplosionFxRecipe { class, layers, debris, flash_scale: s.clamp(0.5, 3.0), shake, debris_scale: s }
}

/// Whether a burst is a light or medium HE shell's: the 75 and 76 mm guns, a tank's round.
pub(crate) fn is_light_he(munition: Option<crate::munitions::Munition>, class: OrdnanceClass) -> bool {
    use crate::munitions::Munition as M;
    munition.map_or(class == OrdnanceClass::CannonShell, |m| matches!(m, M::Shell75 | M::LightArtillery))
}

/// Issue #82: a light HE shell throws up earth, not light. The near-white flash card becomes a
/// small amber core that is gone in a few frames, the fireball a third of a second of orange
/// rolling into the dirt and smoke that swallow it,
/// and what goes up depends on the ground (`surface`) and on the shell (`seed`, 0..1): a tall
/// jet, a wide crown or a low rolling cloud, never the same picture twice in a row.
pub(crate) fn earth_burst(recipe: &mut ExplosionFxRecipe, surface: SurfaceMaterialKind, seed: f32) {
    use ExplosionFxLayer as L;
    use SurfaceMaterialKind as S;
    let pick = |salt: f32| (seed * 97.31 + salt * 0.618).fract();
    let vary = |salt: f32, lo: f32, hi: f32| lo + (hi - lo) * pick(salt);
    // How high, how wide and how smoky this one is.
    let (tall, wide, smoky) = match (pick(1.0) * 3.0) as u32 {
        0 => (1.35, 0.75, 0.9),
        1 => (0.8, 1.4, 1.0),
        _ => (0.65, 1.1, 1.35),
    };
    // Wet ground flies in lumps and smokes little; stone gives dust and chips, no soil.
    let (soil, smoke, clods) = match surface {
        S::Mud => (1.35, 0.75, 1.5),
        S::Stone => (0.6, 1.2, 0.8),
        S::Snow => (0.8, 0.85, 1.0),
        _ => (1.0, 1.0, 1.2),
    };
    let mut under_snow = None;
    for (i, l) in recipe.layers.iter_mut().enumerate() {
        let salt = 2.0 + i as f32 * 3.0;
        let size = vary(salt, 0.85, 1.2);
        match l.layer {
            L::Flash => {
                l.layer = L::Fireball;
                l.size_m *= 0.5;
                l.grow = 1.4;
                l.life_secs = 0.10;
            }
            L::Fireball => {
                l.count = l.count.min(1);
                l.size_m *= 0.85 * size;
                l.life_secs = 0.34;
            }
            L::DirtBlast | L::SnowBlast => {
                if l.layer == L::SnowBlast && under_snow.is_none() {
                    // The frozen earth from under the snow, darker, in the middle of it.
                    under_snow = Some(FxLayerSpec { layer: L::DirtBlast, count: 1, size_m: l.size_m * 0.7, ..*l });
                }
                l.count += usize::from(pick(salt + 1.0) > 0.5);
                l.size_m *= size;
                l.rise_mps *= tall * vary(salt + 2.0, 0.9, 1.15);
                l.spread_mps *= wide;
            }
            L::SoilSpray => {
                l.count += usize::from(soil > 1.2);
                l.size_m *= soil * size;
                l.rise_mps *= tall;
                l.spread_mps *= wide;
            }
            L::SmokeCloud => {
                l.count = (l.count + usize::from(smoky > 1.2)).max(1);
                l.size_m *= smoke * smoky * size;
                l.life_secs *= vary(salt + 1.0, 0.7, 1.05);
            }
            L::Sparks => l.count = l.count.min(1),
            _ => {}
        }
    }
    recipe.layers.extend(under_snow);
    recipe.debris = ((recipe.debris.max(5) as f32) * clods * vary(50.0, 0.8, 1.3)).round() as usize;
    recipe.flash_scale *= 0.6;
}

/// The sim's class of the fresh blast at `(x, z)` (from `last_explosion_classes`), or a
/// class read off its radius when the sim did not note it.
pub(crate) fn explosion_class_at(classes: &[ClassifiedExplosion], x: f32, z: f32, radius: f32) -> OrdnanceClass {
    classes
        .iter()
        .map(|c| ((c.x - x).powi(2) + (c.z - z).powi(2), c.class))
        .filter(|(d2, _)| *d2 <= 2.25)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c)
        .unwrap_or_else(|| poz2_sim::combat::ordnance_classes::classify_ordnance("", None, 0.0, radius))
}

/// A sprite drawn and faded by [`animate_explosion_fx_sprites`].
#[derive(Component, Debug, Clone, PartialEq)]
pub(crate) struct ExplosionFxSprite {
    pub layer: ExplosionFxLayer,
    /// Negative while the sprite waits to appear.
    pub age: f32,
    pub life: f32,
    pub vel: Vec3,
    pub gravity: f32,
    pub drag: f32,
    /// Width and height (m) at birth and death.
    pub start_size: Vec2,
    pub end_size: Vec2,
    /// A streak: its long side follows this axis and turns about it to face the camera.
    pub axis: Option<Vec3>,
    /// Lies flat on the ground (shockwave).
    pub flat: bool,
    pub step: usize,
    /// M58: the sheet cell drawn (play order): a variant picked at spawn, or the
    /// flipbook frame of the sprite's age.
    pub frame: u32,
}

impl ExplosionFxSprite {
    pub(crate) fn puff(layer: ExplosionFxLayer, life: f32, size: f32, grow: f32) -> Self {
        Self {
            layer,
            age: 0.0,
            life: life.max(0.02),
            vel: Vec3::ZERO,
            gravity: 0.0,
            drag: 0.0,
            start_size: Vec2::splat(size),
            end_size: Vec2::splat(size * grow),
            axis: None,
            flat: false,
            step: 0,
            frame: 0,
        }
    }
}

/// Size (m) of a sprite at life fraction `u`: fast growth that eases out.
pub(crate) fn fx_sprite_size(sprite: &ExplosionFxSprite, u: f32) -> Vec2 {
    let u = u.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - u).powi(2);
    sprite.start_size.lerp(sprite.end_size, ease)
}

/// Rotation that lays a streak's quad (its height on local Y) along `axis`, turned about
/// it to face a camera at `to_cam` from the streak.
pub(crate) fn axial_billboard_rotation(axis: Vec3, to_cam: Vec3) -> Quat {
    let y = axis.normalize_or(Vec3::Y);
    let mut z = to_cam - y * to_cam.dot(y);
    if z.length_squared() < 1.0e-6 {
        z = y.any_orthonormal_vector();
    }
    let z = z.normalize();
    let x = y.cross(z).normalize();
    Quat::from_mat3(&Mat3::from_cols(x, y, z))
}

/// Spawn one sprite: a variant sheet draws one cell picked from `seed`, a flipbook
/// starts on its first frame.
pub(crate) fn spawn_fx_sprite(commands: &mut Commands, fx: &ExplosionFxAssets, pos: Vec3, mut sprite: ExplosionFxSprite, seed: f32) {
    let Some(mat) = fx.material(sprite.layer, fx_layer_alpha(sprite.layer, 0.0).max(0.6)) else {
        return;
    };
    sprite.frame = fx.layout(sprite.layer).variant_frame((seed * 7.31 + 0.137).fract());
    let mesh = fx.frame_mesh(sprite.layer, sprite.frame);
    let size = fx_sprite_size(&sprite, 0.0);
    let scale = if sprite.age < 0.0 { Vec3::ZERO } else { Vec3::new(size.x, size.y, 1.0) };
    let mut tf = Transform::from_translation(pos).with_scale(scale);
    if sprite.flat {
        tf.rotation = Quat::from_rotation_x(-FRAC_PI_2);
    }
    let billboard = sprite.axis.is_none() && !sprite.flat;
    let mut e = commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(mat),
        tf,
        bevy::light::NotShadowCaster,
        bevy::light::NotShadowReceiver,
        sprite,
        MapScopedEntity,
    ));
    if billboard {
        e.insert(BillboardParticle::new(seed, (seed - 0.5) * 0.8));
    }
}

/// Every sprite, debris chunk and shake of one blast at `ground`.
pub(crate) fn spawn_explosion_fx(
    commands: &mut Commands,
    fx: &ExplosionFxAssets,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    ground: Vec3,
    recipe: &ExplosionFxRecipe,
) {
    for spec in &recipe.layers {
        for i in 0..spec.count {
            let a = vfx.next_f32() * TAU;
            let out = spec.spread_mps * (0.4 + 0.6 * vfx.next_f32());
            let up = spec.rise_mps * (0.7 + 0.6 * vfx.next_f32());
            let jitter = Vec3::new(a.cos(), 0.0, a.sin()) * spec.size_m * 0.25 * vfx.next_f32();
            let mut sprite = ExplosionFxSprite::puff(
                spec.layer,
                spec.life_secs * (0.85 + 0.3 * vfx.next_f32()),
                spec.size_m * (0.85 + 0.3 * vfx.next_f32()),
                spec.grow,
            );
            sprite.vel = Vec3::new(a.cos() * out, up, a.sin() * out);
            sprite.gravity = spec.gravity;
            sprite.drag = match spec.layer {
                ExplosionFxLayer::SmokeCloud => 0.6,
                ExplosionFxLayer::OilySmoke => 0.35,
                _ => 1.2,
            };
            sprite.age = -(spec.delay_secs + i as f32 * 0.025);
            sprite.flat = spec.layer == ExplosionFxLayer::Shockwave;
            let seed = vfx.next_f32();
            spawn_fx_sprite(commands, fx, ground + Vec3::Y * spec.lift_m + jitter, sprite, seed);
        }
    }
    for i in 0..recipe.debris {
        let a = i as f32 / recipe.debris.max(1) as f32 * TAU + vfx.next_f32() * 0.6;
        let s = recipe.debris_scale;
        let out = (3.0 + 7.0 * vfx.next_f32()) * s.sqrt();
        commands.spawn((
            Mesh3d(if i % 3 == 0 { shared.stone_meshes[i % LUMPS].clone() } else { shared.clod_meshes[i % LUMPS].clone() }),
            MeshMaterial3d(if i % 3 == 0 { shared.mat_tank_wreck.clone() } else { shared.mat_dirt_clod.clone() }),
            Transform::from_translation(ground + Vec3::Y * 0.5).with_scale(Vec3::splat(0.3)),
            bevy::light::NotShadowCaster,
            CombatVfxParticle {
                vel: Vec3::new(a.cos() * out, (8.0 + 10.0 * vfx.next_f32()) * s.sqrt(), a.sin() * out),
                age: 0.0,
                max_age: 1.5 + 0.8 * vfx.next_f32(),
                start_scale: 0.12 + 0.4 * vfx.next_f32().powi(2) * s.sqrt(),
                end_scale: 0.1,
                gravity: 16.0,
                spin: 6.0,
            },
            MapScopedEntity,
        ));
    }
}

/// Advance a sprite by `dt`: `(alive, drawn size, alpha)`.
pub(crate) fn step_fx_sprite(sprite: &mut ExplosionFxSprite, pos: &mut Vec3, dt: f32) -> (bool, Vec2, f32) {
    sprite.age += dt;
    if sprite.age < 0.0 {
        return (true, Vec2::ZERO, 0.0);
    }
    if sprite.age >= sprite.life {
        return (false, Vec2::ZERO, 0.0);
    }
    let u = sprite.age / sprite.life;
    sprite.vel.y -= sprite.gravity * dt;
    sprite.vel *= (1.0 - sprite.drag * dt).clamp(0.0, 1.0);
    *pos += sprite.vel * dt;
    (true, fx_sprite_size(sprite, u), fx_layer_alpha(sprite.layer, u))
}

/// Move, grow, fade (material step) and retire every M55 sprite; aim streaks at the camera.
#[allow(clippy::type_complexity)]
pub(crate) fn animate_explosion_fx_sprites(
    mut commands: Commands,
    time: BattleTime,
    fx: Option<Res<ExplosionFxAssets>>,
    cams: Query<&GlobalTransform, With<RtsCamera>>,
    mut sprites: Query<(
        Entity,
        &mut ExplosionFxSprite,
        &mut Transform,
        &mut MeshMaterial3d<StandardMaterial>,
        &mut Mesh3d,
    )>,
) {
    let dt = time.frame_secs(0.1);
    let cam = cams.iter().next().map(|g| g.translation());
    for (ent, mut sprite, mut tf, mut mat, mut mesh) in &mut sprites {
        let mut pos = tf.translation;
        let (alive, size, alpha) = step_fx_sprite(&mut sprite, &mut pos, dt);
        if !alive {
            commands.entity(ent).despawn();
            continue;
        }
        tf.translation = pos;
        tf.scale = Vec3::new(size.x.max(0.0), size.y.max(0.0), 1.0);
        if let (Some(axis), Some(cam)) = (sprite.axis, cam) {
            tf.rotation = axial_billboard_rotation(axis, cam - pos);
        }
        // M58: a flipbook steps through its frames over the sprite's life.
        if sprite.age >= 0.0
            && let Some(fx) = fx.as_deref()
        {
            let layout = fx.layout(sprite.layer);
            if layout.is_flipbook() {
                let frame = layout.flipbook_frame(sprite.age / sprite.life.max(1.0e-3));
                if frame != sprite.frame {
                    sprite.frame = frame;
                    mesh.0 = fx.frame_mesh(sprite.layer, frame);
                }
            }
        }
        let step = fx_fade_step(alpha);
        if step != sprite.step
            && let Some(fx) = fx.as_deref()
            && let Some(h) = fx.material(sprite.layer, alpha)
        {
            sprite.step = step;
            mat.0 = h;
        }
    }
}

// =======================================================================================
// BUG-103: munitions
// =======================================================================================

/// Speed (m/s) of a drawn cannon tracer.
pub(crate) const CANNON_TRACER_MPS: f32 = 260.0;

/// A cannon round: a muzzle-flash sprite, a glowing tracer ribbon flying to the target
/// and a thin shell trail left along the line of fire.
pub(crate) fn spawn_cannon_round_fx(
    commands: &mut Commands,
    fx: &ExplosionFxAssets,
    from: Vec3,
    to: Vec3,
    class: Option<OrdnanceClass>,
    seed: f32,
) {
    let line = to - from;
    let dist = line.length();
    if dist < 0.5 {
        return;
    }
    let dir = line / dist;
    let k = explosion_tier_scale(class.unwrap_or(OrdnanceClass::CannonShell)).clamp(0.8, 2.0);
    let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::MuzzleFlash, 0.09, 1.5 * k, 1.5);
    flash.vel = dir * 2.0;
    spawn_fx_sprite(commands, fx, from + dir * 0.4, flash, seed);
    let flight = (dist / CANNON_TRACER_MPS).clamp(0.04, 1.0);
    let mut tracer = ExplosionFxSprite::puff(ExplosionFxLayer::Tracer, flight, 1.0, 1.0);
    tracer.start_size = Vec2::new(0.32 * k, (4.0 * k).min(dist));
    tracer.end_size = tracer.start_size;
    tracer.vel = dir * CANNON_TRACER_MPS;
    tracer.axis = Some(dir);
    spawn_fx_sprite(commands, fx, from + dir * tracer.start_size.y * 0.5, tracer, seed);
    let mut trail = ExplosionFxSprite::puff(ExplosionFxLayer::ShellTrail, 0.45, 1.0, 1.0);
    trail.start_size = Vec2::new(0.22 * k, dist);
    trail.end_size = Vec2::new(0.6 * k, dist);
    // M58: the retail trail widens toward `U` = 1, the old smoke: lay that end at the
    // muzzle, the thin end at the round.
    trail.axis = Some(-dir);
    trail.age = -flight * 0.3;
    spawn_fx_sprite(commands, fx, from + line * 0.5, trail, seed);
}

/// BUG-172 / M68 BUG-257: speed (m/s) of an AT gun's drawn round: the same as the
/// glowing AP slug `main.rs` flies with it, so the two never drift apart.
pub(crate) const AT_GUN_ROUND_MPS: f32 = crate::at_gun::AT_ROUND_DRAWN_MPS;

/// BUG-172: sizes of an AT gun round of caliber scale `k` (76 mm = 1) over `dist` metres:
/// `(muzzle flash size, tracer width x length, trail start width, trail end width, flight
/// seconds)`. A crisp, slim fiery streak; the generic cannon round's 0.35 x 4.4 m tracer
/// sprite read as a stretched blob on a towed gun.
pub(crate) fn at_gun_round_sizes(k: f32, dist: f32) -> (f32, Vec2, f32, f32, f32) {
    let k = k.clamp(0.6, 1.4);
    let flight = crate::at_gun::at_round_flight_secs(dist);
    // M68 BUG-257: a crisper, slightly thicker steel-orange streak and a subtle trail.
    (0.95 * k, Vec2::new(0.15 * k, (1.9 * k).min(dist)), 0.08 * k, 0.34 * k, flight)
}

/// BUG-172: an AT gun round (ZiS-3, PaK 40, M1 57 mm, 6-pounder, 17-pounder): a tight
/// retail muzzle-flash sprite, a slim fiery tracer streak flying at
/// [`AT_GUN_ROUND_MPS`], and a thin shell trail left along the line of fire.
pub(crate) fn spawn_at_gun_round_fx(
    commands: &mut Commands,
    fx: &ExplosionFxAssets,
    from: Vec3,
    to: Vec3,
    k: f32,
    seed: f32,
) {
    let line = to - from;
    let dist = line.length();
    if dist < 0.5 {
        return;
    }
    let dir = line / dist;
    let (flash_m, tracer_size, trail_a, trail_b, flight) = at_gun_round_sizes(k, dist);
    let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::MuzzleFlash, 0.06, flash_m, flash_m * 0.9);
    flash.vel = dir * 1.5;
    spawn_fx_sprite(commands, fx, from + dir * 0.3, flash, seed);
    let mut tracer = ExplosionFxSprite::puff(ExplosionFxLayer::Tracer, flight, 1.0, 1.0);
    tracer.start_size = tracer_size;
    tracer.end_size = tracer_size;
    tracer.vel = dir * AT_GUN_ROUND_MPS;
    tracer.axis = Some(dir);
    spawn_fx_sprite(commands, fx, from + dir * tracer_size.y * 0.5, tracer, seed);
    let mut trail = ExplosionFxSprite::puff(ExplosionFxLayer::ShellTrail, 0.35, 1.0, 1.0);
    trail.start_size = Vec2::new(trail_a, dist);
    trail.end_size = Vec2::new(trail_b, dist);
    trail.axis = Some(-dir);
    trail.age = -flight * 0.3;
    spawn_fx_sprite(commands, fx, from + line * 0.5, trail, seed);
}

/// Emits a retail rocket smoke trail behind a flying rocket, back along its flight.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct RocketTrailEmitter {
    /// Metres flown since the last sprite.
    pub carry_m: f32,
    pub last: Option<Vec3>,
    /// Width of the smoke against an ordinary rocket's.
    wide: f32,
}

/// Metres between a rocket's trail sprites. M85: laid by distance, not by time, so a fast
/// rocket on a slow frame leaves the same unbroken ribbon (it left one sprite a frame).
pub(crate) const ROCKET_TRAIL_GAP_M: f32 = 1.7;
/// Most trail sprites one rocket leaves in a frame.
pub(crate) const ROCKET_TRAIL_PER_FRAME: usize = 6;

/// From a rocket's tail to the middle of its flame, against `flame_m`: the retail sheet burns
/// along `U`, hottest a tenth of the way in.
const ROCKET_FLAME_CENTRE: f32 = 0.47;

/// Hang a retail exhaust flame and a smoke-trail emitter on rocket `root`
/// (`local_scale` undoes the root's scale so the flame is `flame_m` across). The flame is
/// long and streams back from `tail_local`: on a card turning to the camera it swung round
/// the rocket like a clock hand. Two cards cross, so it shows from the side and from above.
pub(crate) fn attach_rocket_flame(
    commands: &mut Commands,
    fx: &ExplosionFxAssets,
    root: Entity,
    tail_local: Vec3,
    local_scale: Vec3,
    flame_m: f32,
) {
    let Some(mat) = fx.material(ExplosionFxLayer::RocketFlame, 1.0) else {
        return;
    };
    let back = tail_local.normalize_or(Vec3::Z);
    let inv = local_scale.max(Vec3::splat(1e-3)).recip();
    for roll in [0.0, FRAC_PI_2] {
        let turn = Quat::from_rotation_arc(Vec3::X, back) * Quat::from_rotation_x(roll);
        let across = |axis: Vec3| (turn * axis).abs().dot(inv) * flame_m;
        let card = commands
            .spawn((
                Mesh3d(fx.frame_mesh(ExplosionFxLayer::RocketFlame, 0)),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(tail_local + back * inv * (flame_m * ROCKET_FLAME_CENTRE))
                    .with_rotation(turn)
                    .with_scale(Vec3::new(across(Vec3::X), across(Vec3::Y), across(Vec3::Z))),
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        commands.entity(root).add_child(card);
    }
    commands.entity(root).insert(RocketTrailEmitter { carry_m: 0.0, last: None, wide: (flame_m / 1.9).max(1.0) });
}

/// Puff a smoke-trail sprite behind every flying rocket.
pub(crate) fn emit_rocket_trails(
    mut commands: Commands,
    fx: Option<Res<ExplosionFxAssets>>,
    mut vfx: ResMut<CombatVfxState>,
    mut rockets: Query<(&mut RocketTrailEmitter, &GlobalTransform, &Visibility)>,
) {
    let Some(fx) = fx.as_deref() else {
        return;
    };
    for (mut em, gtf, vis) in &mut rockets {
        let pos = gtf.translation();
        let last = em.last.replace(pos);
        if *vis == Visibility::Hidden || gtf.compute_transform().scale.length_squared() < 1.0e-6 {
            // Unseen: the next sprite starts where it comes back into view.
            (em.last, em.carry_m) = (None, 0.0);
            continue;
        }
        // The trail streams back along the flight; a jump (first frame, replay seek)
        // or a standstill is no flight path.
        let Some(from) = last.filter(|p| (1.0e-4..900.0).contains(&p.distance_squared(pos))) else {
            continue;
        };
        let tail = (from - pos).normalize();
        let laid = crate::ordnance_flight::trail_points(from, pos, ROCKET_TRAIL_GAP_M, &mut em.carry_m, ROCKET_TRAIL_PER_FRAME);
        for at in laid {
            // No two alike, and none quite on the line: even beads read as links of a chain.
            let fat = (0.7 + 0.7 * vfx.next_f32()) * em.wide;
            let mut puff =
                ExplosionFxSprite::puff(ExplosionFxLayer::RocketTrail, (0.9 + 0.7 * vfx.next_f32()) * fat.sqrt(), 0.75 * fat, 3.2 * fat);
            let turn = vfx.next_f32() * TAU;
            let side = tail.cross(Vec3::Y).normalize_or(Vec3::X);
            let off = side * turn.cos() + side.cross(tail) * turn.sin();
            puff.vel = tail * 0.8 + Vec3::Y * 0.35 + off * (0.5 * vfx.next_f32());
            puff.drag = 1.5;
            let seed = vfx.next_f32();
            spawn_fx_sprite(&mut commands, fx, at + tail * 0.5 + off * (0.25 * vfx.next_f32()), puff, seed);
        }
    }
}

/// Hang a thin retail shell-trail streak behind a flying artillery or mortar shell head
/// (`dir` is unused at spawn; the parent's `look_to` aims it).
pub(crate) fn attach_shell_trail(commands: &mut Commands, fx: &ExplosionFxAssets, head: Entity, len_m: f32) {
    let Some(mat) = fx.material(ExplosionFxLayer::ShellTrail, 0.85) else {
        return;
    };
    // The head looks down local -Z, so the trail runs out along +Z behind it.
    // The streak quad lays the trail's `U` up local `Y`, which this rotation turns to
    // +Z: the thin end (`U` = 0) at the head, the diffused end behind it.
    let streak = commands
        .spawn((
            Mesh3d(fx.frame_mesh(ExplosionFxLayer::ShellTrail, 0)),
            MeshMaterial3d(mat),
            Transform::from_translation(Vec3::Z * (len_m * 0.5 + 0.2))
                .with_rotation(Quat::from_rotation_x(FRAC_PI_2))
                .with_scale(Vec3::new(0.18, len_m, 1.0)),
            bevy::light::NotShadowCaster,
            bevy::light::NotShadowReceiver,
            ShellTrailStreak,
        ))
        .id();
    commands.entity(head).add_child(streak);
}

/// The thin retail trail behind a shell head.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ShellTrailStreak;

/// Hang a glowing tracer streak, `size` metres wide and long, behind a lobbed round so its
/// arc can be followed. Two cards cross, so it shows from the side and from above.
pub(crate) fn attach_round_glow(commands: &mut Commands, fx: &ExplosionFxAssets, head: Entity, size: Vec2) {
    let Some(mat) = fx.material(ExplosionFxLayer::Tracer, 1.0) else {
        return;
    };
    for roll in [0.0, FRAC_PI_2] {
        let card = commands
            .spawn((
                Mesh3d(fx.frame_mesh(ExplosionFxLayer::Tracer, 0)),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(Vec3::Z * size.y * 0.5)
                    .with_rotation(Quat::from_rotation_z(roll) * Quat::from_rotation_x(FRAC_PI_2))
                    .with_scale(size.extend(1.0)),
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                ShellTrailStreak,
            ))
            .id();
        commands.entity(head).add_child(card);
    }
}

// =======================================================================================
// BUG-097: camera shake
// =======================================================================================

/// Camera trauma from colossal and heavy blasts; offsets the camera for a moment.
#[derive(Resource, Debug, Default, Clone)]
pub(crate) struct CameraShake {
    pub trauma: f32,
    /// Blasts this frame: where and how hard.
    pub pending: Vec<(Vec3, f32)>,
    /// Offset added to the camera last `PostUpdate`.
    pub applied: Vec3,
}

/// Metres from the camera focus past which a blast shakes nothing.
pub(crate) const SHAKE_FALLOFF_M: f32 = 140.0;
/// Trauma lost per second.
pub(crate) const SHAKE_DECAY_PER_SEC: f32 = 1.4;
/// Largest camera offset (m) at full trauma.
pub(crate) const SHAKE_MAX_OFFSET_M: f32 = 1.1;

impl CameraShake {
    pub(crate) fn push(&mut self, at: Vec3, amount: f32) {
        if amount > 0.0 {
            self.pending.push((at, amount));
        }
    }

    /// Fold in the frame's blasts (felt less with distance from `focus`), then decay.
    pub(crate) fn update(&mut self, focus: Vec3, dt: f32) {
        for (at, amount) in self.pending.drain(..) {
            let d = Vec2::new(at.x - focus.x, at.z - focus.z).length();
            let falloff = (1.0 - d / SHAKE_FALLOFF_M).clamp(0.0, 1.0);
            self.trauma = (self.trauma + amount * falloff).min(1.0);
        }
        self.trauma = (self.trauma - SHAKE_DECAY_PER_SEC * dt).max(0.0);
    }
}

/// Camera offset at trauma `trauma` and time `t`: squared trauma, smooth noise.
pub(crate) fn camera_shake_offset(trauma: f32, t: f32) -> Vec3 {
    let m = trauma.clamp(0.0, 1.0).powi(2) * SHAKE_MAX_OFFSET_M;
    Vec3::new(
        (t * 37.0).sin() * 0.6 + (t * 59.0).sin() * 0.4,
        (t * 43.0 + 1.3).sin() * 0.5,
        (t * 31.0 + 2.1).sin() * 0.6 + (t * 67.0).cos() * 0.4,
    ) * m
}

/// `First`: take last frame's shake back off the camera before anything reads it.
pub(crate) fn undo_camera_shake(mut shake: ResMut<CameraShake>, mut cams: Query<&mut Transform, With<RtsCamera>>) {
    if shake.applied == Vec3::ZERO {
        return;
    }
    for mut tf in &mut cams {
        tf.translation -= shake.applied;
    }
    shake.applied = Vec3::ZERO;
}

/// `PostUpdate`: shake the camera by the current trauma.
pub(crate) fn apply_camera_shake(
    time: Res<Time>,
    mut shake: ResMut<CameraShake>,
    options: Option<Res<GameOptions>>,
    mut cams: Query<(&RtsCamera, &mut Transform)>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let share = options.map_or(1.0, |o| o.screen_shake.share());
    if share <= 0.0 {
        shake.pending.clear();
        shake.trauma = 0.0;
        return;
    }
    let Some((cam, mut tf)) = cams.iter_mut().next() else {
        shake.pending.clear();
        return;
    };
    shake.update(cam.focus, dt);
    if shake.trauma <= 0.0 {
        return;
    }
    let off = camera_shake_offset(shake.trauma, time.elapsed_secs()) * share;
    tf.translation += off;
    shake.applied = off;
}

// =======================================================================================
// BUG-096: directional air strikes
// =======================================================================================

/// Height (m) a strike plane arrives and leaves at when its retail entity is not known, and
/// how far (m) behind its corridor it opens fire.
const STRIKE_CRUISE_M: f32 = 45.0;
const STRIKE_STANDOFF_M: f32 = 55.0;
/// Slowest drawn ground speed (m/s).
const STRIKE_MIN_SPEED_MPS: f32 = 22.0;
/// Seconds a plane keeps flying after the sim retires its strike: out of sight.
pub(crate) const STRIKE_EXIT_SECS: f32 = 7.0;
/// Metres short of its last round that a plane still is when that round lands.
const STRIKE_BEHIND_M: f32 = 10.0;

/// What a strike aircraft fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StrikeOrdnanceKind {
    Guns,
    Rockets,
    Bombs,
}

/// The ordnance of a strike's weapon (`attrib/weapon` stem).
pub(crate) fn strike_ordnance_kind(weapon: &str) -> StrikeOrdnanceKind {
    let w = weapon.to_ascii_lowercase();
    // `il2_rockets_mp` is the Precision Bombing Strike's FAB-50 (M85).
    if w.contains("bomb") || w.contains("ptab") || w.contains("il2_rockets") {
        StrikeOrdnanceKind::Bombs
    } else if w.contains("rocket") {
        StrikeOrdnanceKind::Rockets
    } else {
        StrikeOrdnanceKind::Guns
    }
}

/// The retail model of one rocket or bomb a `kind` aircraft releases.
pub(crate) fn strike_ordnance_art(kind: AircraftKind, ord: StrikeOrdnanceKind) -> Option<UnitArtKind> {
    match ord {
        StrikeOrdnanceKind::Guns => None,
        StrikeOrdnanceKind::Rockets => Some(if kind == AircraftKind::Stuka {
            UnitArtKind::StukaRocketProjectile
        } else {
            UnitArtKind::P47RocketProjectile
        }),
        // The PTAB. M85: retail's `aircraft_bomb.rgm` is 44 triangles; every other bomb is
        // the lathed one ([`crate::rounds_in_flight::aircraft_bomb_mesh`]).
        StrikeOrdnanceKind::Bombs => (kind == AircraftKind::Il2).then_some(UnitArtKind::Il2AntiTankBombProjectile),
    }
}

/// Speed (m/s) of a drawn rocket of a plane.
pub(crate) const AIR_ROCKET_MPS: f32 = 140.0;

/// Seconds a drawn round flies from a plane `metres` off and `up` m over its impact. M85: it
/// was one figure for each kind, whatever the distance.
pub(crate) fn strike_ordnance_secs(ord: StrikeOrdnanceKind, metres: f32, up: f32) -> f32 {
    match ord {
        StrikeOrdnanceKind::Guns => (metres / CANNON_TRACER_MPS).clamp(0.08, 1.0),
        StrikeOrdnanceKind::Rockets => (metres / AIR_ROCKET_MPS).clamp(0.45, 1.7),
        StrikeOrdnanceKind::Bombs => (up.max(0.0) * 2.0 / 9.81).sqrt().clamp(0.9, 2.4),
    }
}

/// Seconds the rocket `g` of a strike or a patrol flies from its plane, which comes on behind
/// it. Asked when it is laid: its launch is heard then.
pub(crate) fn air_rocket_secs(world: &SimWorld, g: &poz2_sim::ActiveGrenade) -> f32 {
    let at = Vec2::new(g.target_x, g.target_z);
    let behind = if let Some(s) = world.active_directional_strikes().iter().find(|s| is_round_of_strike(s, g)) {
        let snap = StrikeSnapshot::of(s);
        let falls = (at - Vec2::new(snap.x, snap.z)).dot(snap.dir());
        Some((falls - snap.along(s.elapsed_secs + g.fuse_remaining), snap.ground_speed()))
    } else {
        // A run opens fire at the plane's reach.
        let (id, k) = plane_of_round(world, g).unwrap_or((0, 0));
        let l = world.m57.loiters.iter().find(|l| l.id == id);
        l.and_then(|l| aircraft_flight::patrol_flight(l, k)).map(|f| (f.reach - f.speed * g.fuse_total, f.speed))
    };
    let secs = behind.map_or(0.6, |(metres, mps)| aircraft_flight::secs_ahead_of_plane(metres.max(0.0), mps, AIR_ROCKET_MPS));
    strike_ordnance_secs(StrikeOrdnanceKind::Rockets, secs * AIR_ROCKET_MPS, 0.0)
}

/// The flight-relevant parts of a strike, kept after the sim retires it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StrikeSnapshot {
    pub id: u32,
    pub team: poz2_sim::TeamId,
    pub kind: AircraftKind,
    pub weapon: String,
    pub x: f32,
    pub z: f32,
    pub heading: f32,
    pub lead_in: f32,
    pub lead_out: f32,
    /// M85: how its retail aircraft flies.
    pub flight: Flight,
    pub first: f32,
    pub last: f32,
    pub half_width: f32,
}

/// The `attrib/weapon` stem of the strike `ability`, empty when it is none.
pub(crate) fn strike_weapon(ability: &str) -> &'static str {
    poz2_sim::commanders::directional_air_strikes::directional_air_strike(ability).map_or("", |spec| spec.weapon)
}

impl StrikeSnapshot {
    pub(crate) fn of(s: &ActiveDirectionalStrike) -> Self {
        let weapon = strike_weapon(&s.ability).to_string();
        let squad = poz2_sim::commanders::directional_air_strikes::directional_air_strike(&s.ability).map_or("", |spec| spec.aircraft_squad);
        let flight = aircraft_flight::flight_of(squad).copied().unwrap_or(Flight {
            speed: aircraft_flight::metres_a_second(s.speed),
            approach: STRIKE_CRUISE_M,
            dive: s.dive_height_m.clamp(8.0, STRIKE_CRUISE_M),
            exit: STRIKE_CRUISE_M,
            reach: s.lead_in_m + STRIKE_STANDOFF_M,
        });
        Self {
            id: s.id,
            team: s.team,
            kind: s.aircraft_kind,
            weapon,
            x: s.x,
            z: s.z,
            heading: s.heading_rad,
            lead_in: s.lead_in_m,
            lead_out: s.lead_out_m,
            flight,
            first: s.first_impact_secs,
            last: s.last_impact_secs.max(s.first_impact_secs),
            half_width: s.corridor_half_width_m,
        }
    }

    pub(crate) fn dir(&self) -> Vec2 {
        Vec2::new(self.heading.sin(), self.heading.cos())
    }

    pub(crate) fn ordnance(&self) -> StrikeOrdnanceKind {
        strike_ordnance_kind(&self.weapon)
    }

    /// Strike time (s) at which it opens fire: its first round lands at `first`.
    pub(crate) fn opens_secs(&self) -> f32 {
        let f = &self.flight;
        self.first - strike_ordnance_secs(self.ordnance(), f.reach - self.lead_in, f.dive)
    }

    /// Drawn ground speed: its aircraft's, or slower if it would be past its own rounds before
    /// the last of them lands (the P-47s fire for eight seconds).
    pub(crate) fn ground_speed(&self) -> f32 {
        let run = self.flight.reach + self.lead_out;
        let most = match self.ordnance() {
            StrikeOrdnanceKind::Bombs => run / (self.last - self.first).max(0.1),
            _ => (run - STRIKE_BEHIND_M) / (self.last - self.opens_secs()).max(0.1),
        };
        self.flight.speed.min(most).max(STRIKE_MIN_SPEED_MPS)
    }

    /// Strike time (s) at which the plane crosses the target.
    pub(crate) fn over_target_secs(&self) -> f32 {
        self.opens_secs() + self.flight.reach / self.ground_speed()
    }

    /// Metres along the heading from the target centre at strike time `t`.
    pub(crate) fn along(&self, t: f32) -> f32 {
        self.ground_speed() * (t - self.over_target_secs())
    }

    /// Height (m) over the ground at strike time `t`: in, down for the run, and away.
    pub(crate) fn height(&self, t: f32) -> f32 {
        self.flight.height(self.along(t), self.flight.exit + aircraft_flight::CRUISE_LIFT_M)
    }

    /// How far (rad) it leans at `t`: level on its run, then a wing down as it breaks away.
    fn lean(&self, t: f32) -> f32 {
        let u = ((t - self.over_target_secs()) / 5.0).clamp(0.0, 1.0);
        0.35 * (PI * u).sin().powi(2) * if self.id.is_multiple_of(2) { 1.0 } else { -1.0 }
    }

    /// Where it is over the ground at `t`.
    pub(crate) fn over(&self, t: f32) -> Vec2 {
        Vec2::new(self.x, self.z) + self.dir() * self.along(t)
    }
}

/// Whether `g` is one of the sim's stand-in rounds of strike `s` (an off-map style
/// shell 20 m up-heading of its impact, inside the corridor).
pub(crate) fn is_round_of_strike(s: &ActiveDirectionalStrike, g: &poz2_sim::ActiveGrenade) -> bool {
    if !g.source_mortar || g.source_squad.is_some() || g.owner_team != s.team {
        return false;
    }
    let (dx, dz) = (g.target_x - g.start_x, g.target_z - g.start_z);
    let len = dx.hypot(dz);
    if !(19.0..=21.0).contains(&len) {
        return false;
    }
    let (hx, hz) = (s.heading_rad.sin(), s.heading_rad.cos());
    (dx * hx + dz * hz) / len > 0.98 && s.corridor_contains(g.target_x, g.target_z)
}

/// M85: whether `g` is one of the rounds the planes circling for `l` lay along a pass. The
/// sim gives each the stand-in shell of a strike (20 m up-heading of its impact, no squad)
/// under the card's name.
pub(crate) fn is_round_of_patrol(l: &poz2_sim::commanders::loiter_strikes::LoiterStrike, g: &poz2_sim::ActiveGrenade) -> bool {
    g.source_player == l.owner
        && g.source_mortar
        && g.source_squad.is_none()
        && g.owner_team == l.team
        && g.source_name == l.name
        && (19.0..=21.0).contains(&(g.target_x - g.start_x).hypot(g.target_z - g.start_z))
}

/// M85: what a circling plane fired, by the blast the sim gave it: a 500 lb bomb, a rocket,
/// or a gun's round (retail's plans carry all three under one card).
pub(crate) fn patrol_ordnance(radius_m: f32, damage: f32) -> StrikeOrdnanceKind {
    if damage >= 250.0 {
        StrikeOrdnanceKind::Bombs
    } else if radius_m >= 5.5 && damage >= 60.0 {
        StrikeOrdnanceKind::Rockets
    } else {
        StrikeOrdnanceKind::Guns
    }
}

/// The retail weapon behind a patrol's round: the gun of the plan's sortie whose rounds do
/// that damage over that radius (the sim lays a long burst as 32 heavier rounds).
pub(crate) fn patrol_gun(l: &poz2_sim::commanders::loiter_strikes::LoiterStrike, g: &poz2_sim::ActiveGrenade) -> Option<&'static str> {
    let poz2_sim::GrenadePayload::Shell { radius_dm, damage } = g.payload else { return None };
    let plan = poz2_sim::commanders::commander_cards::air_plan(&l.ability)?;
    plan.sorties
        .iter()
        .map(|s| &s.gun)
        .find(|gun| {
            let fired = u32::from(gun.guns) * u32::from(gun.rounds);
            let laid = fired.clamp(1, poz2_sim::commanders::directional_air_strikes::MAX_STRIKE_IMPACTS);
            let each = gun.damage * fired as f32 / laid as f32;
            (gun.aoe.max(1.25) * 10.0 - f32::from(radius_dm)).abs() <= 0.6 && (each - f32::from(damage)).abs() <= 0.6
        })
        .map(|gun| gun.weapon)
}

/// [`patrol_ordnance`] of a round in the air.
pub(crate) fn patrol_ordnance_of(g: &poz2_sim::ActiveGrenade) -> StrikeOrdnanceKind {
    match g.payload {
        poz2_sim::GrenadePayload::Shell { radius_dm, damage } => {
            patrol_ordnance(f32::from(radius_dm) * 0.1, f32::from(damage))
        }
        _ => StrikeOrdnanceKind::Guns,
    }
}

/// Whether `g` is a directional strike's round, drawn by [`sync_directional_strikes`].
/// BUG-140: a loitering P-47's rocket is drawn by [`sync_loiter_strikes`] too, and M85: so is
/// everything the planes of the retail air plans fire and drop.
pub(crate) fn is_air_strike_round(world: &SimWorld, g: &poz2_sim::ActiveGrenade) -> bool {
    world.is_loiter_rocket(g.id)
        || world.active_directional_strikes().iter().any(|s| is_round_of_strike(s, g))
        || world.m57.loiters.iter().any(|l| is_round_of_patrol(l, g))
}

/// A strike aircraft in flight.
#[derive(Component, Debug, Clone)]
pub(crate) struct StrikeAircraftVisual {
    pub snap: StrikeSnapshot,
    /// Strike time (s) drawn last frame.
    pub t: f32,
    /// Its height and lean, over the lie of the land and the roofs.
    pub trim: Trim,
    /// Seconds since the sim retired the strike.
    pub gone_secs: f32,
    /// Wing-gun offset (m) either side of the fuselage, and the nose (m ahead).
    pub wing_x: f32,
    pub nose_z: f32,
    pub fired: HashSet<u32>,
    pub muzzle_flip: bool,
}

/// A propeller disc spinning on a strike plane's nose.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct AircraftPropellerSpin {
    pub rad_per_sec: f32,
}

/// A rocket, bomb or tracer released by a strike plane, flying to its impact.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct StrikeOrdnanceFlight {
    pub from: Vec3,
    pub to: Vec3,
    pub age: f32,
    pub flight: f32,
    pub kind: StrikeOrdnanceKind,
}

/// Where a strike round is drawn at fraction `u` of its flight: rockets on a straight
/// line, bombs falling on a ballistic curve.
pub(crate) fn strike_ordnance_pos(o: &StrikeOrdnanceFlight, u: f32) -> Vec3 {
    let u = u.clamp(0.0, 1.0);
    match o.kind {
        StrikeOrdnanceKind::Bombs => {
            let flat = o.from.lerp(o.to, u);
            // Falls slowly at first then fast (keeps its forward speed).
            let y = o.from.y + (o.to.y - o.from.y) * u * u;
            Vec3::new(flat.x, y, flat.z)
        }
        _ => o.from.lerp(o.to, u),
    }
}

/// Where a round leaves the plane: the wing (or bay) at `plane`, never past the impact
/// (a plane already over its aim point fires from 25 m behind it, not backwards).
pub(crate) fn strike_launch_point(plane: Vec3, impact: Vec3, dir: Vec2, ord: StrikeOrdnanceKind) -> Vec3 {
    let ahead = (Vec2::new(impact.x, impact.z) - Vec2::new(plane.x, plane.z)).dot(dir);
    let min_ahead = match ord {
        StrikeOrdnanceKind::Bombs => 0.0,
        _ => 8.0,
    };
    if ahead >= min_ahead {
        return plane;
    }
    let back = match ord {
        StrikeOrdnanceKind::Bombs => 6.0,
        _ => 25.0,
    };
    let p = Vec2::new(impact.x, impact.z) - dir * back;
    Vec3::new(p.x, plane.y, p.y)
}

/// Turn a round's root down its path. The bodies face +Z, `look_to` aims -Z.
fn aim_ordnance(tf: &mut Transform, dir: Vec3) {
    if dir.length_squared() > 1.0e-8 {
        tf.look_to(dir, Vec3::Y);
        tf.rotate_local_y(PI);
    }
}

/// A rocket or bomb leaving a wing or a bay.
struct Release {
    from: Vec3,
    impact: Vec3,
    /// Seconds to the ground.
    fly: f32,
    ord: StrikeOrdnanceKind,
    plane: AircraftKind,
    /// Drawn size of a bomb against [`crate::rounds_in_flight::DRAWN_BOMB_LEN_M`].
    bomb_scale: f32,
    /// One of a cluster (a PTAB, a fragmentation bomb).
    bomblet: bool,
    seed: f32,
}

/// Draw one rocket or bomb on its way down: the retail rocket with its flame, smoke and
/// launch flash, the IL-2's retail PTAB, or the lathed bomb.
fn release_ordnance(
    commands: &mut Commands,
    shared: &SharedAssets,
    unit_lib: Option<&UnitRenderLibrary>,
    fx: Option<&ExplosionFxAssets>,
    r: Release,
) {
    let flight = StrikeOrdnanceFlight { from: r.from, to: r.impact, age: 0.0, flight: r.fly.max(0.05), kind: r.ord };
    let mut tf = Transform::from_translation(r.from);
    aim_ordnance(&mut tf, strike_ordnance_pos(&flight, 0.02) - r.from);
    let root = commands.spawn((tf, Visibility::Visible, flight, MapScopedEntity)).id();
    let rocket = r.ord == StrikeOrdnanceKind::Rockets;
    let parts = strike_ordnance_art(r.plane, r.ord)
        .filter(|_| rocket || r.bomblet)
        .and_then(|a| unit_lib.and_then(|l| l.parts.get(&a)));
    let body = if let Some(parts) = parts {
        let scale = if rocket { LOITER_ROCKET_SCALE } else { ordnance_models::ORDNANCE_DRAWN_SCALE };
        let body = commands.spawn((Transform::from_scale(Vec3::splat(scale)), Visibility::Inherited)).id();
        spawn_art_parts(commands, body, parts, Vec3::ZERO);
        body
    } else if rocket {
        commands
            .spawn((
                Mesh3d(shared.unit_box_mesh.clone()),
                MeshMaterial3d(shared.mat_tank_wreck.clone()),
                Transform::from_scale(Vec3::new(0.2, 0.2, 1.0) * LOITER_ROCKET_SCALE),
            ))
            .id()
    } else {
        // The lathed bomb's nose is on -Z.
        commands
            .spawn((
                Mesh3d(shared.munition_bomb_mesh.clone()),
                MeshMaterial3d(shared.mat_artillery_shell.clone()),
                Transform::from_rotation(Quat::from_rotation_y(PI)).with_scale(Vec3::splat(r.bomb_scale)),
            ))
            .id()
    };
    commands.entity(root).add_child(body);
    if rocket
        && let Some(fx) = fx
    {
        // Models face +Z after the flight's flip, so the tail is local -Z.
        attach_rocket_flame(commands, fx, root, Vec3::NEG_Z * 0.95 * LOITER_ROCKET_SCALE, Vec3::ONE, 1.4);
        let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::RocketFlame, 0.14, 2.4, 1.5);
        flash.vel = (r.impact - r.from).normalize_or_zero() * 10.0;
        spawn_fx_sprite(commands, fx, r.from, flash, r.seed);
    }
}

/// How big a falling bomb is drawn, by what it is, and whether it is one of a cluster.
fn bomb_look(world: &SimWorld, g: &poz2_sim::ActiveGrenade) -> (f32, bool) {
    crate::ordnance_flight::RoundPlan::in_world(world, g)
        .map_or((0.75, false), |p| (p.body_scale(), p.munition == crate::munitions::Munition::Bomblet))
}

#[allow(clippy::too_many_arguments)]
fn spawn_strike_plane(
    commands: &mut Commands,
    shared: &SharedAssets,
    unit_lib: Option<&UnitRenderLibrary>,
    fx: Option<&ExplosionFxAssets>,
    snap: StrikeSnapshot,
    t: f32,
    trim: Trim,
) {
    let (at, rot) = (snap.over(t), trim.rotation(snap.heading, snap.ground_speed()));
    let on_map = crate::minimap::PlaneOnMap { team: snap.team };
    let root = commands
        .spawn((Transform::from_xyz(at.x, trim.y, at.y).with_rotation(rot), Visibility::Visible, on_map, MapScopedEntity))
        .id();
    let (wing_x, nose_z) = spawn_plane_body(commands, shared, unit_lib, fx, snap.kind, root);
    commands.entity(root).insert(StrikeAircraftVisual {
        snap,
        t,
        trim,
        gone_secs: 0.0,
        wing_x,
        nose_z,
        fired: HashSet::new(),
        muzzle_flip: false,
    });
}

/// The retail body and spinning propeller of a `kind` aircraft under `root` (model +Z on
/// the nose); returns the wing-gun offset and nose distance (m).
pub(crate) fn spawn_plane_body(
    commands: &mut Commands,
    shared: &SharedAssets,
    unit_lib: Option<&UnitRenderLibrary>,
    fx: Option<&ExplosionFxAssets>,
    kind: AircraftKind,
    root: Entity,
) -> (f32, f32) {
    let art = RetailAircraftArt::for_kind(kind);
    let mut wing_x = 4.5;
    let mut nose_z = 4.5;
    if art.visible {
        if let Some(parts) = unit_lib.and_then(|l| l.parts.get(&art.art)) {
            let bounds = unit_lib.and_then(|l| l.bounds.get(&art.art).copied());
            let (body_rot, offset) = c47_model_fit(bounds);
            if let Some((mn, mx)) = bounds {
                wing_x = ((mx.x - mn.x) * 0.5 * 0.45).max(1.0);
                nose_z = ((mx.z - mn.z) * 0.5).max(1.0);
            }
            let body = commands.spawn((Transform::from_rotation(body_rot), Visibility::Inherited)).id();
            spawn_art_parts(commands, body, parts, offset);
            commands.entity(root).add_child(body);
        } else {
            for scale in [Vec3::new(1.2, 1.0, 10.0), Vec3::new(13.0, 0.3, 2.0)] {
                let part = commands
                    .spawn((
                        Mesh3d(shared.unit_box_mesh.clone()),
                        MeshMaterial3d(shared.mat_tank_wreck.clone()),
                        Transform::from_scale(scale),
                    ))
                    .id();
                commands.entity(root).add_child(part);
            }
        }
        // The spinning propeller on the nose.
        let prop = commands
            .spawn((
                Transform::from_xyz(0.0, 0.0, nose_z + 0.15),
                Visibility::Inherited,
                AircraftPropellerSpin { rad_per_sec: 70.0 },
            ))
            .id();
        if let Some(parts) = unit_lib.and_then(|l| l.parts.get(&UnitArtKind::AircraftPropeller)) {
            spawn_art_parts(commands, prop, parts, Vec3::ZERO);
        } else if let Some(fx) = fx
            && let Some(mat) = fx.material(ExplosionFxLayer::ShellTrail, 0.5)
        {
            // No archive: a faint blurred disc.
            let disc = commands
                .spawn((Mesh3d(fx.quad.clone()), MeshMaterial3d(mat), Transform::from_scale(Vec3::new(3.0, 3.0, 1.0))))
                .id();
            commands.entity(prop).add_child(disc);
        }
        commands.entity(root).add_child(prop);
    }
    (wing_x, nose_z)
}

/// The height a strike plane is told to keep at `t`, a moment ahead.
fn strike_told_height(world: &SimWorld, sky: Option<&Skyline>, s: &StrikeSnapshot, t: f32) -> f32 {
    let height = s.height(t + aircraft_flight::ANSWER_SECS);
    aircraft_flight::told_height(world, sky, s.over(t), s.dir() * s.ground_speed(), height)
}

/// Fly each directional strike's aircraft along its corridor and draw its guns, rockets
/// and bombs landing on the sim's impact points.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_directional_strikes(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    fx: Option<Res<ExplosionFxAssets>>,
    mut pool: Option<ResMut<MuzzleLightPool>>,
    mut vfx: ResMut<CombatVfxState>,
    interp: Option<Res<SimPoseInterpolation>>,
    sky: Option<Res<Skyline>>,
    mut planes: Query<(Entity, &mut StrikeAircraftVisual, &mut Transform), Without<StrikeOrdnanceFlight>>,
    mut props: Query<(&AircraftPropellerSpin, &mut Transform), (Without<StrikeAircraftVisual>, Without<StrikeOrdnanceFlight>)>,
    mut rounds: Query<
        (Entity, &mut StrikeOrdnanceFlight, &mut Transform),
        (Without<StrikeAircraftVisual>, Without<AircraftPropellerSpin>),
    >,
) {
    let world = &sim.world;
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.1) };
    // M85: the lead every round flies by. A network client keeps no accumulator, so its
    // planes flew in 8 Hz steps.
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);

    for (spin, mut tf) in &mut props {
        tf.rotate_local_z(spin.rad_per_sec * dt);
    }
    for (ent, mut o, mut tf) in &mut rounds {
        o.age += dt;
        let u = o.age / o.flight.max(0.01);
        if u >= 1.0 {
            commands.entity(ent).despawn();
            continue;
        }
        let p = strike_ordnance_pos(&o, u);
        let ahead = strike_ordnance_pos(&o, (u + 0.02).min(1.0));
        tf.translation = p;
        aim_ordnance(&mut tf, ahead - p);
    }

    if world.active_directional_strikes().is_empty() && planes.is_empty() {
        return;
    }
    let mut shown: HashSet<u32> = HashSet::new();
    for (ent, mut v, mut tf) in &mut planes {
        let live = world.active_directional_strikes().iter().find(|s| s.id == v.snap.id);
        let was = v.t;
        match live {
            Some(s) => {
                v.t = s.elapsed_secs + lead;
                v.gone_secs = 0.0;
            }
            None => {
                v.t += dt;
                v.gone_secs += dt;
                if v.gone_secs > STRIKE_EXIT_SECS {
                    commands.entity(ent).despawn();
                    continue;
                }
            }
        }
        shown.insert(v.snap.id);
        let (t, at) = (v.t, v.snap.over(v.t));
        let (y, lean) = (strike_told_height(world, sky.as_deref(), &v.snap, t), v.snap.lean(t));
        v.trim.follow(y, lean, t - was);
        let pos = Vec3::new(at.x, v.trim.y, at.y);
        let rot = v.trim.rotation(v.snap.heading, v.snap.ground_speed());
        (tf.translation, tf.rotation) = (pos, rot);

        // Release this frame's rounds.
        let Some(s) = live else {
            continue;
        };
        let (ord, dir) = (v.snap.ordnance(), v.snap.dir());
        let is_due = |g: &poz2_sim::ActiveGrenade| {
            let metres = Vec2::new(g.target_x - pos.x, g.target_z - pos.z).length().hypot(pos.y - world.surface_at(g.target_x, g.target_z));
            let up = pos.y - world.surface_at(g.target_x, g.target_z);
            ordnance_models::lead_fuse(g, lead) <= strike_ordnance_secs(ord, metres, up)
        };
        let due: Vec<(u32, Vec3, f32, (f32, bool))> = world
            .grenades
            .iter()
            .filter(|g| !v.fired.contains(&g.id) && is_round_of_strike(s, g) && is_due(g))
            .map(|g| {
                let impact = Vec3::new(g.target_x, world.surface_at(g.target_x, g.target_z), g.target_z);
                let look = if ord == StrikeOrdnanceKind::Bombs { bomb_look(world, g) } else { (1.0, false) };
                (g.id, impact, ordnance_models::lead_fuse(g, lead), look)
            })
            .collect();
        for (id, impact, fuse, (bomb_scale, bomblet)) in due {
            v.fired.insert(id);
            v.muzzle_flip = !v.muzzle_flip;
            let side = if v.muzzle_flip { 1.0 } else { -1.0 };
            let wing = pos + rot * Vec3::new(side * v.wing_x, -0.3, v.nose_z * 0.3);
            let from = strike_launch_point(wing, impact, dir, ord);
            match ord {
                StrikeOrdnanceKind::Guns => {
                    if let Some(fx) = fx.as_deref() {
                        spawn_cannon_round_fx(&mut commands, fx, from, impact, Some(OrdnanceClass::CannonShell), vfx.next_f32());
                        // The other wing fires with it.
                        let other = pos + rot * Vec3::new(-side * v.wing_x, -0.3, v.nose_z * 0.3);
                        let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::MuzzleFlash, 0.07, 1.3, 1.4);
                        flash.vel = rot * Vec3::Z * 30.0;
                        let seed = vfx.next_f32();
                        spawn_fx_sprite(&mut commands, fx, other, flash, seed);
                    }
                    if let Some(pool) = pool.as_deref_mut() {
                        pool.flash(wing, 250_000.0, 9.0, 0.06);
                    }
                }
                StrikeOrdnanceKind::Rockets | StrikeOrdnanceKind::Bombs => {
                    let seed = vfx.next_f32();
                    let release = Release { from, impact, fly: fuse, ord, plane: v.snap.kind, bomb_scale, bomblet, seed };
                    release_ordnance(&mut commands, &shared, unit_lib.as_deref(), fx.as_deref(), release);
                }
            }
        }
    }
    for s in world.active_directional_strikes() {
        if shown.contains(&s.id) {
            continue;
        }
        let snap = StrikeSnapshot::of(s);
        let t = s.elapsed_secs + lead;
        let trim = Trim::at(strike_told_height(world, sky.as_deref(), &snap, t), snap.lean(t));
        spawn_strike_plane(&mut commands, &shared, unit_lib.as_deref(), fx.as_deref(), snap, t, trim);
    }
}


// =======================================================================================
// BUG-140: the P-47 loiter strike
// =======================================================================================

/// Height (m) a stick falls in from: its bombers are not drawn (nor are retail's seen from
/// the RTS camera, 80 m up).
pub(crate) const LOITER_ALT_M: f32 = 32.0;
/// Drawn size of a loiter rocket against the retail model (0.38 x 1.89 m reads as a speck
/// from the RTS camera).
pub(crate) const LOITER_ROCKET_SCALE: f32 = 1.8;
/// A plane's guns are drawn firing no farther off its nose than this (cosine of 40 degrees).
const GUN_CONE: f32 = 0.766;

/// One plane of a loitering strike.
#[derive(Component, Debug, Clone)]
pub(crate) struct LoiterPlaneVisual {
    pub strike_id: u32,
    /// Its place among the planes of the strike. M85: it was counted among those on station, so
    /// the last one jumped to the first one's place when that left.
    pub index: usize,
    /// M85: who flies it.
    pub pilot: Pilot,
    /// Strike second it was drawn at.
    t: f32,
    wing_x: f32,
    nose_z: f32,
}

/// The aircraft of plane `k` of patrol `l`. M85: every plane was drawn as the first one's.
pub(crate) fn patrol_aircraft(l: &poz2_sim::commanders::loiter_strikes::LoiterStrike, k: usize) -> AircraftKind {
    match poz2_sim::commanders::commander_cards::air_plan(&l.ability) {
        Some(plan) => plan.sorties.get(k).map_or(AircraftKind::P47, |s| s.aircraft),
        None => poz2_sim::commanders::loiter_strikes::loiter_strike(&l.ability).map_or(AircraftKind::P47, |s| s.aircraft),
    }
}

/// BUG-140: radius (m) of the sweeping inner ring at time `t`: it runs out from the centre
/// to the edge every 2.5 s, so the 50 m circle reads as an active target zone.
pub(crate) fn loiter_sweep_radius(radius: f32, t: f32) -> f32 {
    radius * (t / 2.5).fract()
}

/// BUG-140: each active loiter strike (`SimWorld::active_loiter_strikes`) draws its 50 m
/// circle as a big pulsing dashed ring for its own side, flies its retail P-47s (spinning
/// propellers, banked into the turn) and fires each loiter rocket
/// (`SimWorld::is_loiter_rocket`) from the wing of the plane that laid it as the retail
/// `aef_p47_rocket.rgm` with its exhaust flame and smoke trail.
///
/// M85: the guns, rockets and bombs of the retail air plans (the Typhoons' Strafing Support,
/// the Stukas' Close Air Support, Strategic Bombing, ...) leave the plane whose pass they are.
/// They were drawn as shells falling from off the map. And the planes fly in, attack in a
/// dive, come round and leave ([`Pilot`]); they appeared on their circle out of the empty air
/// and fired out of it sideways.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_loiter_strikes(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    fx: Option<Res<ExplosionFxAssets>>,
    mut vfx: ResMut<CombatVfxState>,
    mut ink: ResMut<ReticleCanvas>,
    interp: Option<Res<SimPoseInterpolation>>,
    sky: Option<Res<Skyline>>,
    mut pool: Option<ResMut<MuzzleLightPool>>,
    (mut fired, mut passes): (Local<HashSet<u32>>, Local<HashMap<u32, (u32, usize)>>),
    mut planes: Query<(Entity, &mut LoiterPlaneVisual, &mut Transform)>,
) {
    let world = &sim.world;
    let patrols = &world.m57.loiters;
    if patrols.is_empty() && planes.is_empty() {
        fired.clear();
        passes.clear();
        return;
    }
    let t = time.elapsed_secs();
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.1) };
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);
    let viewer = pov_team(sim.fog_pov);

    // The circle, for the side that called it in (and observers).
    for s in &world.active_loiter_strikes() {
        if viewer.is_some_and(|team| team != s.team) {
            continue;
        }
        let [r, g, b] = player_color_rgb8(s.owner, s.team, sim.local_player_id, viewer.unwrap_or(s.team));
        let pulse = 0.55 + 0.35 * (t * 3.0).sin().abs();
        let col = Color::srgb_u8(r, g, b).to_linear();
        // Its edge alone, in dashes: anything inside it lay over the fight (#130).
        let ground = |x: f32, z: f32| world.surface_at(x, z);
        let edge = Border::Ring { at: Vec2::new(s.center_x, s.center_z), radius: s.radius };
        ink.dashed(&ground, &edge, [col.red, col.green, col.blue], pulse);
    }

    // Whose pass each round is, and where the rounds of this pass fall.
    fired.retain(|id| world.grenades.iter().any(|g| g.id == *id));
    passes.retain(|id, _| world.grenades.iter().any(|g| g.id == *id));
    let mut fell: HashMap<(u32, usize), Vec<Vec2>> = HashMap::new();
    for g in &world.grenades {
        if !passes.contains_key(&g.id)
            && let Some(whose) = plane_of_round(world, g)
        {
            passes.insert(g.id, whose);
            fell.entry(whose).or_default().push(Vec2::new(g.target_x, g.target_z));
        }
    }

    // What the pilots are up to, and how they keep clear of each other.
    let sky = sky.as_deref();
    let mut have: HashSet<(u32, usize)> = HashSet::new();
    let mut wings: Vec<Wing> = Vec::new();
    let mut ahead: Vec<((u32, usize), (Vec2, f32))> = Vec::new();
    for (ent, mut v, _) in &mut planes {
        let me = (v.strike_id, v.index);
        have.insert(me);
        let live = patrols.iter().find(|l| l.id == v.strike_id);
        let t = live.map_or(v.t + dt, |l| l.elapsed_secs + lead);
        let done = live.and_then(|l| l.planes.get(v.index)).is_none_or(|p| t >= p.leave_secs);
        if (done && v.pilot.is_gone(t)) || v.pilot.is_ahead_of(t) {
            commands.entity(ent).despawn();
            continue;
        }
        v.t = t;
        match live.and_then(|l| Orders::of(world, l, v.index)) {
            Some(orders) => {
                let spot = fell.get(&me).map(|f| f.iter().sum::<Vec2>() / f.len() as f32);
                v.pilot.think(&orders, t, spot);
            }
            None => v.pilot.finish(t),
        }
        ahead.push((me, v.pilot.ahead(t)));
    }
    ahead.sort_by_key(|(whose, _)| *whose);
    let heights = aircraft_flight::clear_of_each_other(&ahead.iter().map(|a| a.1).collect::<Vec<_>>());

    // Fly the planes.
    for (_, mut v, mut tf) in &mut planes {
        let me = (v.strike_id, v.index);
        let Some(k) = ahead.iter().position(|(whose, _)| *whose == me) else { continue };
        let t = v.t;
        let (pos, rot) = v.pilot.fly(world, sky, t, heights[k]);
        (tf.translation, tf.rotation) = (pos, rot);
        wings.extend(Wing::both(me, pos, rot, v.wing_x, v.nose_z));
    }
    for l in patrols {
        for k in 0..l.planes.len() {
            let (me, kind) = ((l.id, k), patrol_aircraft(l, k));
            if have.contains(&me) || !RetailAircraftArt::for_kind(kind).visible {
                continue;
            }
            let t = l.elapsed_secs + lead;
            let Some(flight) = aircraft_flight::patrol_flight(l, k) else { continue };
            let Some(mut pilot) = Orders::of(world, l, k).and_then(|o| Pilot::new(&o, flight, t)) else { continue };
            let height = pilot.ahead(t).1;
            let (pos, rot) = pilot.fly(world, sky, t, height);
            let root = commands
                .spawn((Transform::from_translation(pos).with_rotation(rot), Visibility::Visible, MapScopedEntity))
                .id();
            let (wing_x, nose_z) = spawn_plane_body(&mut commands, &shared, unit_lib.as_deref(), fx.as_deref(), kind, root);
            commands.entity(root).insert((
                LoiterPlaneVisual { strike_id: l.id, index: k, pilot, t, wing_x, nose_z },
                crate::minimap::PlaneOnMap { team: l.team },
            ));
            wings.extend(Wing::both(me, pos, rot, wing_x, nose_z));
        }
    }

    // Fire the rounds that are due.
    for g in &world.grenades {
        let Some(&whose) = passes.get(&g.id) else { continue };
        if fired.contains(&g.id) {
            continue;
        }
        let ord = if world.is_loiter_rocket(g.id) { StrikeOrdnanceKind::Rockets } else { patrol_ordnance_of(g) };
        let fuse = ordnance_models::lead_fuse(g, lead);
        let impact = Vec3::new(g.target_x, world.surface_at(g.target_x, g.target_z), g.target_z);
        let dir = Vec2::new(g.target_x - g.start_x, g.target_z - g.start_z).normalize_or(Vec2::Y);
        // The two wings fire in turn.
        let own = |n: usize| wings.iter().filter(|w| w.whose == whose).nth(n % 2);
        let wing = own(g.id as usize).filter(|_| ord != StrikeOrdnanceKind::Bombs);
        let from = wing.map_or_else(|| impact + Vec3::new(-dir.x * 9.0, LOITER_ALT_M, -dir.y * 9.0), |w| w.at);
        if fuse > strike_ordnance_secs(ord, from.distance(impact), from.y - impact.y) {
            continue;
        }
        fired.insert(g.id);
        let seed = vfx.next_f32();
        match ord {
            StrikeOrdnanceKind::Guns => {
                // The sim's next burst may come before the plane is round again: its rounds
                // strike the ground, but no gun is seen firing out of the side of a plane.
                let Some(wing) = wing.filter(|w| w.nose.dot((impact - w.at).normalize_or_zero()) > GUN_CONE) else { continue };
                if let Some(fx) = fx.as_deref() {
                    spawn_cannon_round_fx(&mut commands, fx, from, impact, Some(OrdnanceClass::CannonShell), seed);
                    if let Some(other) = own(g.id as usize + 1) {
                        let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::MuzzleFlash, 0.07, 1.3, 1.4);
                        flash.vel = wing.nose * 30.0;
                        spawn_fx_sprite(&mut commands, fx, other.at, flash, seed);
                    }
                }
                if let Some(pool) = pool.as_deref_mut() {
                    pool.flash(from, 250_000.0, 9.0, 0.06);
                }
            }
            StrikeOrdnanceKind::Rockets | StrikeOrdnanceKind::Bombs => {
                let (bomb_scale, bomblet) = bomb_look(world, g);
                let plane = patrols.iter().find(|l| l.id == whose.0).map_or(AircraftKind::P47, |l| patrol_aircraft(l, whose.1));
                let release = Release { from, impact, fly: fuse, ord, plane, bomb_scale, bomblet, seed };
                release_ordnance(&mut commands, &shared, unit_lib.as_deref(), fx.as_deref(), release);
            }
        }
    }
}

/// A wing of a patrol's plane, and whose it is.
struct Wing {
    whose: (u32, usize),
    at: Vec3,
    /// The way its guns point.
    nose: Vec3,
}

impl Wing {
    fn both(whose: (u32, usize), pos: Vec3, rot: Quat, wing_x: f32, nose_z: f32) -> [Self; 2] {
        [-wing_x, wing_x].map(|x| Self { whose, at: pos + rot * Vec3::new(x, -0.4, nose_z * 0.3), nose: rot * Vec3::Z })
    }
}

/// The patrol and the plane of it that laid `g`: the one from whose place on the circle the
/// line of fire starts, and whose gun it is. Asked when the round is first seen.
fn plane_of_round(world: &SimWorld, g: &poz2_sim::ActiveGrenade) -> Option<(u32, usize)> {
    let rocket = world.is_loiter_rocket(g.id);
    let (start, at) = (Vec2::new(g.start_x, g.start_z), Vec2::new(g.target_x, g.target_z));
    let dir = (at - start).normalize_or(Vec2::Y);
    let aged = g.fuse_total - g.fuse_remaining;
    let theirs = |l: &&poz2_sim::commanders::loiter_strikes::LoiterStrike| {
        if rocket {
            poz2_sim::commanders::loiter_strikes::loiter_strike(&l.ability).is_some() && l.owner == g.source_player && l.name == g.source_name
        } else {
            is_round_of_patrol(l, g)
        }
    };
    let mut best: Option<(f32, (u32, usize))> = None;
    for l in world.m57.loiters.iter().filter(theirs) {
        let gun = patrol_gun(l, g);
        for k in 0..l.planes.len() {
            let Some(from) = aircraft_flight::station(l, k, aged) else { continue };
            let mut off = if rocket { from.distance(start) } else { (at - from).perp_dot(dir).abs() };
            // Two planes may fly the same line from both ends of it.
            if !rocket && (at - from).dot(dir) < 0.0 {
                off += 200.0;
            }
            let own = poz2_sim::commanders::commander_cards::air_plan(&l.ability).and_then(|p| p.sorties.get(k)).map(|s| s.gun.weapon);
            if gun.is_some() && own != gun {
                off += 100.0;
            }
            if best.is_none_or(|b| off < b.0) {
                best = Some((off, (l.id, k)));
            }
        }
    }
    best.map(|b| b.1)
}

// =======================================================================================
// BUG-139: tank destruction
// =======================================================================================

/// Seconds the oily smoke column of a destroyed tank keeps rising after the blast.
pub(crate) const TANK_COOKOFF_SMOKE_SECS: f32 = 5.0;
/// Seconds after the first blast that the ammunition cooks off (the turret goes up).
pub(crate) const TANK_COOKOFF_AMMO_DELAY_SECS: f32 = 0.45;
/// Seconds the orange fire light inside the hull takes to die down.
pub(crate) const TANK_FIRE_LIGHT_SECS: f32 = 6.0;

/// BUG-139: the layered destruction of a tank, built from the retail `fx/textures` sprites:
/// a white flash, the internal fireball, a second ammunition fireball as the turret lifts,
/// a flat ground shockwave ring, a shower of embers and sparks, dirt kicked out round the
/// hull, and an oily black smoke column fed for [`TANK_COOKOFF_SMOKE_SECS`]. Armour plates
/// fly as `debris`. `heavy` (heavy tanks and tank destroyers) burns bigger.
pub(crate) fn tank_cookoff_recipe(heavy: bool) -> ExplosionFxRecipe {
    use ExplosionFxLayer as L;
    let k = if heavy { 1.3 } else { 1.0 };
    let spec = |layer, count, size_m: f32, grow, life_secs, rise_mps, spread_mps: f32, delay_secs, gravity, lift_m: f32| {
        FxLayerSpec {
            layer,
            count,
            size_m: size_m * k,
            grow,
            life_secs,
            rise_mps,
            spread_mps: spread_mps * k,
            delay_secs,
            gravity,
            lift_m: lift_m * k,
        }
    };
    let mut layers = vec![
        // Detonation: white flash and the internal fireball bursting out of the hatches.
        spec(L::Flash, 1, 5.5, 1.8, 0.2, 0.0, 0.0, 0.0, 0.0, 1.6),
        spec(L::Fireball, 5, 2.6, 2.4, 1.1, 3.0, 1.6, 0.0, 0.0, 1.5),
        // Ammunition cook-off: a second, taller fireball as the turret lifts.
        spec(L::Fireball, 4, 2.2, 2.6, 0.95, 6.5, 1.2, TANK_COOKOFF_AMMO_DELAY_SECS, 0.0, 2.4),
        spec(L::Flash, 1, 4.0, 1.6, 0.16, 0.0, 0.0, TANK_COOKOFF_AMMO_DELAY_SECS, 0.0, 2.4),
        // Ground shockwave and dirt thrown out round the hull.
        spec(L::Shockwave, 1, 2.0, 9.0, 0.6, 0.0, 0.0, 0.0, 0.0, 0.15),
        spec(L::DirtBlast, 5, 1.6, 2.4, 1.3, 3.5, 4.0, 0.02, 5.0, 0.4),
        // Embers and sparks raining down.
        spec(L::Sparks, 8, 0.9, 1.3, 1.6, 7.0, 5.0, 0.0, 6.0, 1.8),
        spec(L::Sparks, 6, 0.7, 1.2, 1.4, 9.0, 3.5, TANK_COOKOFF_AMMO_DELAY_SECS, 7.0, 2.6),
    ];
    // The oily smoke column: fresh billows every ~0.7 s for the whole burn, each rising
    // slowly and living ~5 s, so the column stands for 4-6 s and then thins away.
    let waves = (TANK_COOKOFF_SMOKE_SECS / 0.7).ceil() as usize;
    for w in 0..waves {
        let delay = 0.15 + w as f32 * 0.7;
        layers.push(spec(L::OilySmoke, 2, 2.6, 3.2, 4.6 + 0.2 * (w % 3) as f32, 2.6, 0.6, delay, -0.2, 2.2));
    }
    ExplosionFxRecipe {
        class: OrdnanceClass::HeavyArtillery,
        layers,
        debris: if heavy { 16 } else { 12 },
        flash_scale: 2.4 * k,
        shake: if heavy { 0.45 } else { 0.3 },
        debris_scale: explosion_tier_scale(OrdnanceClass::HeavyArtillery),
    }
}

/// Longest any sprite of `recipe` stays on screen (delay plus life), seconds.
#[cfg(test)]
pub(crate) fn recipe_span_secs(recipe: &ExplosionFxRecipe) -> f32 {
    recipe.layers.iter().map(|l| l.delay_secs + l.life_secs).fold(0.0, f32::max)
}

/// An orange fire light inside a dying tank: bright at the blast, flickering, fading out
/// over [`TANK_FIRE_LIGHT_SECS`].
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct TankFireLight {
    pub age: f32,
    pub life: f32,
    pub peak_lumens: f32,
}

/// Lumens of a tank fire light `age` seconds in.
pub(crate) fn tank_fire_lumens(peak: f32, age: f32, life: f32) -> f32 {
    let u = (age / life.max(0.01)).clamp(0.0, 1.0);
    let flicker = 0.85 + 0.15 * (age * 23.0).sin() * (age * 7.3).cos();
    peak * (1.0 - u).powi(2) * flicker
}

/// A turret blown off its ring: it is thrown up, tumbles over once and comes down on the
/// ground beside the hull, where it stays.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct TurretBlowOff {
    pub age: f32,
    pub delay: f32,
    pub flight: f32,
    /// Height (m) of its throw over the line from start to end.
    pub peak_m: f32,
    /// Its pose on the hull, and the one it comes to rest in.
    pub from: Transform,
    pub rest: Transform,
    /// What it tumbles about, in its own frame.
    pub axis: Vec3,
    /// Until it goes, it rides this hull, seated in it so.
    pub rides: Option<(crate::wreck_run_out::RunOut, Transform)>,
}

/// Pose of a blown turret at `age`: on the hull (riding its first jolt) until the ammunition
/// goes, then a throw that ends exactly in its resting pose.
pub(crate) fn turret_blow_pose(b: &TurretBlowOff, age: f32) -> Transform {
    let t = age - b.delay;
    if t <= 0.0 {
        if let Some((hull, seat)) = &b.rides {
            return hull.pose(age) * *seat;
        }
        let mut seated = b.from;
        seated.translation.y += hull_settle_lift(age);
        return seated;
    }
    if t >= b.flight {
        return b.rest;
    }
    let u = t / b.flight;
    let jolt = hull_settle_lift(b.delay) * (1.0 - u);
    let up = Vec3::Y * (4.0 * b.peak_m * u * (1.0 - u) + jolt);
    Transform {
        translation: b.from.translation.lerp(b.rest.translation, u) + up,
        rotation: b.from.rotation.slerp(b.rest.rotation, u) * Quat::from_axis_angle(b.axis, u * std::f32::consts::TAU),
        scale: b.rest.scale,
    }
}

/// A hull that drops and settles onto its tracks after the blast.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct HullSettle {
    pub age: f32,
    pub run: crate::wreck_run_out::RunOut,
}

/// Seconds a blown hull takes to settle.
pub(crate) const HULL_SETTLE_SECS: f32 = 0.9;

/// Offset (m) of a settling hull over its rest pose at `age`: kicked up by the blast, then
/// a damped bounce onto its suspension.
pub(crate) fn hull_settle_lift(age: f32) -> f32 {
    if age >= HULL_SETTLE_SECS {
        return 0.0;
    }
    let u = age / HULL_SETTLE_SECS;
    // Up within a few frames, not in one.
    let kick = (age / 0.07).clamp(0.0, 1.0);
    0.35 * kick * (1.0 - u) * (u * PI * 2.5).cos().max(-0.4)
}

/// Spawn the whole multi-stage tank destruction at `ground` (the wreck's foot). Its ammunition
/// burns for `ammo_secs`; with 0 there is only the first blast.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_tank_cookoff(
    commands: &mut Commands,
    fx: &ExplosionFxAssets,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    shake: Option<&mut CameraShake>,
    ground: Vec3,
    heavy: bool,
    ammo_secs: f32,
) {
    let mut recipe = tank_cookoff_recipe(heavy);
    if ammo_secs <= 0.0 {
        recipe.layers.retain(|l| l.delay_secs != TANK_COOKOFF_AMMO_DELAY_SECS);
    }
    spawn_explosion_fx(commands, fx, shared, vfx, ground, &recipe);
    if let Some(shake) = shake {
        shake.push(ground, recipe.shake);
    }
    commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.55, 0.2),
            intensity: 0.0,
            range: 22.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation(ground + Vec3::Y * 1.8),
        crate::graphics_presets::FireLight,
        TankFireLight { age: 0.0, life: TANK_FIRE_LIGHT_SECS.max(ammo_secs), peak_lumens: 900_000.0 * if heavy { 1.4 } else { 1.0 } },
        MapScopedEntity,
    ));
}

/// Flicker and fade the tank fire lights, throw and drop blown turrets, settle hulls.
pub(crate) fn animate_tank_destruction(
    mut commands: Commands,
    time: BattleTime,
    mut lights: Query<(Entity, &mut TankFireLight, &mut PointLight)>,
    mut turrets: Query<(Entity, &mut TurretBlowOff, &mut Transform), Without<HullSettle>>,
    mut hulls: Query<(Entity, &mut HullSettle, &mut Transform), Without<TurretBlowOff>>,
) {
    let dt = time.frame_secs(0.1);
    for (ent, mut l, mut light) in &mut lights {
        l.age += dt;
        if l.age >= l.life {
            commands.entity(ent).despawn();
            continue;
        }
        light.intensity = tank_fire_lumens(l.peak_lumens, l.age, l.life);
    }
    for (ent, mut b, mut tf) in &mut turrets {
        b.age += dt;
        *tf = turret_blow_pose(&b, b.age);
        if b.age >= b.delay + b.flight {
            commands.entity(ent).remove::<TurretBlowOff>();
        }
    }
    for (ent, mut h, mut tf) in &mut hulls {
        h.age += dt;
        if h.age >= HULL_SETTLE_SECS {
            *tf = h.run.rest;
            commands.entity(ent).remove::<HullSettle>();
            continue;
        }
        *tf = h.run.pose(h.age);
    }
}

// =======================================================================================
// Tests
// =======================================================================================

// =======================================================================================
// BUG-240b: burning buildings draw retail flipbook fire
// =======================================================================================

/// One retail `fx/textures` sheet a burning building draws with (BUG-240b). Before, a
/// house fire was three flat procedural flame cards and orange spheres per vent: the
/// "low-res cartoony flame blobs" JD saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum BuildingFireSheet {
    /// Licking flame tongues out of windows and blown-open walls.
    Flame,
    /// The rolling fire core over a burning roof (`fireball_hires`).
    Fireball,
    /// Glowing embers spiralling up off the fire.
    Embers,
    /// The dark smoke column rising from the roof.
    Smoke,
}

impl BuildingFireSheet {
    pub(crate) const ALL: [BuildingFireSheet; 4] = [Self::Flame, Self::Fireball, Self::Embers, Self::Smoke];

    /// Retail `ArtHigh.sga` sheets, best first (patch 4.0.24336.0). `flame_anim`,
    /// `fireball_hires` and `smoke_anim_dark` are 4x8 flipbooks; `balls_of_glowiness_00`
    /// is a 2x2 sheet of ember variants.
    pub(crate) fn retail_candidates(self) -> &'static [&'static str] {
        match self {
            Self::Flame => &[
                "data/art/fx/textures/fire/flame_anim.rgt",
                "data/art/fx/textures/fire/fire_beam_anim_soft.rgt",
                "data/art/fx/textures/fire/fireball_anim.rgt",
            ],
            Self::Fireball => &[
                "data/art/fx/textures/fire/fireball_hires.rgt",
                "data/art/fx/textures/fire/fireball_anim_detail.rgt",
                "data/art/fx/textures/fire/fireball_anim.rgt",
            ],
            Self::Embers => &[
                "data/art/fx/textures/fire/balls_of_glowiness_00.rgt",
                "data/art/fx/textures/fire/firefly_00.rgt",
            ],
            Self::Smoke => &[
                "data/art/fx/textures/smoke_clouds/smoke_anim_dark.rgt",
                "data/art/fx/textures/smoke_clouds/smoke_thick_00.rgt",
            ],
        }
    }

    /// Fire glows additively; the smoke column blends over the scene.
    pub(crate) fn additive(self) -> bool {
        self != Self::Smoke
    }

    /// The linear colour of the sheet fresh and nearly out: fire cools as it fades (see
    /// [`fx_layer_heat`]), smoke starts as soot and thins to grey.
    fn ramp(self) -> [[f32; 3]; 2] {
        // data-driven-ok: our own exposure of the retail sheets, no retail field holds it.
        match self {
            Self::Flame => [[2.2, 1.10, 0.20], [0.9, 0.24, 0.01]],
            Self::Fireball => [[2.3, 1.05, 0.17], [0.9, 0.19, 0.0]],
            Self::Embers => [[3.2, 1.40, 0.18], [1.5, 0.35, 0.02]],
            Self::Smoke => [[0.012, 0.011, 0.010], [0.045, 0.043, 0.041]],
        }
    }

    fn peak_alpha(self) -> f32 {
        match self {
            Self::Smoke => 0.88,
            _ => 1.0,
        }
    }

    /// Procedural stand-in when no install is mounted.
    fn fallback_layer(self) -> ExplosionFxLayer {
        match self {
            Self::Flame | Self::Fireball => ExplosionFxLayer::Fireball,
            Self::Embers => ExplosionFxLayer::Sparks,
            Self::Smoke => ExplosionFxLayer::OilySmoke,
        }
    }
}

/// A decoded building-fire sheet: its retail source (`None`: procedural), image, layout
/// and cell aspect.
pub(crate) struct DecodedFireSheet {
    pub source: Option<&'static str>,
    pub image: Image,
    pub layout: FxSheetLayout,
    pub cell_aspect: f32,
}

/// Decode the first retail candidate of `sheet` that `vfs` holds, its cells read off the
/// pixels (`units::detect_fx_sheet_layout`), mip-mapped and capped at 512 texels a cell.
pub(crate) fn decode_building_fire_sheet(vfs: Option<&poz2_vfs::Vfs>, sheet: BuildingFireSheet) -> DecodedFireSheet {
    let retail = vfs.and_then(|vfs| {
        sheet.retail_candidates().iter().find_map(|&path| {
            let rgt = poz2_art::RgtTexture::parse(&vfs.read(path).ok()?).ok()?;
            if rgt.width == 0 || rgt.height == 0 || !crate::props::texture_is_gpu_safe(&rgt) {
                return None;
            }
            let rgba = rgt.decode_rgba8();
            let layout = crate::units::detect_fx_sheet_layout(&rgba, rgt.width, rgt.height);
            let cell_aspect = layout.cell_aspect(rgt.width, rgt.height);
            let mut image = Image::new(
                bevy::render::render_resource::Extent3d { width: rgt.width, height: rgt.height, depth_or_array_layers: 1 },
                bevy::render::render_resource::TextureDimension::D2,
                rgba,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            );
            crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
            crate::props::drop_top_mips(&mut image, 512 * layout.cols.max(layout.rows));
            image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
                address_mode_u: bevy::image::ImageAddressMode::ClampToEdge,
                address_mode_v: bevy::image::ImageAddressMode::ClampToEdge,
                mag_filter: bevy::image::ImageFilterMode::Linear,
                min_filter: bevy::image::ImageFilterMode::Linear,
                mipmap_filter: bevy::image::ImageFilterMode::Linear,
                ..default()
            });
            Some(DecodedFireSheet { source: Some(path), image, layout, cell_aspect })
        })
    });
    retail.unwrap_or_else(|| DecodedFireSheet {
        source: None,
        image: sheet.fallback_layer().procedural_image(),
        layout: FxSheetLayout::SINGLE,
        cell_aspect: 1.0,
    })
}

/// Frame quads, fade materials and layouts of every [`BuildingFireSheet`].
#[derive(Resource, Clone)]
pub(crate) struct BuildingFireFxAssets {
    pub frames: HashMap<BuildingFireSheet, Vec<Handle<Mesh>>>,
    pub layouts: HashMap<BuildingFireSheet, FxSheetLayout>,
    pub mats: HashMap<BuildingFireSheet, Vec<Handle<StandardMaterial>>>,
    /// The retail file behind each sheet (missing: procedural).
    pub sources: HashMap<BuildingFireSheet, &'static str>,
}

impl BuildingFireFxAssets {
    pub(crate) fn build(
        vfs: Option<&poz2_vfs::Vfs>,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Self {
        let mut out = Self { frames: HashMap::new(), layouts: HashMap::new(), mats: HashMap::new(), sources: HashMap::new() };
        for sheet in BuildingFireSheet::ALL {
            let dec = decode_building_fire_sheet(vfs, sheet);
            if let Some(src) = dec.source {
                out.sources.insert(sheet, src);
            }
            let size = fx_puff_quad_size(dec.cell_aspect);
            let quads = (0..dec.layout.frames())
                .map(|f| {
                    let (lo, hi) = dec.layout.cell_uv(f);
                    meshes.add(fx_cell_quad(lo, hi, size, false))
                })
                .collect();
            out.frames.insert(sheet, quads);
            out.layouts.insert(sheet, dec.layout);
            let tex = images.add(dec.image);
            let [fresh, faded] = sheet.ramp();
            let steps = (0..FX_FADE_STEPS)
                .map(|step| {
                    materials.add(StandardMaterial {
                        base_color: cooled(fresh, faded, fx_step_alpha(step)).with_alpha(sheet.peak_alpha() * fx_step_alpha(step)).into(),
                        base_color_texture: Some(tex.clone()),
                        unlit: true,
                        alpha_mode: if sheet.additive() { AlphaMode::Add } else { AlphaMode::Blend },
                        cull_mode: None,
                        double_sided: true,
                        fog_enabled: true,
                        ..default()
                    })
                })
                .collect();
            out.mats.insert(sheet, steps);
        }
        out
    }

    pub(crate) fn layout(&self, sheet: BuildingFireSheet) -> FxSheetLayout {
        self.layouts.get(&sheet).copied().unwrap_or(FxSheetLayout::SINGLE)
    }

    pub(crate) fn frame_mesh(&self, sheet: BuildingFireSheet, frame: u32) -> Option<Handle<Mesh>> {
        let v = self.frames.get(&sheet)?;
        v.get(frame as usize).or_else(|| v.first()).cloned()
    }

    pub(crate) fn material(&self, sheet: BuildingFireSheet, alpha: f32) -> Option<Handle<StandardMaterial>> {
        self.mats.get(&sheet)?.get(fx_fade_step(alpha)).cloned()
    }
}

/// Startup: decode the retail building-fire sheets (procedural without an install).
pub(crate) fn setup_building_fire_fx_assets(
    mut commands: Commands,
    vfs_res: Option<Res<VfsResource>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let vfs = vfs_res.as_ref().map(|v| v.vfs.as_ref());
    let assets = BuildingFireFxAssets::build(vfs, &mut meshes, &mut materials, &mut images);
    info!("BUG-240b: {} of {} building-fire sheets from the retail archive", assets.sources.len(), BuildingFireSheet::ALL.len());
    commands.insert_resource(assets);
}

/// How one burning building of a given size draws its fire (BUG-240b). Every size
/// scales with the building's footprint, so a shed burns small and a warehouse roars.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BuildingFireRecipe {
    /// Size multiplier from the footprint (1 for a 10 m house).
    pub scale: f32,
    /// Height (m) of a flame tongue out of a window, and its life (s).
    pub flame_m: f32,
    pub flame_life: f32,
    /// Size (m) of a fireball rolling over the roof; how many per emission beat.
    pub fireball_m: f32,
    pub fireballs: usize,
    /// Embers per beat and their size (m).
    pub embers: usize,
    pub ember_m: f32,
    /// Smoke column puff: start and end size (m), rise (m/s) and life (s).
    pub smoke_start_m: f32,
    pub smoke_end_m: f32,
    pub smoke_rise_mps: f32,
    pub smoke_life: f32,
}

/// The fire of a building `footprint_m` across (its longer side) burning at `intensity`
/// (0..1).
pub(crate) fn building_fire_recipe(footprint_m: f32, intensity: f32) -> BuildingFireRecipe {
    let scale = (footprint_m / 10.0).clamp(0.5, 2.0);
    let k = intensity.clamp(0.3, 1.0);
    BuildingFireRecipe {
        scale,
        flame_m: (1.5 + 1.1 * k) * scale.sqrt(),
        flame_life: 0.75 + 0.25 * k,
        fireball_m: (2.0 + 1.6 * k) * scale,
        fireballs: if k > 0.55 { 1 + usize::from(scale > 1.2) } else { 0 },
        embers: (2.0 + 4.0 * k * scale).round() as usize,
        ember_m: 0.22 + 0.08 * scale,
        smoke_start_m: 2.4 * scale,
        smoke_end_m: (7.5 + 3.0 * k) * scale,
        smoke_rise_mps: 2.0 + 1.0 * k,
        smoke_life: 6.5 + 1.5 * k,
    }
}

/// One building-fire sprite, flipbooked, grown, faded and retired by
/// [`animate_building_fire_sprites`].
#[derive(Component, Debug, Clone, PartialEq)]
pub(crate) struct BuildingFireSprite {
    pub sheet: BuildingFireSheet,
    pub age: f32,
    pub life: f32,
    pub vel: Vec3,
    /// Upward pull (m/s²) of hot air; wind drift rides in `vel`.
    pub buoyancy: f32,
    pub drag: f32,
    pub start_size: Vec2,
    pub end_size: Vec2,
    pub frame: u32,
    pub step: usize,
    /// Flicker phase of an ember.
    pub seed: f32,
}

/// Opacity factor of a building-fire sprite at life fraction `u`: flames flare in and
/// burn out, embers flicker as they cool, smoke fades in and thins as it climbs.
pub(crate) fn building_fire_alpha(sheet: BuildingFireSheet, u: f32, age: f32, seed: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    match sheet {
        BuildingFireSheet::Flame | BuildingFireSheet::Fireball => (u / 0.1).min(1.0) * (1.0 - u).powf(1.1),
        BuildingFireSheet::Embers => {
            let flicker = 0.6 + 0.4 * (age * 17.0 + seed * 40.0).sin().abs();
            (1.0 - u).powf(0.8) * flicker
        }
        BuildingFireSheet::Smoke => (u / 0.12).min(1.0) * (1.0 - u).powf(1.3),
    }
}

/// Size (m) of a building-fire sprite at life fraction `u`.
pub(crate) fn building_fire_size(sprite: &BuildingFireSprite, u: f32) -> Vec2 {
    let u = u.clamp(0.0, 1.0);
    let ease = match sprite.sheet {
        BuildingFireSheet::Smoke => u.sqrt(),
        _ => 1.0 - (1.0 - u).powi(2),
    };
    sprite.start_size.lerp(sprite.end_size, ease)
}

/// Spawn one building-fire sprite at `pos`.
pub(crate) fn spawn_building_fire_sprite(commands: &mut Commands, fx: &BuildingFireFxAssets, pos: Vec3, mut sprite: BuildingFireSprite) {
    let layout = fx.layout(sprite.sheet);
    sprite.frame = layout.variant_frame(sprite.seed);
    let (Some(mesh), Some(mat)) = (fx.frame_mesh(sprite.sheet, sprite.frame), fx.material(sprite.sheet, 0.4)) else {
        return;
    };
    sprite.step = fx_fade_step(0.4);
    let size = building_fire_size(&sprite, 0.0);
    // Flames stand upright; embers and smoke turn freely.
    let (roll, spin) = match sprite.sheet {
        BuildingFireSheet::Flame | BuildingFireSheet::Fireball => ((sprite.seed - 0.5) * 0.35, 0.0),
        BuildingFireSheet::Embers => (sprite.seed * TAU, 0.0),
        BuildingFireSheet::Smoke => (sprite.seed * TAU, (sprite.seed - 0.5) * 0.3),
    };
    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(mat),
        Transform::from_translation(pos).with_scale(Vec3::new(size.x, size.y, 1.0)),
        bevy::light::NotShadowCaster,
        bevy::light::NotShadowReceiver,
        BillboardParticle { roll, spin },
        sprite,
        MapScopedEntity,
    ));
}

/// One emission beat of a burning building (BUG-240b): retail flame tongues licking out
/// of `vents` (windows, eaves, breaches; `windows` of them are used), fireballs rolling
/// over the roof at `roof`, embers spiralling up and a dark smoke column drifting with
/// `wind`, all sized by `recipe`. `rand` yields `0..1`. Returns the sprites spawned.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_building_fire_beat(
    commands: &mut Commands,
    fx: &BuildingFireFxAssets,
    recipe: &BuildingFireRecipe,
    vents: &[HouseVent],
    roof: Vec3,
    half_extents: Vec2,
    wind: Vec3,
    smoke: bool,
    rand: &mut dyn FnMut() -> f32,
) -> usize {
    let mut spawned = 0;
    let sprite = |sheet: BuildingFireSheet, life: f32, size: Vec2, grow: f32, vel: Vec3, buoyancy: f32, drag: f32, seed: f32| {
        BuildingFireSprite {
            sheet,
            age: 0.0,
            life: life.max(0.05),
            vel,
            buoyancy,
            drag,
            start_size: size,
            end_size: size * grow,
            frame: 0,
            step: 0,
            seed,
        }
    };
    // Flame tongues out of two openings, leaning out and up the wall.
    for vent in vents.iter().take(2) {
        let lean = (vent.out * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
        let h = recipe.flame_m * (0.8 + 0.4 * rand());
        let s = sprite(
            BuildingFireSheet::Flame,
            recipe.flame_life * (0.85 + 0.3 * rand()),
            Vec2::new(h * 0.62, h),
            1.15,
            lean * 0.5 + Vec3::Y * (0.8 + 0.5 * rand()),
            0.6,
            0.8,
            rand(),
        );
        spawn_building_fire_sprite(commands, fx, vent.pos + lean * 0.25 + Vec3::Y * h * 0.3, s);
        spawned += 1;
    }
    // Fireballs rolling over the roof.
    for _ in 0..recipe.fireballs {
        let off = Vec3::new((rand() - 0.5) * half_extents.x, 0.0, (rand() - 0.5) * half_extents.y);
        let size = recipe.fireball_m * (0.85 + 0.3 * rand());
        let s = sprite(BuildingFireSheet::Fireball, 1.1 + 0.4 * rand(), Vec2::splat(size), 1.35, Vec3::Y * 1.4 + wind * 0.3, 0.8, 0.6, rand());
        spawn_building_fire_sprite(commands, fx, roof + off + Vec3::Y * size * 0.25, s);
        spawned += 1;
    }
    // Embers spiralling up off the fire and drifting downwind.
    for _ in 0..recipe.embers {
        let off = Vec3::new((rand() - 0.5) * half_extents.x * 1.4, rand() * 0.8, (rand() - 0.5) * half_extents.y * 1.4);
        let a = rand() * TAU;
        let vel = Vec3::new(a.cos() * 0.8, 2.4 + 2.2 * rand(), a.sin() * 0.8) + wind * 0.8;
        let s = sprite(BuildingFireSheet::Embers, 1.8 + 1.4 * rand(), Vec2::splat(recipe.ember_m * (0.7 + 0.6 * rand())), 0.5, vel, 0.9, 0.35, rand());
        spawn_building_fire_sprite(commands, fx, roof + off, s);
        spawned += 1;
    }
    // The dark column rising off the roof.
    if smoke {
        let off = Vec3::new((rand() - 0.5) * half_extents.x * 0.6, 0.6, (rand() - 0.5) * half_extents.y * 0.6);
        let s = sprite(
            BuildingFireSheet::Smoke,
            recipe.smoke_life * (0.85 + 0.3 * rand()),
            Vec2::splat(recipe.smoke_start_m),
            recipe.smoke_end_m / recipe.smoke_start_m.max(0.1),
            Vec3::Y * recipe.smoke_rise_mps + wind,
            0.25,
            0.12,
            rand(),
        );
        spawn_building_fire_sprite(commands, fx, roof + off, s);
        spawned += 1;
    }
    spawned
}

/// Advance a building-fire sprite by `dt`: `(alive, drawn size, alpha)`.
pub(crate) fn step_building_fire_sprite(sprite: &mut BuildingFireSprite, pos: &mut Vec3, dt: f32) -> (bool, Vec2, f32) {
    sprite.age += dt;
    if sprite.age >= sprite.life {
        return (false, Vec2::ZERO, 0.0);
    }
    let u = sprite.age / sprite.life;
    sprite.vel.y += sprite.buoyancy * dt;
    sprite.vel *= (1.0 - sprite.drag * dt).clamp(0.0, 1.0);
    *pos += sprite.vel * dt;
    (true, building_fire_size(sprite, u), building_fire_alpha(sprite.sheet, u, sprite.age, sprite.seed))
}

/// Play, grow, fade and retire every building-fire sprite.
#[allow(clippy::type_complexity)]
pub(crate) fn animate_building_fire_sprites(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    fx: Option<Res<BuildingFireFxAssets>>,
    mut sprites: Query<(
        Entity,
        &mut BuildingFireSprite,
        &mut Transform,
        &mut MeshMaterial3d<StandardMaterial>,
        &mut Mesh3d,
    )>,
) {
    if sim.paused {
        return;
    }
    let dt = time.frame_secs(0.1);
    for (ent, mut sprite, mut tf, mut mat, mut mesh) in &mut sprites {
        let mut pos = tf.translation;
        let (alive, size, alpha) = step_building_fire_sprite(&mut sprite, &mut pos, dt);
        if !alive {
            commands.entity(ent).despawn();
            continue;
        }
        tf.translation = pos;
        tf.scale = Vec3::new(size.x.max(0.0), size.y.max(0.0), 1.0);
        let Some(fx) = fx.as_deref() else { continue };
        let layout = fx.layout(sprite.sheet);
        if layout.is_flipbook() {
            let frame = layout.flipbook_frame(sprite.age / sprite.life.max(1.0e-3));
            if frame != sprite.frame
                && let Some(h) = fx.frame_mesh(sprite.sheet, frame)
            {
                sprite.frame = frame;
                mesh.0 = h;
            }
        }
        let step = fx_fade_step(alpha);
        if step != sprite.step
            && let Some(h) = fx.material(sprite.sheet, alpha)
        {
            sprite.step = step;
            mat.0 = h;
        }
    }
}

#[cfg(test)]
pub(crate) mod m55_lane_b2_fx_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use poz2_sim::combat::ordnance_classes::OrdnanceClass as C;

    const TIERS: [C; 7] = [
        C::SmallArms,
        C::MortarOrGrenade,
        C::CannonShell,
        C::RocketSalvo,
        C::SatchelOrMine,
        C::HeavyArtillery,
        C::Colossal,
    ];

    #[test]
    fn explosion_tiers_grow_from_grenade_to_colossal() {
        let mortar = explosion_fx_recipe(C::MortarOrGrenade, 4.0, false);
        let heavy = explosion_fx_recipe(C::HeavyArtillery, 4.0, false);
        let colossal = explosion_fx_recipe(C::Colossal, 4.0, false);
        assert!(mortar.sprite_count() < heavy.sprite_count());
        assert!(heavy.sprite_count() < colossal.sprite_count());
        assert!(mortar.max_size_m() < heavy.max_size_m());
        assert!(heavy.max_size_m() < colossal.max_size_m());
        assert!(mortar.flash_scale < heavy.flash_scale && heavy.flash_scale < colossal.flash_scale);
        // Debris and shake only for the big ones; the colossal tier shakes hardest.
        assert_eq!(mortar.debris, 0);
        assert!(colossal.debris > heavy.debris);
        assert_eq!(mortar.shake, 0.0);
        assert!(colossal.shake > heavy.shake && heavy.shake > 0.0);
    }

    #[test]
    fn every_tier_layers_retail_sprites_and_no_sphere() {
        for class in TIERS {
            let r = explosion_fx_recipe(class, 4.0, false);
            assert!(r.layer(ExplosionFxLayer::Flash).is_some(), "{class:?} flashes");
            assert!(r.layer(ExplosionFxLayer::DirtBlast).is_some(), "{class:?} throws dirt");
            for l in &r.layers {
                assert!(
                    !matches!(
                        l.layer,
                        ExplosionFxLayer::Tracer | ExplosionFxLayer::RocketTrail | ExplosionFxLayer::MuzzleFlash
                    ),
                    "{class:?} uses only blast layers"
                );
                assert!(l.count > 0 && l.size_m > 0.0 && l.life_secs > 0.0);
            }
        }
        // Small arms: no fireball. Shells and up: a fireball and smoke.
        assert!(explosion_fx_recipe(C::SmallArms, 1.0, false).layer(ExplosionFxLayer::Fireball).is_none());
        for class in &TIERS[1..] {
            let r = explosion_fx_recipe(*class, 4.0, false);
            assert!(r.layer(ExplosionFxLayer::Fireball).is_some());
            assert!(r.layer(ExplosionFxLayer::SmokeCloud).is_some());
        }
        // A ground shockwave ring for satchels, heavy shells and the colossal tier only.
        for class in TIERS {
            let ring = explosion_fx_recipe(class, 4.0, false).layer(ExplosionFxLayer::Shockwave).is_some();
            assert_eq!(ring, matches!(class, C::SatchelOrMine | C::HeavyArtillery | C::Colossal), "{class:?}");
        }
        // Rocket salvos spray more sparks than a mortar.
        let sparks = |c| explosion_fx_recipe(c, 4.0, false).layer(ExplosionFxLayer::Sparks).map_or(0, |l| l.count);
        assert!(sparks(C::RocketSalvo) > sparks(C::MortarOrGrenade));
    }

    #[test]
    fn snow_blasts_throw_powder_instead_of_dirt() {
        let r = explosion_fx_recipe(C::HeavyArtillery, 5.0, true);
        assert!(r.layer(ExplosionFxLayer::SnowBlast).is_some());
        assert!(r.layer(ExplosionFxLayer::DirtBlast).is_none());
    }

    #[test]
    fn a_blast_is_classed_by_the_sims_note_or_by_its_radius() {
        let notes = vec![ClassifiedExplosion {
            x: 10.0,
            z: 10.0,
            radius: 6.0,
            damage: 300.0,
            class: C::Colossal,
            source_name: "demolition".into(),
        }];
        assert_eq!(explosion_class_at(&notes, 10.5, 10.0, 6.0), C::Colossal);
        // Too far from any note: the radius decides.
        let far = explosion_class_at(&notes, 40.0, 40.0, 2.0);
        assert_eq!(far, poz2_sim::combat::ordnance_classes::classify_ordnance("", None, 0.0, 2.0));
    }

    #[test]
    fn sprites_fade_through_material_steps_and_retire() {
        assert_eq!(fx_fade_step(1.0), 0);
        assert_eq!(fx_fade_step(0.0), FX_FADE_STEPS - 1);
        assert!(fx_step_alpha(0) > fx_step_alpha(3));
        // Flash dies fast; smoke fades in, then out.
        assert!(fx_layer_alpha(ExplosionFxLayer::Flash, 0.5) < 0.5);
        assert!(fx_layer_alpha(ExplosionFxLayer::SmokeCloud, 0.0) < 0.05);
        assert!(fx_layer_alpha(ExplosionFxLayer::SmokeCloud, 0.1) > 0.8);
        let mut s = ExplosionFxSprite::puff(ExplosionFxLayer::Fireball, 1.0, 2.0, 2.0);
        s.age = -0.2;
        let mut p = Vec3::ZERO;
        let (alive, size, _) = step_fx_sprite(&mut s, &mut p, 0.1);
        assert!(alive && size == Vec2::ZERO, "a delayed sprite stays hidden");
        s.vel = Vec3::Y * 2.0;
        let _ = step_fx_sprite(&mut s, &mut p, 0.2);
        let (_, size, _) = step_fx_sprite(&mut s, &mut p, 0.4);
        assert!(size.x > 2.0 && size.x < 4.0, "grows toward its end size: {size}");
        assert!(p.y > 0.0, "moves with its velocity");
        let (alive, _, _) = step_fx_sprite(&mut s, &mut p, 1.0);
        assert!(!alive, "retires at the end of its life");
    }

    #[test]
    fn streak_sprites_lie_along_their_axis_and_face_the_camera() {
        let axis = Vec3::new(1.0, 0.2, 0.0).normalize();
        let to_cam = Vec3::new(0.0, 10.0, 10.0);
        let r = axial_billboard_rotation(axis, to_cam);
        assert!((r * Vec3::Y).dot(axis) > 0.999);
        let normal = r * Vec3::Z;
        assert!(normal.dot(axis).abs() < 1e-4);
        assert!(normal.dot(to_cam.normalize()) > 0.5);
    }

    #[test]
    fn camera_shake_builds_falls_off_with_distance_and_decays() {
        let mut near = CameraShake::default();
        near.push(Vec3::new(5.0, 0.0, 0.0), 1.0);
        near.update(Vec3::ZERO, 0.0);
        let mut far = CameraShake::default();
        far.push(Vec3::new(120.0, 0.0, 0.0), 1.0);
        far.update(Vec3::ZERO, 0.0);
        let mut out = CameraShake::default();
        out.push(Vec3::new(500.0, 0.0, 0.0), 1.0);
        out.update(Vec3::ZERO, 0.0);
        assert!(near.trauma > far.trauma && far.trauma > 0.0);
        assert_eq!(out.trauma, 0.0);
        assert!(camera_shake_offset(near.trauma, 0.3).length() > camera_shake_offset(far.trauma, 0.3).length());
        assert!(camera_shake_offset(near.trauma, 0.3).length() <= SHAKE_MAX_OFFSET_M * 1.5);
        near.update(Vec3::ZERO, 2.0);
        assert_eq!(near.trauma, 0.0);
        assert_eq!(camera_shake_offset(0.0, 1.0), Vec3::ZERO);
    }

    #[test]
    fn colossal_tier_shakes_the_camera_and_heavy_only_nearby() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<CameraShake>();
        let cam = app
            .world_mut()
            .spawn((
                RtsCamera {
                    focus: Vec3::ZERO,
                    distance: 50.0,
                    yaw: 0.0,
                    pitch: 1.0,
                    bounds_half_x: 200.0,
                    bounds_half_z: 200.0,
                    base_elevation: 0.0,
                },
                Transform::from_xyz(0.0, 40.0, 30.0),
            ))
            .id();
        app.add_systems(First, undo_camera_shake);
        app.add_systems(PostUpdate, apply_camera_shake);
        app.update();
        let recipe = explosion_fx_recipe(C::Colossal, 6.0, false);
        app.world_mut().resource_mut::<CameraShake>().push(Vec3::new(10.0, 0.0, 0.0), recipe.shake);
        app.update();
        let moved = app.world().get::<Transform>(cam).unwrap().translation;
        assert!(moved.distance(Vec3::new(0.0, 40.0, 30.0)) > 0.01, "the camera shook");
        // Next frame starts from the unshaken pose.
        app.world_mut().run_system_once(undo_camera_shake).unwrap();
        let back = app.world().get::<Transform>(cam).unwrap().translation;
        assert!(back.distance(Vec3::new(0.0, 40.0, 30.0)) < 1e-4);
        // Options > Screen Shake: off, the camera stands still; subtle, it barely moves.
        let mut worst = |screen_shake| {
            app.world_mut().insert_resource(GameOptions { screen_shake, ..default() });
            app.world_mut().resource_mut::<CameraShake>().trauma = 0.0;
            app.world_mut().resource_mut::<CameraShake>().push(Vec3::ZERO, 1.0);
            app.update();
            app.world().resource::<CameraShake>().applied.length()
        };
        let [off, subtle, full] = crate::lobby::ScreenShake::ALL.map(&mut worst);
        assert_eq!(off, 0.0);
        assert!(subtle > 0.0 && subtle < 0.5 * full, "{subtle} of {full}");
    }

    fn strike(kind: AircraftKind, heading: f32) -> ActiveDirectionalStrike {
        ActiveDirectionalStrike {
            id: 7,
            owner: 0,
            team: 0,
            ability: "il-2_sturmovik_attack".into(),
            aircraft_kind: kind,
            x: 0.0,
            z: 0.0,
            heading_rad: heading,
            corridor_len_m: 60.0,
            corridor_half_width_m: 6.0,
            lead_in_m: 30.0,
            lead_out_m: 30.0,
            dive_height_m: 20.0,
            speed: 40.0,
            elapsed_secs: 0.0,
            first_impact_secs: 6.0,
            last_impact_secs: 8.0,
        }
    }

    /// The pose a strike plane makes for at strike time `t`: position (ground `ground_y` under
    /// it) and rotation (model +Z on the heading, nose pitched with the dive, banked on the
    /// pull-out).
    fn strike_plane_pose(s: &StrikeSnapshot, t: f32, ground_y: f32) -> (Vec3, Quat) {
        let p = s.over(t);
        let slope = (s.height(t + 0.05) - s.height(t - 0.05)) / (0.1 * s.ground_speed());
        (Vec3::new(p.x, ground_y + s.height(t), p.y), aircraft_flight::attitude(s.heading, slope, s.lean(t)))
    }

    #[test]
    fn a_strike_plane_dives_along_its_heading_and_climbs_out() {
        let s = StrikeSnapshot::of(&strike(AircraftKind::Il2, FRAC_PI_2));
        let (early, _) = strike_plane_pose(&s, 0.0, 0.0);
        let (firing, rot_firing) = strike_plane_pose(&s, s.over_target_secs() - 0.5, 0.0);
        let (gone, _) = strike_plane_pose(&s, s.over_target_secs() + 4.0, 0.0);
        // Heading pi/2 is +X: the plane comes from -X and leaves toward +X.
        assert!(early.x < firing.x && firing.x < gone.x);
        assert!(early.z.abs() < 1e-3 && gone.z.abs() < 1e-3);
        assert!((early.y - STRIKE_CRUISE_M - aircraft_flight::CRUISE_LIFT_M).abs() < 1e-3, "arrives at cruise height");
        assert!((firing.y - 20.0).abs() < 1.0, "dives to its dive height for the run");
        assert!((gone.y - STRIKE_CRUISE_M - aircraft_flight::CRUISE_LIFT_M).abs() < 1e-3, "climbs out");
        // The nose follows the heading.
        let nose = rot_firing * Vec3::Z;
        assert!(nose.x > 0.9);
        // Diving in: nose below the horizon.
        let (_, rot_in) = strike_plane_pose(&s, s.over_target_secs() - 3.0, 0.0);
        assert!((rot_in * Vec3::Z).y < -0.05);
        // Pulling out: nose up, wings banked.
        let (_, rot_out) = strike_plane_pose(&s, s.over_target_secs() + 1.5, 0.0);
        assert!((rot_out * Vec3::Z).y > 0.05);
        assert!((rot_out * Vec3::X).y.abs() > 0.05);
        // The plane is over the corridor while its rounds land.
        let at_first = s.along(s.first);
        assert!(at_first < -s.lead_in, "opens fire before the corridor start");
    }

    #[test]
    fn strike_ordnance_matches_the_weapon_and_airframe() {
        assert_eq!(strike_ordnance_kind("il-2_rocket_strike_mp"), StrikeOrdnanceKind::Rockets);
        assert_eq!(strike_ordnance_kind("p47_rocket"), StrikeOrdnanceKind::Rockets);
        assert_eq!(strike_ordnance_kind("ptab_bomb_il2"), StrikeOrdnanceKind::Bombs);
        // Retail's "rockets" of the Precision Bombing Strike are one FAB-50.
        assert_eq!(strike_ordnance_kind("il2_rockets_mp"), StrikeOrdnanceKind::Bombs);
        assert_eq!(strike_ordnance_kind("il2_at_rockets"), StrikeOrdnanceKind::Rockets);
        assert_eq!(strike_ordnance_kind("bomb_heinkel"), StrikeOrdnanceKind::Bombs);
        assert_eq!(strike_ordnance_kind("p47_50cal_strafe"), StrikeOrdnanceKind::Guns);
        assert_eq!(strike_ordnance_art(AircraftKind::Stuka, StrikeOrdnanceKind::Rockets), Some(UnitArtKind::StukaRocketProjectile));
        assert_eq!(strike_ordnance_art(AircraftKind::P47, StrikeOrdnanceKind::Rockets), Some(UnitArtKind::P47RocketProjectile));
        assert_eq!(strike_ordnance_art(AircraftKind::Typhoon, StrikeOrdnanceKind::Rockets), Some(UnitArtKind::P47RocketProjectile));
        assert_eq!(
            strike_ordnance_art(AircraftKind::Il2, StrikeOrdnanceKind::Bombs),
            Some(UnitArtKind::Il2AntiTankBombProjectile)
        );
        // M85: every other bomb is the lathed one, not retail's 44-triangle lump.
        assert_eq!(strike_ordnance_art(AircraftKind::Heinkel, StrikeOrdnanceKind::Bombs), None);
        assert_eq!(strike_ordnance_art(AircraftKind::P47, StrikeOrdnanceKind::Guns), None);
        // Every sim strike spec names a weapon the client can draw.
        for spec in poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES {
            let ord = strike_ordnance_kind(spec.weapon);
            if ord == StrikeOrdnanceKind::Rockets {
                assert!(strike_ordnance_art(spec.aircraft_kind, ord).is_some(), "{}", spec.ability);
            }
        }
        // The He 111 is never drawn; the others are.
        assert!(!RetailAircraftArt::for_kind(AircraftKind::Heinkel).visible);
        assert!(RetailAircraftArt::for_kind(AircraftKind::Il2).visible);
    }

    #[test]
    fn rounds_never_fly_backwards_and_bombs_fall() {
        let dir = Vec2::new(1.0, 0.0);
        let impact = Vec3::new(0.0, 0.0, 0.0);
        let behind = Vec3::new(-60.0, 20.0, 0.0);
        assert_eq!(strike_launch_point(behind, impact, dir, StrikeOrdnanceKind::Guns), behind);
        let past = Vec3::new(10.0, 20.0, 0.0);
        let from = strike_launch_point(past, impact, dir, StrikeOrdnanceKind::Guns);
        assert!(from.x < impact.x, "fires from behind the aim point: {from}");
        assert_eq!(from.y, 20.0);
        let bomb = StrikeOrdnanceFlight {
            from: Vec3::new(-10.0, 20.0, 0.0),
            to: Vec3::ZERO,
            age: 0.0,
            flight: 1.0,
            kind: StrikeOrdnanceKind::Bombs,
        };
        let mid = strike_ordnance_pos(&bomb, 0.5);
        assert!(mid.y > 10.0, "a bomb falls slowly at first: {mid}");
        assert_eq!(strike_ordnance_pos(&bomb, 1.0), Vec3::ZERO);
        let rocket = StrikeOrdnanceFlight { kind: StrikeOrdnanceKind::Rockets, ..bomb };
        assert!((strike_ordnance_pos(&rocket, 0.5).y - 10.0).abs() < 1e-4);
    }

    #[test]
    fn the_sims_stand_in_rounds_are_recognised_as_strike_rounds() {
        let s = strike(AircraftKind::Il2, 0.0);
        let round = poz2_sim::ActiveGrenade {
            id: 1,
            owner_team: 0,
            start_x: 1.0,
            start_z: -20.0,
            target_x: 1.0,
            target_z: 0.0,
            fuse_total: 2.0,
            fuse_remaining: 2.0,
            payload: poz2_sim::GrenadePayload::Shell { radius_dm: 20, damage: 40 },
            source_player: 0,
            source_name: "IL-2".into(),
            source_role: SquadRole::LineInfantry,
            source_mortar: true,
            source_squad: None,
        };
        assert!(is_round_of_strike(&s, &round));
        // Wrong team, a squad's mortar or across the heading: not a strike round.
        assert!(!is_round_of_strike(&s, &poz2_sim::ActiveGrenade { owner_team: 1, ..round.clone() }));
        assert!(!is_round_of_strike(&s, &poz2_sim::ActiveGrenade { source_squad: Some(3), ..round.clone() }));
        assert!(!is_round_of_strike(
            &s,
            &poz2_sim::ActiveGrenade { start_x: -19.0, start_z: 0.0, ..round.clone() }
        ));
        // Outside the corridor.
        assert!(!is_round_of_strike(
            &s,
            &poz2_sim::ActiveGrenade { target_x: 30.0, start_x: 30.0, ..round }
        ));
    }

    #[test]
    fn fx_assets_build_a_fade_ramp_for_every_layer() {
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let tex = RetailExplosionFxTextures::load(None, &mut images);
        let fx = ExplosionFxAssets::build(&tex, &mut meshes, &mut mats);
        assert_eq!(fx.retail_layers, 0, "no install: every layer procedural");
        for layer in ExplosionFxLayer::ALL {
            let ramp = &fx.mats[&layer];
            assert_eq!(ramp.len(), FX_FADE_STEPS);
            let a0 = mats.get(&ramp[0]).unwrap();
            let a5 = mats.get(&ramp[FX_FADE_STEPS - 1]).unwrap();
            assert!(a0.unlit && a0.base_color_texture.is_some());
            assert!(a0.base_color.alpha() > a5.base_color.alpha());
            assert_eq!(matches!(a0.alpha_mode, AlphaMode::Add), layer.additive(), "{layer:?}");
        }
    }

    /// Fire is brighter than white in the base colour, the only one an unlit sprite shows, and
    /// cools towards red as it dies; dirt, snow and smoke never glow.
    #[test]
    fn burning_sprites_cool_from_white_gold_to_red_and_matter_never_glows() {
        let light = |c: LinearRgba| c.red.max(c.green).max(c.blue);
        for layer in ExplosionFxLayer::ALL {
            let ramp: Vec<LinearRgba> = (0..FX_FADE_STEPS).map(|s| fx_step_colour(layer, s)).collect();
            if fx_layer_heat(layer).is_none() {
                assert!(ramp.iter().all(|c| light(*c) <= 1.0), "{layer:?}: {ramp:?}");
                assert!(ramp[FX_FADE_STEPS - 1].red >= ramp[0].red, "{layer:?} thins to a lighter haze");
                continue;
            }
            assert!(light(ramp[0]) > 2.0, "{layer:?} is born burning: {:?}", ramp[0]);
            for w in ramp.windows(2) {
                assert!(light(w[1]) < light(w[0]), "{layer:?} only ever cools: {w:?}");
                assert!(w[1].green / w[1].red < w[0].green / w[0].red, "{layer:?} reddens: {w:?}");
            }
            let last = ramp[FX_FADE_STEPS - 1];
            assert!(last.red > last.green && last.green > last.blue, "{layer:?} ends in embers: {last:?}");
        }
        for sheet in BuildingFireSheet::ALL {
            let [fresh, faded] = sheet.ramp();
            assert_eq!(fresh[0] > 1.0, sheet.additive(), "{sheet:?}");
            assert_eq!(fresh[0] > faded[0], sheet.additive(), "{sheet:?}: fire dims, smoke pales");
        }
    }

    /// The procedural stand-ins for every sprite layer, as built without an install.
    pub(crate) fn plain_fx(meshes: &mut Assets<Mesh>, mats: &mut Assets<StandardMaterial>) -> ExplosionFxAssets {
        let mut images = Assets::<Image>::default();
        let tex = RetailExplosionFxTextures::load(None, &mut images);
        ExplosionFxAssets::build(&tex, meshes, mats)
    }

    fn fx_world() -> (World, ExplosionFxAssets) {
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut mats = Assets::<StandardMaterial>::default();
        let fx = plain_fx(&mut meshes, &mut mats);
        world.insert_resource(meshes);
        world.insert_resource(mats);
        (world, fx)
    }

    #[test]
    fn bug103_cannon_rounds_draw_a_muzzle_flash_a_tracer_ribbon_and_a_shell_trail() {
        let (mut world, fx) = fx_world();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        let (from, to) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(60.0, 1.0, 0.0));
        spawn_cannon_round_fx(&mut commands, &fx, from, to, Some(OrdnanceClass::CannonShell), 0.3);
        queue.apply(&mut world);
        let sprites: Vec<ExplosionFxSprite> = world.query::<&ExplosionFxSprite>().iter(&world).cloned().collect();
        let of = |l| sprites.iter().filter(|s| s.layer == l).collect::<Vec<_>>();
        assert_eq!(of(ExplosionFxLayer::MuzzleFlash).len(), 1);
        let tracer = of(ExplosionFxLayer::Tracer);
        assert_eq!(tracer.len(), 1);
        assert!(tracer[0].axis.is_some_and(|a| a.x > 0.99), "the tracer flies down the line of fire");
        assert!(tracer[0].vel.length() > 100.0);
        let trail = of(ExplosionFxLayer::ShellTrail);
        assert_eq!(trail.len(), 1);
        assert!((trail[0].start_size.y - from.distance(to)).abs() < 1e-3, "the trail spans the shot");
        // A point-blank shot draws nothing odd.
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        spawn_cannon_round_fx(&mut commands, &fx, from, from, None, 0.3);
        queue.apply(&mut world);
        assert_eq!(world.query::<&ExplosionFxSprite>().iter(&world).count(), 3);
    }

    #[test]
    fn bug103_rockets_carry_a_retail_flame_and_a_smoke_trail_behind_them() {
        let (mut world, fx) = fx_world();
        let root = world.spawn((Transform::default(), Visibility::Visible)).id();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &world);
        attach_rocket_flame(&mut commands, &fx, root, Vec3::Z * 0.55, Vec3::new(6.0, 6.0, 4.4), 1.3);
        queue.apply(&mut world);
        assert!(world.get::<RocketTrailEmitter>(root).is_some());
        let kids = world.get::<Children>(root).expect("a flame child");
        assert_eq!(kids.len(), 2, "one card on edge, one flat");
        for &card in kids {
            assert!(world.get::<BillboardParticle>(card).is_none(), "nothing turns the flame off the rocket's line");
            let tf = world.get::<Transform>(card).unwrap();
            // The sheet's hot end is at low `U` (local -X): its length runs back off the tail.
            assert!((tf.rotation * Vec3::X).distance(Vec3::Z) < 1e-4, "{:?}", tf.rotation);
            assert!((tf.scale.x * 4.4 - 1.3).abs() < 1e-3 && (tf.scale.y * 6.0 - 1.3).abs() < 1e-3, "1.3 m after the body scale");
            assert!(tf.translation.z > 0.55, "behind the tail, not over the body");
        }
        // Flying the rocket east leaves trail puffs drifting back west.
        world.insert_resource(fx.clone());
        world.insert_resource(CombatVfxState::default());
        world.insert_resource(Time::<()>::default());
        let mut gtf = GlobalTransform::from_translation(Vec3::ZERO);
        world.entity_mut(root).insert(gtf);
        world.run_system_once(emit_rocket_trails).unwrap();
        gtf = GlobalTransform::from_translation(Vec3::new(2.0, 0.0, 0.0));
        world.entity_mut(root).insert(gtf);
        world.run_system_once(emit_rocket_trails).unwrap();
        let puffs: Vec<ExplosionFxSprite> = world.query::<&ExplosionFxSprite>().iter(&world).cloned().collect();
        assert_eq!(puffs.len(), 1);
        assert_eq!(puffs[0].layer, ExplosionFxLayer::RocketTrail);
        assert!(puffs[0].vel.x < 0.0, "drifts back along the flight");
    }

    #[test]
    fn bug097_a_fresh_blast_draws_layered_sprites_and_no_sphere_blob() {
        let (mut world, fx) = fx_world();
        let mut simw = SimWorld::from_map(crate::fog::tests::flat_map(), 3);
        simw.explosions.push(poz2_sim::ExplosionEvent { x: 4.0, z: 4.0, radius: 7.0, remaining_secs: 0.65 });
        simw.tick = 10;
        world.insert_resource(super::m21_render_clarity_tests::sim_with(simw, FogPov::ObserverAll));
        world.insert_resource(SharedAssets::default());
        world.insert_resource(CombatVfxState::default());
        world.insert_resource(Time::<()>::default());
        world.insert_resource(fx);
        world.insert_resource(CameraShake::default());
        world.run_system_once(sync_combat_vfx).unwrap();
        let sprites: Vec<ExplosionFxSprite> = world.query::<&ExplosionFxSprite>().iter(&world).cloned().collect();
        // Radius 7 with no sim note reads as heavy artillery: flash, fireballs, dirt, smoke,
        // sparks and a shockwave ring.
        let want = explosion_fx_recipe(OrdnanceClass::HeavyArtillery, 7.0, false);
        assert_eq!(sprites.len(), want.sprite_count());
        assert!(sprites.iter().any(|s| s.layer == ExplosionFxLayer::Shockwave && s.flat));
        // Only the heavy tier's debris chunks are mesh particles: no sphere core flash.
        assert_eq!(world.query::<&CombatVfxParticle>().iter(&world).count(), want.debris);
        assert_eq!(world.resource::<CameraShake>().pending.len(), 1, "a heavy blast shakes the camera");
        // Once per tick: a second frame adds nothing.
        world.run_system_once(sync_combat_vfx).unwrap();
        assert_eq!(world.query::<&ExplosionFxSprite>().iter(&world).count(), want.sprite_count());
    }

    #[test]
    fn fx_systems_initialize_without_query_conflicts() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((
            animate_explosion_fx_sprites,
            emit_rocket_trails,
            sync_directional_strikes,
            undo_camera_shake,
            apply_camera_shake,
        ));
        schedule.initialize(&mut world).expect("M55 FX systems have disjoint queries");
    }
}

#[cfg(test)]
mod m57_lane_c_fx_tests {
    use super::*;

    /// BUG-139: a tank dies in stages: flash and fireball at once, a second ammunition
    /// fireball and flash as the turret lifts, a ground shockwave, dirt, sparks, and an
    /// oily dark smoke column that stands 4 to 6 s; heavy tanks burn bigger.
    #[test]
    fn bug139_tank_cookoff_is_multi_stage_with_a_lasting_oily_column() {
        for heavy in [false, true] {
            let r = tank_cookoff_recipe(heavy);
            let at = |layer: ExplosionFxLayer| -> Vec<f32> {
                r.layers.iter().filter(|l| l.layer == layer).map(|l| l.delay_secs).collect()
            };
            assert!(at(ExplosionFxLayer::Flash).contains(&0.0), "first flash");
            assert!(at(ExplosionFxLayer::Flash).contains(&TANK_COOKOFF_AMMO_DELAY_SECS), "ammo flash");
            let fire = at(ExplosionFxLayer::Fireball);
            assert!(fire.contains(&0.0) && fire.contains(&TANK_COOKOFF_AMMO_DELAY_SECS), "two fireballs");
            assert!(r.layer(ExplosionFxLayer::Shockwave).is_some());
            assert!(r.layer(ExplosionFxLayer::DirtBlast).is_some());
            assert!(r.layer(ExplosionFxLayer::Sparks).is_some());
            let smoke: Vec<_> = r.layers.iter().filter(|l| l.layer == ExplosionFxLayer::OilySmoke).collect();
            assert!(smoke.len() >= 6, "the column is fed in waves");
            let last_wave = smoke.iter().map(|l| l.delay_secs).fold(0.0, f32::max);
            assert!(last_wave >= 3.5, "fed for most of the burn: {last_wave}");
            let span = recipe_span_secs(&r);
            assert!((4.0..=10.0).contains(&span), "the smoke stands {span:.1} s");
            assert!(smoke.iter().all(|l| l.rise_mps > 0.0 && l.life_secs >= 4.0));
            assert!(r.debris >= 12 && r.shake > 0.0);
        }
        let (light, heavy) = (tank_cookoff_recipe(false), tank_cookoff_recipe(true));
        assert!(heavy.max_size_m() > light.max_size_m());
        assert!(heavy.debris > light.debris && heavy.shake > light.shake);
    }

    /// BUG-139: the hull fire light fades out over its life; a blown turret leaves the ring
    /// after its delay, peaks at mid-flight and lands back on its rest pose; the hull kicks
    /// up and settles.
    #[test]
    fn bug139_fire_light_turret_and_hull_animate_and_come_to_rest() {
        let peak = 80_000.0;
        assert!(tank_fire_lumens(peak, 0.0, TANK_FIRE_LIGHT_SECS) > peak * 0.6);
        assert!(tank_fire_lumens(peak, 3.0, TANK_FIRE_LIGHT_SECS) < tank_fire_lumens(peak, 0.2, TANK_FIRE_LIGHT_SECS));
        assert_eq!(tank_fire_lumens(peak, TANK_FIRE_LIGHT_SECS, TANK_FIRE_LIGHT_SECS), 0.0);
        let b = TurretBlowOff {
            age: 0.0,
            delay: TANK_COOKOFF_AMMO_DELAY_SECS,
            flight: 1.1,
            peak_m: 2.6,
            from: Transform::from_xyz(0.0, 1.8, 0.0),
            rest: Transform::from_xyz(3.5, 0.4, 0.0),
            axis: Vec3::X,
            rides: None,
        };
        assert_eq!(turret_blow_pose(&b, 0.2).translation.x, 0.0, "still seated before the cook-off");
        let mid = turret_blow_pose(&b, b.delay + b.flight * 0.5).translation;
        assert!(mid.y > 3.6 && (mid.x - 1.75).abs() < 1e-3, "thrown {mid}");
        let down = b.delay + b.flight;
        assert!(turret_blow_pose(&b, down - 0.01).translation.distance(b.rest.translation) < 0.2, "no jump at the end");
        for late in [0.01, 0.1, 5.0, 60.0] {
            assert_eq!(turret_blow_pose(&b, down + late), b.rest, "PT-36: it stays where it fell");
        }
        assert!(hull_settle_lift(0.0) == 0.0 && hull_settle_lift(0.08) > 0.2, "kicked up by the blast");
        assert_eq!(hull_settle_lift(HULL_SETTLE_SECS), 0.0, "settled");
    }

    /// BUG-140: the sweep ring runs from the centre to the edge. (The planes on their circle:
    /// `aircraft_tests::bug140_loiter_planes_orbit_banked_at_altitude`.)
    #[test]
    fn bug140_the_sweep_runs_to_the_edge() {
        let r = 50.0;
        assert!(loiter_sweep_radius(r, 0.0) < 1e-4);
        assert!((loiter_sweep_radius(r, 1.25) - r * 0.5).abs() < 1e-3);
        assert!(loiter_sweep_radius(r, 2.49) < r);
    }
}

// =======================================================================================
// M82: small-arms flash, tracer and impact cards
// =======================================================================================

/// How long (s) a small-arms muzzle flash shows: one to four frames, as on film.
pub(crate) const MUZZLE_FLASH_SECS: f32 = 0.055;
/// Side jets of a muzzle flash, spread evenly round the bore.
pub(crate) const MUZZLE_FLASH_FINS: usize = 4;
/// Length (bore lengths) of a flash's forward tongue; the mesh's unit of size.
pub(crate) const MUZZLE_FLASH_TONGUE: f32 = 1.0;
/// How far a side jet reaches from the bore, in tongue lengths.
pub(crate) const MUZZLE_FLASH_FIN_REACH: f32 = 0.46;
/// Half width (m, before scaling) of a bullet tracer's widest point.
pub(crate) const BULLET_STREAK_HALF_WIDTH_M: f32 = 0.018;
/// Head and tail of a bullet tracer along its flight, in tracer lengths (head leads).
pub(crate) const BULLET_STREAK_SPAN: (f32, f32) = (-0.5, 0.7);
/// Half width of a spark or dust dart in its own length.
pub(crate) const SPARK_STREAK_HALF_WIDTH: f32 = 0.055;

/// Flat-shaded card geometry with a colour per vertex (no texture): hard polygon edges
/// stay crisp at any zoom, where a soft round sprite turns into a blob.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FxCardGeometry {
    pub positions: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

impl FxCardGeometry {
    /// A kite `root -> a -> tip -> b`, hot at the root and gone at the tip.
    pub(crate) fn kite(&mut self, root: Vec3, a: Vec3, tip: Vec3, b: Vec3, hot: [f32; 4], edge: [f32; 4], end: [f32; 4]) {
        let base = self.positions.len() as u32;
        self.positions.extend([root, a, tip, b].map(|p| p.to_array()));
        self.colors.extend([hot, edge, end, edge]);
        self.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// Lowest and highest corner of the geometry.
    #[cfg(test)]
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| {
            (lo.min(Vec3::from_array(*p)), hi.max(Vec3::from_array(*p)))
        })
    }

    pub fn into_mesh(self) -> Mesh {
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; self.positions.len()]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5f32, 0.5]; self.positions.len()]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(bevy::mesh::Indices::U32(self.indices));
        mesh
    }
}

/// White-hot core, yellow body and orange rim of burning propellant (linear, alpha last).
const FLASH_HOT: [f32; 4] = [1.0, 0.97, 0.82, 1.0];
const FLASH_BODY: [f32; 4] = [1.0, 0.78, 0.30, 0.92];
const FLASH_RIM: [f32; 4] = [1.0, 0.50, 0.12, 0.0];

/// A muzzle flash as flat cards: the bore points down `-Z` from the origin (the muzzle),
/// one unit is the tongue's length.
///
/// * a forward tongue (two crossed spear blades along the bore: bright core, warm rim);
/// * [`MUZZLE_FLASH_FINS`] short side jets swept forward, each two crossed kites so one
///   always shows whatever the camera angle;
/// * a small pointed star across the bore, seen when the gun fires toward the camera.
pub(crate) fn muzzle_flash_geometry() -> FxCardGeometry {
    let mut g = FxCardGeometry::default();
    let fwd = Vec3::NEG_Z;
    // Forward tongue: widest a quarter of the way out, tapering to a point.
    for side in [Vec3::X, Vec3::Y] {
        let (root, belly, tip) = (fwd * -0.03, fwd * 0.26, fwd * MUZZLE_FLASH_TONGUE);
        g.kite(root, belly + side * 0.115, tip, belly - side * 0.115, FLASH_HOT, FLASH_BODY, FLASH_RIM);
        // The white-hot core inside it: shorter and narrower.
        g.kite(root, fwd * 0.16 + side * 0.05, fwd * 0.55, fwd * 0.16 - side * 0.05, FLASH_HOT, FLASH_HOT, FLASH_BODY);
    }
    // Side jets, on the diagonals so they never hide behind the tongue's blades.
    for k in 0..MUZZLE_FLASH_FINS {
        let a = (k as f32 + 0.5) / MUZZLE_FLASH_FINS as f32 * std::f32::consts::TAU;
        let radial = Vec3::new(a.cos(), a.sin(), 0.0);
        let tip = radial * MUZZLE_FLASH_FIN_REACH + fwd * 0.30;
        let along = tip.normalize();
        let across = along.cross(Vec3::Z).normalize_or(Vec3::X);
        let flat = along.cross(across);
        let mid = tip * 0.34;
        for wide in [across, flat] {
            g.kite(Vec3::ZERO, mid + wide * 0.05, tip, mid - wide * 0.05, FLASH_HOT, FLASH_BODY, FLASH_RIM);
        }
    }
    // Star across the bore: long points between the jets' roots, short ones on the axes.
    let points = MUZZLE_FLASH_FINS * 2;
    let centre = fwd * 0.05;
    for k in 0..points {
        let ang = |i: f32| i / points as f32 * std::f32::consts::TAU;
        let ray = |i: f32, r: f32| centre + Vec3::new(ang(i).cos(), ang(i).sin(), 0.0) * r;
        let reach = if k % 2 == 0 { 0.17 } else { 0.30 };
        let k = k as f32 + 0.5;
        g.kite(centre, ray(k - 0.5, 0.06), ray(k, reach), ray(k + 0.5, 0.06), FLASH_HOT, FLASH_BODY, FLASH_RIM);
    }
    g
}

/// A dart flying down `-Z`: a sharp head at `head_z`, widest just behind it, a long tail
/// fading out to a point at `tail_z`. Two crossed blades, so it is a thin line from any
/// side and never a ball.
pub(crate) fn streak_geometry(half_width: f32, head_z: f32, tail_z: f32, hot: [f32; 4], tail: [f32; 4]) -> FxCardGeometry {
    let mut g = FxCardGeometry::default();
    let shoulder = head_z + (tail_z - head_z) * 0.12;
    for side in [Vec3::X, Vec3::Y] {
        let (head, tail_p) = (Vec3::Z * head_z, Vec3::Z * tail_z);
        g.kite(head, Vec3::Z * shoulder + side * half_width, tail_p, Vec3::Z * shoulder - side * half_width, hot, hot, tail);
    }
    g
}

/// A bullet tracer: a hair-thin bright dart, one unit of `Z` scale per metre of streak.
pub(crate) fn bullet_streak_geometry() -> FxCardGeometry {
    streak_geometry(
        BULLET_STREAK_HALF_WIDTH_M,
        BULLET_STREAK_SPAN.0,
        BULLET_STREAK_SPAN.1,
        [1.0, 0.95, 0.74, 1.0],
        [1.0, 0.55, 0.14, 0.0],
    )
}

/// The tracer of a heavy machine gun or a gun's shell, one unit long and as thick as the box it
/// replaces: pale gold at the head, tapering away to nothing in amber.
pub(crate) fn shell_streak_geometry() -> FxCardGeometry {
    streak_geometry(0.035, -0.5, 0.5, [1.0, 0.95, 0.80, 1.0], [1.0, 0.52, 0.16, 0.0])
}

/// A spark or fleck of dust one unit long, scaled as a whole by its particle.
pub(crate) fn spark_streak_geometry() -> FxCardGeometry {
    streak_geometry(SPARK_STREAK_HALF_WIDTH, -0.5, 0.5, [1.0; 4], [1.0, 1.0, 1.0, 0.0])
}

/// Rotation that points a card built down `-Z` (flash, streak) along `dir`, rolled
/// `roll` radians round it so no two flashes look alike. Any `dir` is safe, straight up
/// or zero included.
pub(crate) fn bore_rotation(dir: Vec3, roll: f32) -> Quat {
    let dir = dir.normalize_or(Vec3::NEG_Z);
    let up = if dir.y.abs() > 0.98 { Vec3::X } else { Vec3::Y };
    Transform::IDENTITY.looking_to(dir, up).rotation * Quat::from_rotation_z(roll)
}

// =======================================================================================
// Gun flashes that light the ground
// =======================================================================================

/// What the guns light, colour and strike sparks from, and what tired engines cough up.
pub(crate) struct BattleFxPlugin;

impl Plugin for BattleFxPlugin {
    fn build(&self, app: &mut App) {
        let hot = armor_strike_fx::HotFxAssets::of(app.world_mut());
        app.insert_resource(hot)
            .init_resource::<crate::rounds_in_flight::ShellTracerMats>()
            .init_resource::<crate::gun_shells::GunShells>()
            .add_systems(PreUpdate, crate::gun_shells::read_gun_shells)
            .add_systems(
            Update,
            (
                tune_flash_lights.after(crate::emit_m43_shot_fx).before(crate::sync_muzzle_flash_lights),
                (
                    armor_strike_fx::land_armor_strikes,
                    armor_strike_fx::fly_deflected_slugs,
                    armor_strike_fx::fly_hot_sparks,
                )
                    .chain()
                    .after(sync_combat_vfx)
                    .before(crate::animate_volumetric_puffs),
                (
                    crate::rounds_in_flight::colour_shell_tracers,
                    crate::rounds_in_flight::shape_shell_tracers,
                    crate::rounds_in_flight::dress_at_slugs,
                )
                    .chain()
                    .after(sync_combat_vfx),
                crate::debris_fx::emit_engine_wear
                    .after(sync_combat_vfx)
                    .before(crate::animate_volumetric_puffs),
            ),
        )
        .add_systems(Last, armor_strike_fx::cap_armor_fx);
    }
}

/// The preset whose smoke and effects are drawn.
pub(crate) fn quality_of(options: Option<&GameOptions>) -> GraphicsQuality {
    options.map_or(GraphicsQuality::High, GameOptions::effects_quality)
}

/// Bore (mm) of the cannon that fired `shot`: from the weapon's name, else from the gun
/// standing where it left.
pub(crate) fn shot_bore_mm(world: &SimWorld, shot: &poz2_sim::ShotEvent) -> f32 {
    crate::weapon_caliber_mm(&shot.weapon_stem).unwrap_or_else(|| crate::cannon_smoke_scale(world, shot) * 76.0)
}

/// Lumens and range of the light a cannon of this bore throws, against a 76 mm gun's.
pub(crate) fn cannon_flash_share(bore_mm: f32) -> (f32, f32) {
    let k = (bore_mm / 76.0).clamp(0.2, 2.0);
    (k.powf(1.2), k.powf(0.4))
}

/// A heavy machine gun's burst flickers on the ground round it.
const HMG_FLASH_LUMENS: f32 = 170_000.0;
const HMG_FLASH_RANGE_M: f32 = 6.0;
const HMG_FLASH_SECS: f32 = 0.05;

/// Once per sim tick, before the lights are drawn: each cannon's flash takes the size of
/// its bore, machine guns light the slots the cannons leave free, and a gun in the fog
/// gives nothing away. Low graphics draw no flash lights at all.
pub(crate) fn tune_flash_lights(
    sim: Res<SimResource>,
    options: Option<Res<GameOptions>>,
    mut pool: ResMut<MuzzleLightPool>,
    house_mesh: Option<Res<crate::props::PropMeshBounds>>,
    nests: Option<Res<crate::gunners::Muzzles>>,
    mut last_tick: Local<u64>,
) {
    if quality_of(options.as_deref()) <= GraphicsQuality::Low {
        if pool.slots.iter().any(Option::is_some) {
            pool.slots = Default::default();
        }
        return;
    }
    let world = &sim.world;
    if *last_tick == world.tick {
        return;
    }
    *last_tick = world.tick;
    let viewer = crate::pov_team(sim.fog_pov);
    for shot in world.last_shots.iter().filter(|s| s.is_cannon) {
        let Some((muzzle, ..)) = crate::cannon_flash_point(world, shot) else {
            continue;
        };
        let seen = crate::shot_fx_seen(world, viewer, shot);
        let (lumens, range) = cannon_flash_share(shot_bore_mm(world, shot));
        for slot in &mut pool.slots {
            let Some(flash) = slot.as_mut().filter(|f| f.age == 0.0 && f.pos == muzzle) else {
                continue;
            };
            if seen {
                flash.peak_lumens = crate::CANNON_FLASH_LUMENS * lumens;
                flash.range = crate::CANNON_FLASH_RANGE_M * range;
            } else {
                *slot = None;
            }
        }
    }
    for shot in world.last_shots.iter().filter(|s| !s.is_cannon) {
        if pool.slots.iter().all(Option::is_some) {
            break;
        }
        let gun = nests
            .as_deref()
            .and_then(|nests| nests.of(shot))
            .or_else(|| crate::hmg_muzzle(world, shot, house_mesh.as_deref()));
        if let Some(gun) = gun
            && crate::shot_fx_seen(world, viewer, shot)
        {
            pool.flash(gun.pos, HMG_FLASH_LUMENS, HMG_FLASH_RANGE_M, HMG_FLASH_SECS);
        }
    }
}

#[cfg(test)]
mod gun_light_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use poz2_sim::{ShotEvent, SquadRole};

    fn shot(from: (f32, f32), to: (f32, f32), stem: &str, cannon: bool) -> ShotEvent {
        ShotEvent {
            from,
            to,
            team: 0,
            is_cannon: cannon,
            hit: true,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: stem.into(),
            ..Default::default()
        }
    }

    /// A tank at (0, 0) and an enemy one at (30, 0).
    fn duel() -> SimWorld {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 3);
        w.squads.clear();
        for (team, x) in [(0, 0.0), (1, 30.0)] {
            let id = w.spawn_squad(team, SquadRole::LightTank).unwrap();
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (x, 0.0);
        }
        w.tick = 5;
        w
    }

    fn ecs(w: SimWorld, quality: GraphicsQuality) -> World {
        let mut world = World::new();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, crate::FogPov::ObserverAll));
        world.insert_resource(SharedAssets::default());
        world.insert_resource(MuzzleLightPool::default());
        world.insert_resource(GameOptions { graphics_quality: quality, ..default() });
        world
    }

    #[test]
    fn a_bigger_gun_lights_more_ground_and_low_graphics_light_none() {
        let [flak, tank, howitzer] = [20.0, 76.0, 152.0].map(cannon_flash_share);
        assert_eq!(tank, (1.0, 1.0));
        assert!(flak.0 < 0.3 && howitzer.0 > 2.0 && flak.1 < tank.1 && tank.1 < howitzer.1);

        let peak = |stem: &str, quality| {
            let mut w = duel();
            w.last_shots = vec![shot((0.0, 0.0), (30.0, 0.0), stem, true)];
            let (muzzle, ..) = crate::cannon_flash_point(&w, &w.last_shots[0]).unwrap();
            let mut world = ecs(w, quality);
            world.resource_mut::<MuzzleLightPool>().flash(muzzle, crate::CANNON_FLASH_LUMENS, 14.0, 0.09);
            world.run_system_once(tune_flash_lights).unwrap();
            let pool = world.resource::<MuzzleLightPool>();
            pool.slots.iter().flatten().next().map(|f| f.peak_lumens)
        };
        let flak = peak("sdkfz_222_20mm_mp", GraphicsQuality::High).unwrap();
        let heavy = peak("isu_152_152mm_mp", GraphicsQuality::Medium).unwrap();
        assert!(heavy > 6.0 * flak, "{heavy} {flak}");
        assert_eq!(peak("sdkfz_222_20mm_mp", GraphicsQuality::Low), None);
    }

    #[test]
    fn a_machine_gun_lights_a_free_slot_and_never_puts_out_a_cannon() {
        let mut w = duel();
        let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let s = w.squads.get_mut(&mg).unwrap();
        (s.x, s.z) = (-20.0, 0.0);
        w.last_shots = vec![shot((-20.0, 0.0), (10.0, 0.0), "", false)];
        let mut world = ecs(w.clone(), GraphicsQuality::High);
        world.run_system_once(tune_flash_lights).unwrap();
        let lit: Vec<f32> = world.resource::<MuzzleLightPool>().slots.iter().flatten().map(|f| f.peak_lumens).collect();
        assert_eq!(lit, [HMG_FLASH_LUMENS]);

        let mut world = ecs(w, GraphicsQuality::High);
        for i in 0..4 {
            world.resource_mut::<MuzzleLightPool>().flash(Vec3::splat(i as f32), 1.0e6, 14.0, 0.09);
        }
        world.run_system_once(tune_flash_lights).unwrap();
        assert!(world.resource::<MuzzleLightPool>().slots.iter().flatten().all(|f| f.peak_lumens == 1.0e6));
    }
}

#[cfg(test)]
mod m82_small_arms_fx_tests {
    use super::*;

    fn triangles(g: &FxCardGeometry) -> Vec<[Vec3; 3]> {
        g.indices.chunks(3).map(|t| [0, 1, 2].map(|i| Vec3::from_array(g.positions[t[i] as usize]))).collect()
    }

    fn well_formed(g: &FxCardGeometry) {
        assert_eq!(g.positions.len(), g.colors.len());
        assert_eq!(g.indices.len() % 3, 0);
        assert!(g.indices.iter().all(|i| (*i as usize) < g.positions.len()));
        for [a, b, c] in triangles(g) {
            assert!((b - a).cross(c - a).length() > 1e-6, "no collapsed triangle: {a} {b} {c}");
        }
    }

    /// M82: the flash is a directional star of flat blades along the barrel, not a ball.
    #[test]
    fn m82_muzzle_flash_is_a_directional_star_not_a_sphere() {
        let g = muzzle_flash_geometry();
        well_formed(&g);
        let (lo, hi) = g.bounds();
        // Reaches a full tongue ahead of the muzzle and hardly at all behind it.
        assert!((lo.z + MUZZLE_FLASH_TONGUE).abs() < 1e-4 && hi.z < 0.05, "{lo} {hi}");
        // Longer than it is wide, and the same shape seen from above or from the side.
        let (wide, tall) = (hi.x - lo.x, hi.y - lo.y);
        assert!((wide - tall).abs() < 1e-3, "{wide} {tall}");
        assert!(wide < MUZZLE_FLASH_TONGUE && wide > 0.4, "{wide}");
        // Every side jet sweeps forward and ends in a point of no opacity.
        let far: Vec<Vec3> = g
            .positions
            .iter()
            .map(|p| Vec3::from_array(*p))
            .filter(|p| (p.truncate().length() - MUZZLE_FLASH_FIN_REACH).abs() < 1e-3)
            .collect();
        assert!(far.len() >= MUZZLE_FLASH_FINS && far.iter().all(|p| p.z < -0.2), "{far:?}");
        // Sharp: every card is flat (a blade), so nothing in the mesh is a round volume,
        // and the tips fade to nothing while the root is white-hot.
        let tips = g.colors.iter().filter(|c| c[3] == 0.0).count();
        assert!(tips >= 2 + MUZZLE_FLASH_FINS * 2 + MUZZLE_FLASH_FINS * 2, "{tips}");
        assert!(g.colors.contains(&FLASH_HOT));
        assert!((0.04..=0.07).contains(&MUZZLE_FLASH_SECS));
    }

    /// M82: a tracer is a thin dart many times longer than wide, head first.
    #[test]
    fn m82_bullet_tracer_is_a_thin_streak_with_a_fading_tail() {
        let g = bullet_streak_geometry();
        well_formed(&g);
        let (lo, hi) = g.bounds();
        let (len, wide) = (hi.z - lo.z, hi.x - lo.x);
        assert!(wide <= 0.04 && len / wide > 25.0, "{len} x {wide}");
        assert!((wide - (hi.y - lo.y)).abs() < 1e-6, "crossed blades of one width");
        // Widest near the head (`-Z` leads), fully faded at the tail.
        let widest = g.positions.iter().find(|p| p[0] == hi.x).unwrap();
        assert!(widest[2] < lo.z + len * 0.2, "{widest:?}");
        for (p, c) in g.positions.iter().zip(&g.colors) {
            assert_eq!(c[3] == 0.0, p[2] == hi.z, "{p:?} {c:?}");
        }
        // Sparks and dust darts are slim too.
        let s = spark_streak_geometry();
        well_formed(&s);
        let (lo, hi) = s.bounds();
        assert!((hi.z - lo.z) / (hi.x - lo.x) > 8.0);
    }

    /// M82: a card built down `-Z` points along any barrel, straight up or unset included.
    #[test]
    fn m82_bore_rotation_points_cards_along_the_barrel() {
        for dir in [Vec3::X, Vec3::new(0.3, 0.2, -0.9), Vec3::new(-1.0, 0.0, 1.0), Vec3::Y, Vec3::NEG_Y] {
            for roll in [0.0, 1.1, 4.0] {
                let q = bore_rotation(dir, roll);
                assert!((q * Vec3::NEG_Z).distance(dir.normalize()) < 1e-4, "{dir} roll {roll}");
            }
        }
        assert!(bore_rotation(Vec3::ZERO, 0.7).is_finite());
        // The roll turns the star round the bore without moving the bore.
        let (a, b) = (bore_rotation(Vec3::X, 0.0), bore_rotation(Vec3::X, 1.0));
        assert!((a * Vec3::Y).distance(b * Vec3::Y) > 0.3);
    }
}
