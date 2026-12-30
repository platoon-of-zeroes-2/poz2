//! Options → Graphics: what a slow computer can leave out.
//!
//! `High` is the game as it always looked. `Medium` halves the biggest textures and the sun's
//! shadow map and smooths edges on the finished picture. `Low / Performance` caps textures at
//! 512 px, draws no sun shadows and no glow, lets fewer puffs, sparks and flying stones be in
//! the air at once and keeps tread marks for a shorter stretch. `Ultra Low / Potato` halves the
//! textures again and draws only what a player needs to read the battle by. Nothing here touches
//! the simulation or what a player can see of the enemy.
//!
//! Shadows, weather and smoke follow the preset until the player sets one of them by hand
//! ([`DetailLevel`]), and Render Scale is the player's alone ([`crate::render_scale`]).
//!
//! Everything but textures and clutter follows the options at once. Textures are cut as they are
//! put on the card, and clutter is left out as a map is set up: a map's at its next load, the
//! units' at the next match.

use std::time::{Duration, Instant};

use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap, NotShadowCaster};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::lobby::GameOptions;
use crate::sky_ibl::{MapSkyIbl, SoldierFillLight};
use crate::texture_pack::Finish;
use crate::texture_upload::TextureStore;
use crate::{CombatVfxParticle, CombatVfxState, DebrisChunk, RtsCamera, VolumetricPuff, battle_fx::ExplosionFxSprite};

/// Options → Graphics Quality, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum GraphicsQuality {
    UltraLow,
    Low,
    Medium,
    #[default]
    High,
}

/// How much is drawn of one thing: sun shadows, weather, or smoke and effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DetailLevel {
    Off,
    Low,
    Medium,
    High,
}

/// The sun's shadows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunShadows {
    /// Side of each of its maps (px).
    pub map_px: usize,
    /// How many maps, each reaching further from the camera than the last.
    pub cascades: usize,
    /// How far the first and the last of them reach (m).
    pub reach_m: (f32, f32),
    /// Props lower than this cast none (m), but for houses.
    pub prop_height_m: f32,
}

/// How the edges of things are smoothed while ambient occlusion is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Smoothing {
    /// Four samples a pixel. Costs four times the memory and bandwidth.
    Samples,
    /// On the finished picture, as it is under ambient occlusion.
    Picture,
}

/// What one quality level draws. `None` is "as much as there is".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphicsProfile {
    /// Longest side of a prop, building or unit texture (px).
    pub texture_px: Option<u32>,
    /// Longest side of a ground, road or decal texture (px).
    pub ground_px: Option<u32>,
    /// Texels a metre of the ground painted round buildings, close to them and further out.
    pub yard_texels_per_m: (f32, f32),
    pub smoothing: Smoothing,
    /// The ground with two layers and matte light (`plain_ground.rs`).
    pub plain_ground: bool,
    /// Glow round bright things.
    pub bloom: bool,
    /// `None` draws no sun shadows.
    pub shadows: Option<SunShadows>,
    /// Smoke and dust puffs in the air at once.
    pub puffs: Option<usize>,
    /// Flash, fire and smoke sprites of explosions at once.
    pub sprites: Option<usize>,
    /// Flying stones, clods and sparks at once.
    pub debris: Option<usize>,
    /// Tread and tyre marks kept on the map.
    pub tread_marks: usize,
    /// Burn marks of incendiary shells kept on the map.
    pub burn_marks: usize,
    /// Burning houses and tanks that light what is round them.
    pub fire_lights: Option<usize>,
    /// How much of the clutter that is only there to look at is put on the map (0..1).
    pub clutter: f32,
    /// Side of the minimap's texture (px).
    pub minimap_px: usize,
}

impl GraphicsQuality {
    pub const ALL: [GraphicsQuality; 4] =
        [GraphicsQuality::UltraLow, GraphicsQuality::Low, GraphicsQuality::Medium, GraphicsQuality::High];

    pub fn label(self) -> &'static str {
        match self {
            GraphicsQuality::UltraLow => "Ultra Low / Potato",
            GraphicsQuality::Low => "Low / Performance",
            GraphicsQuality::Medium => "Medium",
            GraphicsQuality::High => "High",
        }
    }

    pub fn profile(self) -> GraphicsProfile {
        let shadows = self.shadows().sun_shadows();
        match self {
            GraphicsQuality::UltraLow => GraphicsProfile {
                texture_px: Some(256),
                ground_px: Some(256),
                yard_texels_per_m: (8.0, 6.0),
                smoothing: Smoothing::Picture,
                plain_ground: true,
                bloom: false,
                shadows,
                puffs: Some(70),
                sprites: Some(60),
                debris: Some(24),
                tread_marks: 40,
                burn_marks: 6,
                fire_lights: Some(0),
                clutter: 0.25,
                minimap_px: 256,
            },
            GraphicsQuality::Low => GraphicsProfile {
                texture_px: Some(512),
                ground_px: Some(512),
                yard_texels_per_m: (16.0, 8.0),
                smoothing: Smoothing::Picture,
                plain_ground: true,
                bloom: false,
                shadows,
                puffs: Some(140),
                sprites: Some(120),
                debris: Some(60),
                tread_marks: 120,
                burn_marks: 12,
                fire_lights: Some(2),
                clutter: 0.6,
                minimap_px: 256,
            },
            GraphicsQuality::Medium => GraphicsProfile {
                texture_px: Some(1024),
                ground_px: Some(512),
                yard_texels_per_m: (32.0, 16.0),
                smoothing: Smoothing::Picture,
                plain_ground: false,
                bloom: true,
                shadows,
                puffs: Some(420),
                sprites: Some(360),
                debris: Some(220),
                tread_marks: 300,
                burn_marks: 30,
                fire_lights: None,
                clutter: 1.0,
                minimap_px: 512,
            },
            GraphicsQuality::High => GraphicsProfile {
                texture_px: None,
                ground_px: None,
                yard_texels_per_m: crate::ground_stamps::TEXELS_PER_M,
                smoothing: Smoothing::Samples,
                plain_ground: false,
                bloom: true,
                shadows,
                puffs: None,
                sprites: None,
                debris: None,
                tread_marks: crate::MAX_TRACK_SEGMENTS,
                burn_marks: crate::MAX_ARTILLERY_SCORCHES,
                fire_lights: None,
                clutter: 1.0,
                minimap_px: 1024,
            },
        }
    }

    /// The sun shadows of a player who has not set them by hand.
    pub fn shadows(self) -> DetailLevel {
        match self {
            GraphicsQuality::UltraLow | GraphicsQuality::Low => DetailLevel::Off,
            GraphicsQuality::Medium => DetailLevel::Medium,
            GraphicsQuality::High => DetailLevel::High,
        }
    }

    /// The falling snow and rain of a player who has not set it by hand.
    pub fn weather(self) -> DetailLevel {
        match self {
            GraphicsQuality::UltraLow => DetailLevel::Off,
            GraphicsQuality::Low => DetailLevel::Low,
            GraphicsQuality::Medium => DetailLevel::Medium,
            GraphicsQuality::High => DetailLevel::High,
        }
    }

    /// The smoke and effects as the options show them. They are never off: smoke hides units.
    pub fn effects(self) -> DetailLevel {
        match self {
            GraphicsQuality::UltraLow | GraphicsQuality::Low => DetailLevel::Low,
            GraphicsQuality::Medium => DetailLevel::Medium,
            GraphicsQuality::High => DetailLevel::High,
        }
    }
}

impl DetailLevel {
    pub const ALL: [DetailLevel; 4] = [DetailLevel::Off, DetailLevel::Low, DetailLevel::Medium, DetailLevel::High];

    pub fn label(self) -> &'static str {
        match self {
            DetailLevel::Off => "Off",
            DetailLevel::Low => "Low",
            DetailLevel::Medium => "Medium",
            DetailLevel::High => "High",
        }
    }

    pub fn sun_shadows(self) -> Option<SunShadows> {
        match self {
            DetailLevel::Off => None,
            // One coarse map: a soft dark patch under a tank and beside a house.
            DetailLevel::Low => Some(SunShadows { map_px: 1024, cascades: 1, reach_m: (110.0, 110.0), prop_height_m: 4.0 }),
            DetailLevel::Medium => {
                Some(SunShadows { map_px: 1024, cascades: 2, reach_m: (42.0, 120.0), prop_height_m: 3.0 })
            }
            DetailLevel::High => Some(SunShadows {
                map_px: 2048,
                cascades: 3,
                reach_m: (42.0, crate::SUN_SHADOW_MAX_DISTANCE_M),
                prop_height_m: crate::props::PROP_SHADOW_MIN_HEIGHT_M,
            }),
        }
    }
}

impl SunShadows {
    pub(crate) fn cascades(self) -> CascadeShadowConfig {
        CascadeShadowConfigBuilder {
            num_cascades: self.cascades,
            minimum_distance: 1.0,
            first_cascade_far_bound: self.reach_m.0,
            maximum_distance: self.reach_m.1,
            overlap_proportion: 0.15,
        }
        .build()
    }
}

// ---------------------------------------------------------------------------------------
// In the options file
// ---------------------------------------------------------------------------------------

/// How the quality stands in `options.json`. Builds before Ultra Low drop the whole file over a
/// name they do not know, so it is written as their lowest, with a mark of its own beside it.
pub(crate) mod quality_on_file {
    use super::*;

    #[derive(Serialize)]
    struct Written {
        graphics_quality: &'static str,
        ultra_low: bool,
    }

    #[derive(Deserialize)]
    struct Read {
        #[serde(default)]
        graphics_quality: serde_json::Value,
        #[serde(default)]
        ultra_low: serde_json::Value,
    }

    pub(crate) fn serialize<S: Serializer>(quality: &GraphicsQuality, s: S) -> Result<S::Ok, S::Error> {
        let name = match quality {
            GraphicsQuality::UltraLow | GraphicsQuality::Low => "Low",
            GraphicsQuality::Medium => "Medium",
            GraphicsQuality::High => "High",
        };
        Written { graphics_quality: name, ultra_low: *quality == GraphicsQuality::UltraLow }.serialize(s)
    }

    /// Anything odd costs the player this one choice and not the file.
    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<GraphicsQuality, D::Error> {
        let read = Read::deserialize(d)?;
        Ok(match (read.graphics_quality.as_str(), read.ultra_low.as_bool()) {
            (Some("Low"), Some(true)) | (Some("UltraLow"), _) => GraphicsQuality::UltraLow,
            (Some("Low"), _) => GraphicsQuality::Low,
            (Some("Medium"), _) => GraphicsQuality::Medium,
            _ => GraphicsQuality::default(),
        })
    }
}

/// A level set by hand, or `None` for "as the preset has it": what a file without the choice, or
/// with an odd one, means.
pub(crate) fn level_on_file<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DetailLevel>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(DetailLevel::ALL.into_iter().find(|l| value.as_str() == Some(l.label())))
}

/// Options → FPS Cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FpsCap {
    Fps30,
    Fps60,
    Fps120,
    /// As fast as the monitor shows them.
    #[default]
    Unlimited,
}

impl FpsCap {
    pub const ALL: [FpsCap; 4] = [FpsCap::Fps30, FpsCap::Fps60, FpsCap::Fps120, FpsCap::Unlimited];

    pub fn label(self) -> &'static str {
        match self {
            FpsCap::Fps30 => "30",
            FpsCap::Fps60 => "60",
            FpsCap::Fps120 => "120",
            FpsCap::Unlimited => "Unlimited",
        }
    }

    /// The least time a frame takes.
    pub fn frame_time(self) -> Option<Duration> {
        let fps = match self {
            FpsCap::Fps30 => 30,
            FpsCap::Fps60 => 60,
            FpsCap::Fps120 => 120,
            FpsCap::Unlimited => return None,
        };
        Some(Duration::from_secs(1) / fps)
    }
}

/// The profile in force.
pub(crate) fn profile_of(options: Option<&GameOptions>) -> GraphicsProfile {
    let Some(options) = options else {
        return GraphicsQuality::High.profile();
    };
    let fx = options.effects_quality().profile();
    GraphicsProfile {
        shadows: options.shadows().sun_shadows(),
        puffs: fx.puffs,
        sprites: fx.sprites,
        debris: fx.debris,
        tread_marks: fx.tread_marks,
        burn_marks: fx.burn_marks,
        fire_lights: fx.fire_lights,
        ..options.graphics_quality.profile()
    }
}

// ---------------------------------------------------------------------------------------
// Textures
// ---------------------------------------------------------------------------------------

/// A [`TextureStore`] that cuts every texture to the profile's size on its way to `inner`.
pub(crate) struct CappedTextures<S> {
    pub inner: S,
    pub max_px: Option<u32>,
}

impl<S: TextureStore> TextureStore for CappedTextures<S> {
    fn put(&mut self, mut image: Image) -> Handle<Image> {
        if let Some(max) = self.max_px {
            cap_texture(&mut image, max);
        }
        self.inner.put(image)
    }

    fn finish(&self) -> Finish {
        Finish { max_px: self.max_px, ..self.inner.finish() }
    }
}

/// Cuts a mip-mapped picture, or every layer of an array of them, down to `max_px` by leaving
/// the largest levels out. Those without smaller levels stay as they are.
pub(crate) fn cap_texture(image: &mut Image, max_px: u32) {
    crate::props::drop_top_mips(image, max_px);
}

// ---------------------------------------------------------------------------------------
// Shadows
// ---------------------------------------------------------------------------------------

/// Side of the sun's shadow map while there are none: Bevy keeps one whatever the lights say.
const NO_SHADOW_MAP_PX: usize = 16;

/// Sun shadows on, off or coarser, as the options have them.
#[allow(clippy::type_complexity)]
pub(crate) fn apply_shadow_quality(
    options: Option<Res<GameOptions>>,
    map: Option<ResMut<DirectionalLightShadowMap>>,
    mut suns: Query<(&mut DirectionalLight, &mut Transform, Option<&mut CascadeShadowConfig>), Without<SoldierFillLight>>,
) {
    let want = profile_of(options.as_deref()).shadows;
    let px = want.map_or(NO_SHADOW_MAP_PX, |s| s.map_px);
    if let Some(mut map) = map
        && map.size != px
    {
        map.size = px;
    }
    for (mut light, mut tf, cascades) in &mut suns {
        if light.shadow_maps_enabled != want.is_some() {
            light.shadow_maps_enabled = want.is_some();
            // `sky_ibl::calibrate_sun_shadows` sets the bias of a sun that moved while it was off.
            tf.set_changed();
        }
        if let (Some(want), Some(mut cascades)) = (want.map(SunShadows::cascades), cascades)
            && cascades.bounds != want.bounds
        {
            *cascades = want;
        }
    }
}

/// The glow round bright things goes with the preset. [`crate::sky_ibl`] puts the map's on the
/// camera at each load.
#[allow(clippy::type_complexity)]
pub(crate) fn apply_bloom(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    sky: Option<Res<MapSkyIbl>>,
    cameras: Query<(Entity, Has<Bloom>), (With<RtsCamera>, With<Camera3d>)>,
) {
    let Some(sky) = sky else { return };
    let want = profile_of(options.as_deref()).bloom.then(|| sky.0.bloom()).flatten();
    for (camera, has) in &cameras {
        match &want {
            Some(bloom) if !has => {
                commands.entity(camera).insert(bloom.clone());
            }
            None if has => {
                commands.entity(camera).remove::<Bloom>();
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------------------
// Particles
// ---------------------------------------------------------------------------------------

/// The light of a burning house or tank. Below Medium only the nearest few are lit.
#[derive(Component)]
pub(crate) struct FireLight;

/// Lights the fires nearest to what the camera looks at, as many as the profile has. The flames
/// themselves are drawn all the same.
fn light_the_nearest_fires(
    options: Option<Res<GameOptions>>,
    cameras: Query<&RtsCamera>,
    mut fires: Query<(Entity, &Transform, &mut Visibility), With<FireLight>>,
) {
    let most = profile_of(options.as_deref()).fire_lights;
    let lit: Option<Vec<Entity>> = most.map(|most| {
        let focus = cameras.iter().next().map_or(Vec3::ZERO, |camera| camera.focus);
        let mut by_way: Vec<_> = fires.iter().map(|(e, at, _)| (at.translation.distance_squared(focus), e)).collect();
        by_way.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        by_way.into_iter().take(most).map(|(_, e)| e).collect()
    });
    for (fire, _, mut shown) in &mut fires {
        let on = lit.as_ref().is_none_or(|lit| lit.contains(&fire));
        shown.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// Flying stones have no shadow of their own below High.
fn debris_without_shadows(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    new: Query<Entity, (Added<DebrisChunk>, Without<NotShadowCaster>)>,
) {
    if options.is_some_and(|o| o.shadows() < DetailLevel::High) {
        new.iter().for_each(|stone| {
            commands.entity(stone).insert(NotShadowCaster);
        });
    }
}

/// The entities over `cap`, those nearest the end of their life first: they are almost gone
/// already, so taking them early does not show.
pub(crate) fn over_cap(mut alive: Vec<(Entity, f32)>, cap: usize) -> Vec<Entity> {
    if alive.len() <= cap {
        return Vec::new();
    }
    let extra = alive.len() - cap;
    alive.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    alive.into_iter().take(extra).map(|(e, _)| e).collect()
}

/// Hold the effects in the air to the profile's numbers, however heavy the barrage.
pub(crate) fn cap_particles(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    puffs: Query<(Entity, &VolumetricPuff)>,
    sprites: Query<(Entity, &ExplosionFxSprite)>,
    sparks: Query<(Entity, &CombatVfxParticle)>,
    stones: Query<(Entity, &DebrisChunk)>,
    vfx: Option<ResMut<CombatVfxState>>,
) {
    let profile = profile_of(options.as_deref());
    let mut gone = Vec::new();
    if let Some(mut vfx) = vfx.filter(|v| v.burn_marks.len() > profile.burn_marks) {
        let extra = vfx.burn_marks.len() - profile.burn_marks;
        gone.extend(vfx.burn_marks.drain(..extra));
    }
    if let Some(cap) = profile.puffs.filter(|c| puffs.iter().len() > *c) {
        gone.extend(over_cap(puffs.iter().map(|(e, p)| (e, p.age / p.spec.max_age.max(0.01))).collect(), cap));
    }
    if let Some(cap) = profile.sprites.filter(|c| sprites.iter().len() > *c) {
        gone.extend(over_cap(sprites.iter().map(|(e, s)| (e, s.age / s.life.max(0.01))).collect(), cap));
    }
    if let Some(cap) = profile.debris.filter(|c| sparks.iter().len() + stones.iter().len() > *c) {
        let sparks = sparks.iter().map(|(e, p)| (e, p.age / p.max_age.max(0.01)));
        // A stone's `ttl` runs down from two seconds or so.
        let stones = stones.iter().map(|(e, s)| (e, 1.0 - s.ttl / 2.6));
        gone.extend(over_cap(sparks.chain(stones).collect(), cap));
    }
    for e in gone {
        if let Ok(mut e) = commands.get_entity(e) {
            e.despawn();
        }
    }
}

// ---------------------------------------------------------------------------------------
// The frame cap
// ---------------------------------------------------------------------------------------

/// Sleeping may overshoot by about this much; the rest of the wait is spun.
const SLEEP_SLACK: Duration = Duration::from_micros(1500);

/// When the next frame is due after one that was due at `due` and is done at `now`: a steady
/// beat, begun anew after a frame that took too long rather than hurried to catch up.
pub(crate) fn next_due(due: Option<Instant>, now: Instant, frame: Duration) -> Instant {
    match due {
        Some(d) if d + frame > now => d + frame,
        _ => now,
    }
}

/// Wait out the rest of the frame. Runs last in the frame.
pub(crate) fn limit_frame_rate(options: Option<Res<GameOptions>>, mut due: Local<Option<Instant>>) {
    let Some(frame) = options.as_deref().and_then(|o| o.fps_cap.frame_time()) else {
        *due = None;
        return;
    };
    let at = next_due(*due, Instant::now(), frame);
    if let Some(left) = at.checked_duration_since(Instant::now()).and_then(|l| l.checked_sub(SLEEP_SLACK)) {
        std::thread::sleep(left);
    }
    while Instant::now() < at {
        std::hint::spin_loop();
    }
    *due = Some(at);
}

/// The presets' own systems.
pub(crate) struct GraphicsPresetsPlugin {
    /// `false` for benchmarks and captures, which run as fast as they can.
    pub limit_frames: bool,
}

impl Plugin for GraphicsPresetsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (apply_shadow_quality, apply_bloom, crate::ambient_occlusion::apply_ambient_occlusion, crate::bevy_slips::correct_the_shaders),
        )
            .add_systems(Update, (light_the_nearest_fires, debris_without_shadows, crate::plain_ground::choose_the_ground))
            .add_systems(Last, cap_particles);
        if self.limit_frames {
            app.add_systems(Last, limit_frame_rate.after(cap_particles));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::{MipMode, prop_linear_image};

    fn with(quality: GraphicsQuality) -> GameOptions {
        GameOptions { graphics_quality: quality, ..default() }
    }

    /// Low lights two fires of three, the nearest, Ultra Low none, and High all of them again.
    #[test]
    fn the_nearest_fires_are_lit() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.spawn(RtsCamera {
            focus: Vec3::new(50.0, 0.0, 0.0),
            distance: 40.0,
            yaw: 0.0,
            pitch: 0.8,
            bounds_half_x: 200.0,
            bounds_half_z: 200.0,
            base_elevation: 0.0,
        });
        let fires = [0.0, 40.0, 70.0]
            .map(|x| world.spawn((FireLight, Transform::from_xyz(x, 0.0, 0.0), Visibility::Inherited)).id());
        for (quality, lit) in [
            (GraphicsQuality::Low, [false, true, true]),
            (GraphicsQuality::UltraLow, [false; 3]),
            (GraphicsQuality::High, [true; 3]),
        ] {
            world.insert_resource(with(quality));
            world.run_system_once(light_the_nearest_fires).unwrap();
            assert_eq!(fires.map(|f| *world.get::<Visibility>(f).unwrap() != Visibility::Hidden), lit, "{quality:?}");
        }
    }

    #[test]
    fn each_preset_asks_for_less_than_the_next() {
        let all = GraphicsQuality::ALL.map(GraphicsQuality::profile);
        let [ultra, low, _, high] = all;
        assert_eq!((ultra.texture_px, low.texture_px), (Some(256), Some(512)));
        // `None` is as much as there is.
        let most = |cap: Option<usize>| cap.unwrap_or(usize::MAX);
        let px = |cap: Option<u32>| cap.unwrap_or(u32::MAX);
        for [less, more] in all.array_windows() {
            assert!(px(less.texture_px) < px(more.texture_px) && px(less.ground_px) <= px(more.ground_px));
            assert!(less.yard_texels_per_m.0 < more.yard_texels_per_m.0 && less.yard_texels_per_m.1 < more.yard_texels_per_m.1);
            assert!(most(less.puffs) < most(more.puffs) && most(less.sprites) < most(more.sprites));
            assert!(most(less.debris) < most(more.debris) && most(less.fire_lights) <= most(more.fire_lights));
            assert!(less.tread_marks < more.tread_marks && less.burn_marks < more.burn_marks);
            assert!(less.clutter <= more.clutter && less.minimap_px <= more.minimap_px);
        }
        assert!(all.iter().all(|p| p.minimap_px >= 256));
        for cheap in [ultra, low] {
            assert_eq!((cheap.shadows, cheap.bloom, cheap.smoothing), (None, false, Smoothing::Picture));
        }
        // High is the game as it was.
        assert_eq!((high.texture_px, high.ground_px, high.puffs, high.sprites, high.debris), (None, None, None, None, None));
        assert_eq!((high.clutter, high.bloom, high.smoothing, high.fire_lights), (1.0, true, Smoothing::Samples, None));
        let sun = high.shadows.unwrap();
        assert_eq!((sun.map_px, sun.cascades, sun.reach_m), (2048, 3, (42.0, 145.0)));
        assert_eq!(GameOptions::default().graphics_quality, GraphicsQuality::High);
        assert_eq!(GameOptions::default().fps_cap, FpsCap::Unlimited);
        assert_eq!(profile_of(Some(&GameOptions::default())), high);
        assert_eq!(profile_of(None), high);
    }

    /// Shadows, weather and smoke set by hand stand over the preset, and the rest of it stays.
    #[test]
    fn a_level_set_by_hand_changes_that_and_nothing_else() {
        let low = with(GraphicsQuality::Low);
        let shaded = GameOptions { shadow_level: Some(DetailLevel::Low), ..low.clone() };
        let (plain, got) = (profile_of(Some(&low)), profile_of(Some(&shaded)));
        assert_eq!(got.shadows.map(|s| s.cascades), Some(1));
        assert_eq!(GraphicsProfile { shadows: None, ..got }, plain);
        let smoky = GameOptions { effects_level: Some(DetailLevel::High), ..low };
        let got = profile_of(Some(&smoky));
        assert_eq!((got.puffs, got.sprites, got.debris), (None, None, None));
        assert_eq!((got.texture_px, got.shadows, got.minimap_px), (plain.texture_px, None, plain.minimap_px));
    }

    #[test]
    fn textures_are_cut_to_the_cap_on_their_way_to_the_card() {
        let picture = |w: u32, h: u32| prop_linear_image(w, h, vec![90; (w * h * 4) as usize], MipMode::Color);
        for (cap, want) in [(Some(512), UVec2::new(512, 256)), (Some(1024), UVec2::new(1024, 512)), (None, UVec2::new(2048, 1024))] {
            let mut images = Assets::<Image>::default();
            let full = picture(2048, 1024);
            let levels = full.texture_descriptor.mip_level_count;
            let mut store = CappedTextures { inner: std::mem::take(&mut images), max_px: cap };
            let handle = store.put(full);
            let got = store.inner.get(&handle).unwrap();
            assert_eq!(got.size(), want);
            let dropped = (2048 / want.x).ilog2();
            assert_eq!(got.texture_descriptor.mip_level_count, levels - dropped);
            // Every level that is left is still there, whole.
            let mut bytes = 0;
            let (mut w, mut h) = (want.x, want.y);
            for _ in 0..got.texture_descriptor.mip_level_count {
                bytes += (w * h * 4) as usize;
                (w, h) = ((w / 2).max(1), (h / 2).max(1));
            }
            assert_eq!(crate::engine_helpers::pixels(got).len(), bytes);
        }
    }

    #[test]
    fn low_turns_the_suns_shadows_off_and_high_brings_them_back() {
        let mut app = App::new();
        app.insert_resource(with(GraphicsQuality::Low))
            .insert_resource(DirectionalLightShadowMap { size: 2048 })
            .add_systems(Update, apply_shadow_quality);
        let sun = app.world_mut().spawn((DirectionalLight { shadow_maps_enabled: true, ..default() }, Transform::default())).id();
        let fill = app
            .world_mut()
            .spawn((DirectionalLight { shadow_maps_enabled: false, ..default() }, Transform::default(), SoldierFillLight))
            .id();
        let on = |app: &App, e| app.world().get::<DirectionalLight>(e).unwrap().shadow_maps_enabled;
        app.update();
        assert!(!on(&app, sun) && !on(&app, fill));
        let size = |app: &App| app.world().resource::<DirectionalLightShadowMap>().size;
        assert_eq!(size(&app), NO_SHADOW_MAP_PX, "nothing is kept for shadows nobody draws");
        for (quality, px, cascades) in [(GraphicsQuality::Medium, 1024, 2), (GraphicsQuality::High, 2048, 3)] {
            app.insert_resource(with(quality));
            app.update();
            assert_eq!(app.world().get::<CascadeShadowConfig>(sun).unwrap().bounds.len(), cascades);
            assert!(on(&app, sun) && !on(&app, fill), "{quality:?}: only the sun casts shadows");
            assert_eq!(size(&app), px);
        }
    }

    #[test]
    fn a_barrage_on_low_keeps_the_newest_effects_and_drops_the_nearly_faded_ones() {
        let mut app = App::new();
        app.insert_resource(with(GraphicsQuality::Low)).add_systems(Last, cap_particles);
        let cap = GraphicsQuality::Low.profile().debris.unwrap();
        let stone = |ttl: f32| DebrisChunk { vel: Vec3::ZERO, spin: Vec3::ZERO, ttl };
        let old: Vec<_> = (0..cap).map(|_| app.world_mut().spawn(stone(0.2)).id()).collect();
        let new: Vec<_> = (0..25).map(|_| app.world_mut().spawn(stone(2.4)).id()).collect();
        app.update();
        let left = |app: &App, ids: &[Entity]| ids.iter().filter(|e| app.world().get_entity(**e).is_ok()).count();
        assert_eq!(left(&app, &new), 25);
        assert_eq!(left(&app, &old), cap - 25);
        // High has no cap.
        app.insert_resource(with(GraphicsQuality::High));
        app.world_mut().spawn_batch((0..400).map(move |_| stone(1.0)));
        app.update();
        assert_eq!(app.world_mut().query::<&DebrisChunk>().iter(app.world()).count(), cap + 400);
    }

    #[test]
    fn the_frame_cap_keeps_a_steady_beat_and_never_hurries_to_catch_up() {
        assert_eq!(FpsCap::Unlimited.frame_time(), None);
        let frame = FpsCap::Fps60.frame_time().unwrap();
        assert!((frame.as_secs_f64() - 1.0 / 60.0).abs() < 1e-6);
        let t0 = Instant::now();
        assert_eq!(next_due(None, t0, frame), t0, "the first frame waits for nothing");
        assert_eq!(next_due(Some(t0), t0 + frame / 4, frame), t0 + frame);
        let late = t0 + frame * 5;
        assert_eq!(next_due(Some(t0), late, frame), late, "a hitch is not made up for");
        // And for real: 13 frames at 120 a second are 12 waits of 8.3 ms.
        let mut app = App::new();
        app.insert_resource(GameOptions { fps_cap: FpsCap::Fps120, ..default() }).add_systems(Last, limit_frame_rate);
        let start = Instant::now();
        for _ in 0..13 {
            app.update();
        }
        assert!(start.elapsed() >= Duration::from_millis(99), "{:?}", start.elapsed());
    }
}
