//! Where the battle is heard from, frame by frame: positional sounds follow the camera as
//! it turns and moves, distant ones lose their treble, and a barrage stays inside a budget
//! of voices and headroom.
//!
//! `audio.rs` works out a sound's gain and pan once, as it starts ([`crate::audio::CameraEar`]).
//! The systems here run just before Bevy starts new sounds, so all they do reaches a sound
//! before its first sample.

use std::collections::HashMap;
use std::f32::consts::TAU;

use bevy::audio::{
    AddAudioSource, AudioSinkPlayback, ChannelCount, Decodable, PlaybackMode, Sample, SampleRate, Source, Volume,
};
use bevy::prelude::*;

use crate::GameOptions;
use crate::audio::{AudioBus, CameraEar, SpatialEmitter, level_flat_sounds, spatial_compensation, spatial_emitter_pos};
use crate::camera::{DEFAULT_CAMERA_DISTANCE, RtsCamera};
use crate::graphics_presets::GraphicsQuality;

pub(crate) struct SpatialAudioPlugin;

impl Plugin for SpatialAudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<MuffledSource>()
            .init_resource::<MuffledClips>()
            .init_resource::<MixHeadroom>()
            .add_systems(
                PostUpdate,
                (hold_voice_budget, muffle_distant_sounds, follow_the_camera, level_flat_sounds)
                    .chain()
                    .before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

/// Where a sound is heard from: its pan, -1 (left ear) to 1 (right ear), and its place on
/// the map when it has one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Bearing {
    pub pan: f32,
    pub at: Option<Vec2>,
}

/// A pan with no place: it stays where it is put.
impl From<f32> for Bearing {
    fn from(pan: f32) -> Self {
        Self { pan, at: None }
    }
}

// ---------------------------------------------------------------------------------------
// Voices and headroom
// ---------------------------------------------------------------------------------------

/// Positional sounds playing at once.
pub(crate) fn voice_budget(quality: GraphicsQuality) -> usize {
    match quality {
        GraphicsQuality::UltraLow => 16,
        GraphicsQuality::Low => 20,
        GraphicsQuality::Medium => 32,
        GraphicsQuality::High => 48,
    }
}

/// A sound already playing outranks a new one this much (gain) louder: cutting it is heard.
const PLAYING_BONUS: f32 = 0.05;

/// Which of `voices` (gain, already playing) to drop to stay inside `budget`: the quietest.
pub(crate) fn voices_to_drop(voices: &[(f32, bool)], budget: usize) -> Vec<usize> {
    if voices.len() <= budget {
        return Vec::new();
    }
    let rank = |i: usize| voices[i].0 + if voices[i].1 { PLAYING_BONUS } else { 0.0 };
    let mut order: Vec<usize> = (0..voices.len()).collect();
    order.sort_by(|&a, &b| rank(b).total_cmp(&rank(a)));
    order.split_off(budget)
}

/// Sum of squared gains the positional mix may reach before it is turned down. Unrelated
/// sounds add up by power; past this their peaks clip at the output.
const HEADROOM_ENERGY: f32 = 2.0;
/// How fast (share per second) the mix comes back up once the barrage thins out.
const HEADROOM_RELEASE_PER_SEC: f32 = 1.2;

/// How far the positional mix is turned down for headroom; 1 is not at all.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct MixHeadroom(pub f32);

impl Default for MixHeadroom {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The turn-down that keeps sounds of these gains inside [`HEADROOM_ENERGY`].
pub(crate) fn headroom_for(gains: impl Iterator<Item = f32>) -> f32 {
    let energy: f32 = gains.map(|g| g * g).sum();
    if energy > HEADROOM_ENERGY { (HEADROOM_ENERGY / energy).sqrt() } else { 1.0 }
}

/// Down at once, so the first blast of a salvo does not clip; up again slowly.
pub(crate) fn ease_headroom(now: f32, want: f32, dt: f32) -> f32 {
    want.min(now + HEADROOM_RELEASE_PER_SEC * dt.max(0.0))
}

fn hold_voice_budget(
    mut commands: Commands,
    time: Res<Time>,
    options: Option<Res<GameOptions>>,
    mut headroom: ResMut<MixHeadroom>,
    voices: Query<(Entity, &SpatialEmitter, Has<SpatialAudioSink>)>,
) {
    let quality = options.map_or(GraphicsQuality::High, |o| o.graphics_quality);
    let mut live: Vec<(Entity, f32, bool)> = voices.iter().map(|(e, s, on)| (e, s.gain, on)).collect();
    let ranked: Vec<(f32, bool)> = live.iter().map(|&(_, gain, on)| (gain, on)).collect();
    let mut drop = voices_to_drop(&ranked, voice_budget(quality));
    drop.sort_unstable();
    for i in drop.into_iter().rev() {
        commands.entity(live.swap_remove(i).0).despawn();
    }
    let want = headroom_for(live.iter().map(|&(_, gain, _)| gain));
    let next = ease_headroom(headroom.0, want, time.delta_secs());
    if next != headroom.0 {
        headroom.0 = next;
    }
}

// ---------------------------------------------------------------------------------------
// Distance takes the treble
// ---------------------------------------------------------------------------------------

/// From this far (m) a sound is muffled, and its low-pass corner (Hz).
const MUFFLE_RUNGS: [(f32, f32); 3] = [(55.0, 5200.0), (90.0, 2600.0), (130.0, 1400.0)];
/// A camera pulled back beyond its usual height counts as this share of it farther away.
const HEIGHT_MUFFLE_SHARE: f32 = 0.5;

/// Which of the [`MUFFLE_RUNGS`] a sound `distance` m from the focus is heard through.
pub(crate) fn muffle_rung(distance: f32, zoom: f32) -> Option<usize> {
    let far = distance + HEIGHT_MUFFLE_SHARE * (zoom - DEFAULT_CAMERA_DISTANCE).max(0.0);
    MUFFLE_RUNGS.iter().rposition(|&(from, _)| far >= from)
}

/// A clip heard through the air between: its samples pass two one-pole low-pass filters.
#[derive(Asset, TypePath, Clone)]
pub(crate) struct MuffledSource {
    clip: AudioSource,
    corner_hz: f32,
}

pub(crate) struct MuffledDecoder<S> {
    inner: S,
    /// How much of the way to each new sample a filter moves.
    step: f32,
    poles: Vec<[f32; 2]>,
    channel: usize,
}

impl<S: Source> MuffledDecoder<S> {
    fn new(inner: S, corner_hz: f32) -> Self {
        let rate = inner.sample_rate().get() as f32;
        let poles = vec![[0.0; 2]; usize::from(inner.channels().get())];
        Self { step: 1.0 - (-TAU * corner_hz / rate).exp(), inner, poles, channel: 0 }
    }
}

impl<S: Source> Iterator for MuffledDecoder<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let mut v = self.inner.next()?;
        for pole in &mut self.poles[self.channel] {
            *pole += self.step * (v - *pole);
            v = *pole;
        }
        self.channel = (self.channel + 1) % self.poles.len();
        Some(v)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<S: Source> Source for MuffledDecoder<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        self.inner.total_duration()
    }
}

impl Decodable for MuffledSource {
    type Decoder = MuffledDecoder<<AudioSource as Decodable>::Decoder>;

    fn decoder(&self) -> Self::Decoder {
        MuffledDecoder::new(self.clip.decoder(), self.corner_hz)
    }
}

/// The muffled takes made so far. They share their clip's bytes, so each costs a few words.
#[derive(Resource, Default)]
struct MuffledClips(HashMap<(AssetId<AudioSource>, usize), Handle<MuffledSource>>);

fn muffle_distant_sounds(
    mut commands: Commands,
    cameras: Query<&RtsCamera>,
    clips: Option<Res<Assets<AudioSource>>>,
    mut muffled: ResMut<Assets<MuffledSource>>,
    mut made: ResMut<MuffledClips>,
    fresh: Query<(Entity, &SpatialEmitter, &AudioPlayer), Added<SpatialEmitter>>,
) {
    let (Ok(camera), Some(clips)) = (cameras.single(), clips) else {
        return;
    };
    let ear = CameraEar::from_camera(camera);
    for (entity, emitter, player) in &fresh {
        let Some(rung) = emitter.at.and_then(|at| muffle_rung(ear.distance(at.x, at.y), ear.zoom)) else {
            continue;
        };
        let Some(clip) = clips.get(&player.0) else {
            continue;
        };
        let handle = made
            .0
            .entry((player.0.id(), rung))
            .or_insert_with(|| muffled.add(MuffledSource { clip: clip.clone(), corner_hz: MUFFLE_RUNGS[rung].1 }))
            .clone();
        // The hull may be gone by the time this applies: a dropped voice is no error.
        if let Ok(mut voice) = commands.get_entity(entity) {
            voice.remove::<AudioPlayer>().insert(AudioPlayer(handle));
        }
    }
}

// ---------------------------------------------------------------------------------------
// Following the camera
// ---------------------------------------------------------------------------------------

/// Turn every positional sound with the camera, and hold it at its mix gain times the
/// headroom, the SFX volume and the master volume: everything with a place is a sound effect.
fn follow_the_camera(
    cameras: Query<&RtsCamera>,
    headroom: Res<MixHeadroom>,
    master: Option<Res<GlobalVolume>>,
    options: Option<Res<GameOptions>>,
    mut voices: Query<(
        &mut SpatialEmitter,
        &mut Transform,
        &mut PlaybackSettings,
        Option<&mut SpatialAudioSink>,
    )>,
) {
    let ear = cameras.single().ok().map(CameraEar::from_camera);
    let master_level = master.as_ref().map_or(1.0, |m| m.volume.to_linear());
    let mix_moved = headroom.is_changed()
        || master.is_some_and(|m| m.is_changed())
        || options.as_ref().is_some_and(|o| o.is_changed());
    let sfx = options.map_or(1.0, |o| o.bus_volume(AudioBus::Sfx));
    for (mut emitter, mut place, mut settings, sink) in &mut voices {
        // A sound that swells or dies away has its gain set from outside.
        let mut moved = emitter.is_changed();
        if let (Some(ear), Some(at)) = (ear, emitter.at) {
            let pan = ear.pan(at.x, at.y);
            if (pan - emitter.pan).abs() > 1e-3 {
                emitter.pan = pan;
                place.translation = spatial_emitter_pos(pan);
                moved = true;
            }
        }
        let level = emitter.gain * spatial_compensation(emitter.pan) * headroom.0 * sfx;
        match sink {
            // Bevy applies the master volume as a sound starts, and only then.
            Some(mut sink) if moved || mix_moved => sink.set_volume(Volume::Linear(level * master_level)),
            Some(_) => {}
            None if matches!(settings.mode, PlaybackMode::Remove) => {}
            None => settings.volume = Volume::Linear(level),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_quietest_voices_are_dropped_and_low_spec_keeps_fewer() {
        assert!(voices_to_drop(&[(0.1, false); 20], voice_budget(GraphicsQuality::Low)).is_empty());
        let mut dropped = voices_to_drop(&[(0.9, false), (0.1, false), (0.5, true), (0.2, true)], 2);
        dropped.sort_unstable();
        assert_eq!(dropped, [1, 3]);
        // A sound that is playing survives a new one that is barely louder, not a louder one.
        assert_eq!(voices_to_drop(&[(0.50, true), (0.52, false)], 1), [1]);
        assert_eq!(voices_to_drop(&[(0.50, true), (0.90, false)], 1), [0]);
        assert!(voice_budget(GraphicsQuality::Low) < voice_budget(GraphicsQuality::Medium));
        assert!(voice_budget(GraphicsQuality::Medium) < voice_budget(GraphicsQuality::High));
    }

    #[test]
    fn a_barrage_is_turned_down_at_once_and_comes_back_slowly() {
        assert_eq!(headroom_for([0.8, 0.8].into_iter()), 1.0, "a duel is untouched");
        let barrage = headroom_for(std::iter::repeat_n(1.0, 32));
        assert!((barrage * barrage * 32.0 - HEADROOM_ENERGY).abs() < 1e-3);
        assert_eq!(ease_headroom(1.0, barrage, 0.016), barrage, "down at once");
        let back = ease_headroom(barrage, 1.0, 0.1);
        assert!(back > barrage && back < barrage + 0.2, "{back}");
        assert_eq!(ease_headroom(0.99, 1.0, 1.0), 1.0);
    }

    #[test]
    fn distance_and_height_muffle_and_a_close_blast_stays_crisp() {
        let z = DEFAULT_CAMERA_DISTANCE;
        assert_eq!(muffle_rung(20.0, z), None);
        assert_eq!(muffle_rung(60.0, z), Some(0));
        assert_eq!(muffle_rung(100.0, z), Some(1));
        assert_eq!(muffle_rung(300.0, z), Some(2));
        assert_eq!(muffle_rung(40.0, z + 40.0), Some(0), "from high up");
        assert_eq!(muffle_rung(20.0, 20.0), None);
        assert!(MUFFLE_RUNGS.is_sorted_by(|a, b| a.0 < b.0 && a.1 > b.1));
    }

    /// Interleaved stereo at 48 kHz: a tone on the left, silence on the right.
    struct Tone {
        hz: f32,
        i: u32,
    }

    impl Iterator for Tone {
        type Item = Sample;
        fn next(&mut self) -> Option<Sample> {
            let (frame, left) = (self.i / 2, self.i.is_multiple_of(2));
            self.i += 1;
            (frame < 9_600).then(|| {
                if left { (TAU * self.hz * frame as f32 / 48_000.0).sin() * 0.6 } else { 0.0 }
            })
        }
    }

    impl Source for Tone {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> ChannelCount {
            ChannelCount::new(2).unwrap()
        }
        fn sample_rate(&self) -> SampleRate {
            SampleRate::new(48_000).unwrap()
        }
        fn total_duration(&self) -> Option<std::time::Duration> {
            None
        }
    }

    #[test]
    fn the_low_pass_keeps_the_boom_cuts_the_crack_and_keeps_channels_apart() {
        let peak = |hz: f32| {
            let out: Vec<Sample> = MuffledDecoder::new(Tone { hz, i: 0 }, 1400.0).collect();
            assert_eq!(out.len(), 19_200);
            assert!(out.iter().skip(1).step_by(2).all(|&v| v == 0.0), "right stays silent");
            out[4_800..].iter().copied().fold(0.0, f32::max) / 0.6
        };
        assert!(peak(80.0) > 0.95, "boom {}", peak(80.0));
        assert!(peak(8_000.0) < 0.08, "crack {}", peak(8_000.0));
    }

    fn app() -> App {
        let camera = RtsCamera {
            focus: Vec3::ZERO,
            distance: DEFAULT_CAMERA_DISTANCE,
            yaw: 0.0,
            pitch: crate::camera::DEFAULT_CAMERA_PITCH,
            bounds_half_x: 400.0,
            bounds_half_z: 400.0,
            base_elevation: 0.0,
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<AudioSource>()
            .init_asset::<MuffledSource>()
            .init_resource::<MuffledClips>()
            .init_resource::<MixHeadroom>()
            .add_systems(Update, (hold_voice_budget, muffle_distant_sounds, follow_the_camera).chain());
        app.world_mut().spawn(camera);
        app
    }

    fn sound(app: &mut App, gain: f32, at: Option<Vec2>) -> Entity {
        let clip = app
            .world_mut()
            .resource_mut::<Assets<AudioSource>>()
            .add(AudioSource { bytes: crate::voice_alerts::warning_tone().into() });
        app.world_mut()
            .spawn((
                AudioPlayer::new(clip),
                PlaybackSettings::DESPAWN,
                Transform::default(),
                SpatialEmitter { gain, pan: 0.0, at },
            ))
            .id()
    }

    #[test]
    fn a_live_sound_crosses_the_stereo_field_as_the_camera_turns() {
        let mut app = app();
        // Yaw 0 looks north (-z): east is on the right.
        let east = sound(&mut app, 0.5, Some(Vec2::new(40.0, 0.0)));
        let fixed = sound(&mut app, 0.5, None);
        let turn = |app: &mut App, yaw: f32| {
            let mut q = app.world_mut().query::<&mut RtsCamera>();
            q.single_mut(app.world_mut()).unwrap().yaw = yaw;
            app.update();
            let w = app.world();
            assert_eq!(w.get::<SpatialEmitter>(fixed).unwrap().pan, 0.0);
            let e = w.get::<SpatialEmitter>(east).unwrap();
            assert_eq!(w.get::<Transform>(east).unwrap().translation, spatial_emitter_pos(e.pan));
            e.pan
        };
        let ahead = turn(&mut app, 0.0);
        let behind = turn(&mut app, std::f32::consts::PI);
        assert!(ahead > 0.9, "{ahead}");
        assert!(behind < -0.9, "{behind}");
        assert!(turn(&mut app, std::f32::consts::FRAC_PI_2).abs() < 0.05);
    }

    #[test]
    fn a_blast_follows_the_effects_slider_alone() {
        let mut app = app();
        let blast = sound(&mut app, 0.5, None);
        let level = |app: &mut App, options: GameOptions| {
            app.insert_resource(options);
            app.update();
            app.world().get::<PlaybackSettings>(blast).unwrap().volume.to_linear()
        };
        let full = level(&mut app, GameOptions::default());
        let half = level(&mut app, GameOptions { sfx_volume: 0.5, ..default() });
        assert!((half - full * 0.5).abs() < 1e-6, "{half} of {full}");
        assert_eq!(level(&mut app, GameOptions { music_volume: 0.0, voice_volume: 0.0, ..default() }), full);
        assert_eq!(level(&mut app, GameOptions { sfx_volume: 0.0, ..default() }), 0.0);
    }

    #[test]
    fn a_far_shell_is_swapped_for_its_muffled_take_and_a_storm_stays_in_budget() {
        let mut app = app();
        app.insert_resource(GameOptions { graphics_quality: GraphicsQuality::Low, ..default() });
        let near = sound(&mut app, 0.9, Some(Vec2::ZERO));
        let far = sound(&mut app, 0.9, Some(Vec2::new(400.0, 400.0)));
        for _ in 0..60 {
            sound(&mut app, 0.4, Some(Vec2::ZERO));
        }
        app.update();
        let w = app.world_mut();
        assert!(w.get::<AudioPlayer>(near).is_some());
        assert!(w.get::<AudioPlayer>(far).is_none());
        assert!(w.get::<AudioPlayer<MuffledSource>>(far).is_some());
        assert_eq!(w.query::<&SpatialEmitter>().iter(w).count(), voice_budget(GraphicsQuality::Low));
        assert!(w.resource::<MixHeadroom>().0 < 1.0);
        let level = w.get::<PlaybackSettings>(near).unwrap().volume.to_linear();
        assert!(level < 0.9 && level > 0.3, "{level}");
    }
}
