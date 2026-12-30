//! Options → Graphics Quality and FPS Cap: what a slow computer can leave out.
//!
//! `High` is the game as it always looked. `Medium` halves the biggest textures and the sun's
//! shadow map, `Low / Performance` caps textures at 512 px, draws no sun shadows, lets fewer
//! puffs, sparks and flying stones be in the air at once and keeps tread marks for a shorter
//! stretch. Nothing here touches the simulation or what a player can see of the enemy.
//!
//! Shadows, particles, marks, the minimap and the frame cap follow the option at once. Textures are cut as
//! they are put on the card: a map's at its next load, the units' when the game starts.

use std::time::{Duration, Instant};

use bevy::light::DirectionalLightShadowMap;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::lobby::GameOptions;
use crate::sky_ibl::SoldierFillLight;
use crate::texture_upload::TextureStore;
use crate::{CombatVfxParticle, CombatVfxState, DebrisChunk, VolumetricPuff, battle_fx::ExplosionFxSprite};

/// Options → Graphics Quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GraphicsQuality {
    Low,
    Medium,
    #[default]
    High,
}

/// What one quality level draws. `None` is "as much as there is".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsProfile {
    /// Longest side of a prop, building or unit texture (px).
    pub texture_px: Option<u32>,
    /// Side of the sun's shadow map (px); `None` draws no sun shadows.
    pub shadow_map_px: Option<usize>,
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
    /// Side of the minimap's texture (px).
    pub minimap_px: usize,
}

impl GraphicsQuality {
    pub const ALL: [GraphicsQuality; 3] = [GraphicsQuality::Low, GraphicsQuality::Medium, GraphicsQuality::High];

    pub fn label(self) -> &'static str {
        match self {
            GraphicsQuality::Low => "Low / Performance",
            GraphicsQuality::Medium => "Medium",
            GraphicsQuality::High => "High",
        }
    }

    pub fn profile(self) -> GraphicsProfile {
        match self {
            GraphicsQuality::Low => GraphicsProfile {
                texture_px: Some(512),
                shadow_map_px: None,
                puffs: Some(140),
                sprites: Some(120),
                debris: Some(60),
                tread_marks: 120,
                burn_marks: 12,
                minimap_px: 256,
            },
            GraphicsQuality::Medium => GraphicsProfile {
                texture_px: Some(1024),
                shadow_map_px: Some(1024),
                puffs: Some(420),
                sprites: Some(360),
                debris: Some(220),
                tread_marks: 300,
                burn_marks: 30,
                minimap_px: 512,
            },
            GraphicsQuality::High => GraphicsProfile {
                texture_px: None,
                shadow_map_px: Some(2048),
                puffs: None,
                sprites: None,
                debris: None,
                tread_marks: crate::MAX_TRACK_SEGMENTS,
                burn_marks: crate::MAX_ARTILLERY_SCORCHES,
                minimap_px: 1024,
            },
        }
    }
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
    options.map_or(GraphicsQuality::High, |o| o.graphics_quality).profile()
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
}

/// Cuts a plain mip-mapped picture down to `max_px` by leaving its largest levels out. Layered
/// textures and those without smaller levels stay as they are.
pub(crate) fn cap_texture(image: &mut Image, max_px: u32) {
    if image.texture_descriptor.size.depth_or_array_layers == 1 {
        crate::props::drop_top_mips(image, max_px);
    }
}

// ---------------------------------------------------------------------------------------
// Shadows
// ---------------------------------------------------------------------------------------

/// Sun shadows on, off or coarser, as the profile has them.
#[allow(clippy::type_complexity)]
pub(crate) fn apply_shadow_quality(
    options: Option<Res<GameOptions>>,
    map: Option<ResMut<DirectionalLightShadowMap>>,
    mut suns: Query<(&mut DirectionalLight, &mut Transform), Without<SoldierFillLight>>,
) {
    let want = profile_of(options.as_deref()).shadow_map_px;
    if let (Some(px), Some(mut map)) = (want, map)
        && map.size != px
    {
        map.size = px;
    }
    for (mut light, mut tf) in &mut suns {
        if light.shadow_maps_enabled != want.is_some() {
            light.shadow_maps_enabled = want.is_some();
            // `sky_ibl::calibrate_sun_shadows` sets the bias of a sun that moved while it was off.
            tf.set_changed();
        }
    }
}

// ---------------------------------------------------------------------------------------
// Particles
// ---------------------------------------------------------------------------------------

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
            (apply_shadow_quality, crate::ambient_occlusion::apply_ambient_occlusion, crate::ambient_occlusion::correct_the_shader),
        )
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

    #[test]
    fn low_asks_for_less_than_medium_and_medium_less_than_high() {
        let [low, mid, high] = GraphicsQuality::ALL.map(GraphicsQuality::profile);
        assert_eq!(low.texture_px, Some(512));
        assert!(low.shadow_map_px < mid.shadow_map_px && mid.shadow_map_px < high.shadow_map_px);
        assert!(low.puffs < mid.puffs && low.sprites < mid.sprites && low.debris < mid.debris);
        assert!(low.tread_marks < mid.tread_marks && mid.tread_marks < high.tread_marks);
        // High is the game as it was.
        assert_eq!((high.texture_px, high.puffs, high.sprites, high.debris), (None, None, None, None));
        assert_eq!(high.shadow_map_px, Some(2048));
        assert_eq!(GameOptions::default().graphics_quality, GraphicsQuality::High);
        assert_eq!(GameOptions::default().fps_cap, FpsCap::Unlimited);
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
        for (quality, px) in [(GraphicsQuality::Medium, 1024), (GraphicsQuality::High, 2048)] {
            app.insert_resource(with(quality));
            app.update();
            assert!(on(&app, sun) && !on(&app, fill), "{quality:?}: only the sun casts shadows");
            assert_eq!(app.world().resource::<DirectionalLightShadowMap>().size, px);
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
