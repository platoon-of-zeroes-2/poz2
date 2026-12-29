//! The roar of a flamethrower: a burst as it lights, a bed that burns as long as the jet does,
//! and a fall as it is cut off.
//!
//! A burst of flame is one shot in the sim and up to six seconds of fire. It used to be one
//! retail loop played once: no ignition, silence before the jet was out, and a hard stop. The
//! Crocodile played only the hiss of its nozzle, and hand-held throwers had the vehicles' bank
//! and the KV-8 theirs. Retail's models name the sounds (`.rgo` to `.bsc`): every bank is two or
//! three loops at once, a random start clip, and whooshes over the top.
//!
//! The loops of a bank are laid over one another here into one seamless bed, so a jet costs one
//! voice, and that voice swells and falls with the jet ([`swell`]).

use super::*;
use poz2_sim::{SIM_DT, SquadId};

/// `data/sound/wav/weapons/<path>.smf`.
macro_rules! clips {
    ($($p:literal),+ $(,)?) => { &[$(concat!("data/sound/wav/weapons/", $p, ".smf")),+] };
}

/// What one retail flamethrower script plays.
struct FlameScript {
    sound: WeaponSound,
    /// Its loops and their share of the bed, the fullest first. The hiss of a nozzle is thin by
    /// itself and only edges the others.
    beds: &'static [(&'static str, f32)],
    starts: &'static [&'static str],
    sweeps: &'static [&'static str],
}

const VEHICLE_STARTS: &[&str] = clips![
    "flammenwerfer_flamethrower/flmnwrfr_start",
    "flammenwerfer_flamethrower/flmnwrfr_start_02",
    "flammenwerfer_flamethrower/flmnwrfr_start_03",
];
const VEHICLE_SWEEPS: &[&str] = clips![
    "flammenwerfer_flamethrower/flmnwrfr_whsh_01",
    "flammenwerfer_flamethrower/flmnwrfr_whsh_03",
    "flammenwerfer_flamethrower/flmnwrfr_whsh_05",
    "flammenwerfer_flamethrower/flmnwrfr_whsh_08",
];

const SCRIPTS: [FlameScript; 3] = [
    // `rok_2_flamethrower_fire.bsc`, `flamethrower_fire.bsc`, `aef_m2_flamethrower_fire.bsc`:
    // every pack on a man's back.
    FlameScript {
        sound: WeaponSound::FlamePack,
        beds: &[
            ("data/sound/wav/weapons/rok-2_flamethrower/flm_thrwr_lp_1_v1.smf", 1.0),
            ("data/sound/wav/weapons/rok-2_flamethrower/flm_thrwr_lp_2_v1.smf", 0.8),
            ("data/sound/wav/weapons/rok-2_flamethrower/flm_thrwr_lp_3_v1.smf", 0.6),
        ],
        starts: clips![
            "rok-2_flamethrower/flm_thrwr_strt_01",
            "rok-2_flamethrower/flm_thrwr_strt_02",
            "rok-2_flamethrower/flm_thrwr_strt_03",
        ],
        sweeps: clips![
            "rok-2_flamethrower/flm_thrwr_swts_01",
            "rok-2_flamethrower/flm_thrwr_swts_02",
            "rok-2_flamethrower/flm_thrwr_swts_04",
            "rok-2_flamethrower/flm_thrwr_swts_07",
        ],
    },
    // `halftrack_flamethrower_fire.bsc`: the halftrack, the Hetzer and the flame tanks.
    FlameScript {
        sound: WeaponSound::FlameVehicle,
        beds: &[
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/flmnwrfr_lp_1_v1.smf", 1.0),
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/flmnwrfr_lp_2_v1.smf", 0.8),
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/flmnwrfr_lp_3_v1.smf", 0.35),
        ],
        starts: VEHICLE_STARTS,
        sweeps: VEHICLE_SWEEPS,
    },
    // `uk_churchill_croc_flamethrower_fire.bsc`, `uk_univeral_wasp_flamethrower_fire.bsc`.
    FlameScript {
        sound: WeaponSound::FlameCroc,
        beds: &[
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/flmnwrfr_lp_1_v1.smf", 1.0),
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/flmnwrfr_lp_2_v1.smf", 0.8),
            ("data/sound/wav/weapons/flammenwerfer_flamethrower/croc_flmthwr_hi_pressure_lp_1.smf", 0.4),
        ],
        starts: VEHICLE_STARTS,
        sweeps: VEHICLE_SWEEPS,
    },
];

// ---------------------------------------------------------------------------------------
// The bed
// ---------------------------------------------------------------------------------------

/// Length of a bed (s): long enough that the ear does not catch it coming round again.
const BED_SECS: f32 = 7.0;
/// How long its end runs into its beginning (s).
const SEAM_SECS: f32 = 0.35;
/// Loudest sample of a bed: headroom for the start clip and the whooshes over it.
const BED_PEAK: f32 = 0.72;

/// `src` made to run round without a step: its last `seam` samples are faded into its first.
/// Noise that has nothing to do with itself adds up by power, so the fade does too.
fn close_loop(src: &[f32], seam: usize) -> Vec<f32> {
    let seam = seam.min(src.len() / 3);
    let round = src.len() - seam;
    (0..round)
        .map(|i| {
            if i >= seam {
                return src[i];
            }
            let u = (i as f32 + 0.5) / seam as f32 * std::f32::consts::FRAC_PI_2;
            src[i] * u.sin() + src[round + i] * u.cos()
        })
        .collect()
}

/// One seamless loop of `layers` (samples, share) at `rate`.
fn mix_bed(layers: &[(Vec<f32>, f32)], rate: u32) -> Vec<f32> {
    let seam = (SEAM_SECS * rate as f32) as usize;
    let len = (BED_SECS * rate as f32) as usize + seam;
    let mut sum = vec![0.0f32; len];
    for (samples, share) in layers {
        let rms = (samples.iter().map(|v| v * v).sum::<f32>() / samples.len().max(1) as f32).sqrt();
        if rms < 1.0e-5 || samples.len() < 64 {
            continue;
        }
        let round = close_loop(samples, seam);
        let gain = share / rms;
        for (out, v) in sum.iter_mut().zip(round.iter().cycle()) {
            *out += v * gain;
        }
    }
    let mut bed = close_loop(&sum, seam);
    let peak = bed.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    if peak > 0.0 {
        // The few highest peaks are rounded off, so that they do not hold the whole roar down.
        let drive = 1.5 / peak;
        bed.iter_mut().for_each(|v| *v = (*v * drive).tanh() / 1.5f32.tanh() * BED_PEAK);
    }
    bed
}

#[derive(Default)]
struct RawRoar {
    bed: Vec<Vec<u8>>,
    starts: Vec<Vec<u8>>,
    sweeps: Vec<Vec<u8>>,
}

/// The sounds of [`SCRIPTS`], ready for the mixer.
#[derive(Default)]
pub(super) struct RawFlameRoars([RawRoar; SCRIPTS.len()]);

impl RawFlameRoars {
    pub(super) fn load(vfs: &Vfs) -> Self {
        Self(std::array::from_fn(|i| {
            let script = &SCRIPTS[i];
            let mut rate = 0;
            let mut layers = Vec::new();
            for (path, share) in script.beds {
                let clip = read_listed_clips(vfs, &[path], 1).pop().and_then(|wav| pcm16_mono(&wav));
                if let Some((hz, samples)) = clip.filter(|c| rate == 0 || c.0 == rate) {
                    rate = hz;
                    layers.push((samples, *share));
                }
            }
            let bed = if layers.is_empty() { Vec::new() } else { vec![pcm16_wav(rate, mix_bed(&layers, rate).into_iter())] };
            RawRoar {
                bed,
                starts: read_listed_clips(vfs, script.starts, script.starts.len()),
                sweeps: read_listed_clips(vfs, script.sweeps, script.sweeps.len()),
            }
        }))
    }

    pub(super) fn clip_count(&self) -> usize {
        self.0.iter().map(|r| r.bed.len() + r.starts.len() + r.sweeps.len()).sum()
    }

    pub(super) fn upload(&mut self, up: &mut impl FnMut(&mut Vec<Vec<u8>>) -> Vec<Handle<AudioSource>>) -> FlameBank {
        FlameBank(
            self.0
                .each_mut()
                .map(|r| RoarClips { bed: up(&mut r.bed), starts: up(&mut r.starts), sweeps: up(&mut r.sweeps) }),
        )
    }
}

#[derive(Default)]
pub(super) struct RoarClips {
    pub(super) bed: Vec<Handle<AudioSource>>,
    starts: Vec<Handle<AudioSource>>,
    sweeps: Vec<Handle<AudioSource>>,
}

#[derive(Default)]
pub(super) struct FlameBank([RoarClips; SCRIPTS.len()]);

impl FlameBank {
    pub(super) fn clips(&self, sound: WeaponSound) -> Option<&RoarClips> {
        SCRIPTS.iter().position(|s| s.sound == sound).map(|i| &self.0[i])
    }
}

// ---------------------------------------------------------------------------------------
// The voices
// ---------------------------------------------------------------------------------------

/// Roars heard at once. More of them only grow louder and thicker, so the nearest speak for all.
pub(crate) const MAX_ROARS: usize = 4;
/// Seconds a roar takes to swell, and to die away.
const SWELL_SECS: f32 = 0.16;
const FALL_SECS: f32 = 0.55;
/// Where a roar begins: the start clip over it hides the step, and a voice from nothing would be
/// the first the voice budget drops.
const SWELL_FROM: f32 = 0.3;
/// Loudness of the start clip and of a whoosh against the bed.
const START_GAIN: f32 = 1.15;
const SWEEP_GAIN: f32 = 0.45;
/// Seconds between two whooshes of one jet.
const SWEEP_GAP_SECS: f32 = 2.6;
/// A match that has not moved for this long (s) stands still: a lost connection, a host's pause.
const STANDSTILL_SECS: f32 = 0.8;

/// Loudness (0..1) of a roar `dt` later: up quickly and evenly while it burns; once cut off, down
/// along a curve that starts gently and has no end to hear.
pub(crate) fn swell(level: f32, burning: bool, dt: f32) -> f32 {
    if burning {
        return (level + dt / SWELL_SECS).min(1.0);
    }
    let next = level * (-3.6 * dt / FALL_SECS).exp() - 0.02 * dt / FALL_SECS;
    if next < 0.012 { 0.0 } else { next }
}

/// A flamethrower that burns, as far as the ear is concerned.
#[derive(Debug, Clone)]
struct Roar {
    sound: WeaponSound,
    squad: Option<SquadId>,
    at: (f32, f32),
    /// The tick its burst is over.
    until: u64,
    lit: bool,
    /// Seconds to the next whoosh, and before a voice the budget dropped is tried again.
    sweep: f32,
    retry: f32,
}

#[derive(Default)]
pub(super) struct FlameEar {
    roars: HashMap<u32, Roar>,
    tick: u64,
    still: f32,
}

/// The voice of the roar of gun `key`.
#[derive(Component)]
pub(crate) struct RoarVoice {
    key: u32,
    level: f32,
}

/// `shot` opened a burst of flame: it roars until the burst is over.
pub(super) fn hear_flame(
    ear: &mut FlameEar,
    world: &SimWorld,
    shot: &ShotEvent,
    shot_idx: usize,
    squad: Option<SquadId>,
    key: u32,
    sound: WeaponSound,
) {
    let man = crate::infantry_flame_shooter(world, shot, shot_idx);
    let secs = squad.and_then(|id| crate::flame_streams::burst_secs(world, id, man.as_ref(), shot)).unwrap_or(1.0);
    let until = world.tick + (secs / SIM_DT).ceil() as u64;
    if let Some(roar) = ear.roars.get_mut(&key).filter(|r| r.until >= world.tick) {
        roar.until = roar.until.max(until);
        return;
    }
    ear.roars.insert(key, Roar { sound, squad, at: shot.from, until, lit: false, sweep: SWEEP_GAP_SECS, retry: 0.0 });
}

/// Plays, moves and lets go of the roars of every burning flamethrower.
#[allow(clippy::too_many_arguments)]
pub(crate) fn voice_flames(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    bank: Res<AudioBank>,
    mut director: ResMut<AudioDirector>,
    cam_q: Query<&RtsCamera>,
    mut voices: Query<(Entity, &mut RoarVoice, &mut SpatialEmitter)>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let world = &sim.world;
    let mut flames = std::mem::take(&mut director.flames);
    if world.tick < flames.tick || lobby.is_some_and(|l| l.hides_the_battlefield()) {
        flames.roars.clear();
    }
    flames.still = if flames.tick == world.tick { flames.still + dt } else { 0.0 };
    flames.tick = world.tick;
    let quiet = director.muted || sim.paused || flames.still > STANDSTILL_SECS;

    flames.roars.retain(|_, r| {
        let shooter = r.squad.map(|id| world.squads.get(&id).filter(|s| s.models > 0 && !s.retreating));
        if let Some(Some(s)) = shooter {
            r.at = (s.x, s.z);
        }
        r.retry -= dt;
        !matches!(shooter, Some(None)) && r.until > world.tick
    });
    let ear = cam_q.get_single().map_or_else(|_| CameraEar::at(Vec3::ZERO), CameraEar::from_camera);
    let range = WeaponFamily::Flame.range();
    let mut heard: Vec<(u32, Spot)> = flames
        .roars
        .iter()
        .map(|(key, r)| (*key, ear.locate(range, r.at.0, r.at.1)))
        .filter(|(_, spot)| !quiet && spot.gain > INAUDIBLE_GAIN)
        .collect();
    heard.sort_by(|a, b| b.1.gain.total_cmp(&a.1.gain).then(a.0.cmp(&b.0)));
    heard.truncate(MAX_ROARS);
    // Several at once share the loudness of a little over one.
    let gain = MIX_FLAME_GAIN * (heard.len().max(1) as f32).powf(-0.35);

    let mut voiced = HashSet::new();
    for (entity, mut voice, mut emitter) in &mut voices {
        let spot = heard.iter().find(|h| h.0 == voice.key).map(|h| h.1).filter(|_| voiced.insert(voice.key));
        voice.level = swell(voice.level, spot.is_some(), dt);
        if voice.level <= 0.0 {
            commands.entity(entity).despawn();
            continue;
        }
        // One that dies away stays where it burnt, as loud as it was there.
        let at = spot.map(|s| s.pan).or(emitter.at.map(|at| ear.bearing(at.x, at.y)));
        let near = spot.map_or_else(|| emitter.at.map_or(0.0, |at| ear.gain(range, at.x, at.y)), |s| s.gain);
        let want = gain * near * voice.level;
        if (want - emitter.gain).abs() > 0.002 || emitter.at != at.and_then(|b| b.at) {
            emitter.gain = want;
            emitter.at = at.and_then(|b| b.at);
        }
    }
    for (key, spot) in heard {
        let Some(roar) = flames.roars.get_mut(&key) else { continue };
        let Some(clips) = bank.flames.clips(roar.sound) else { continue };
        let loud = gain * spot.gain;
        if !roar.lit {
            roar.lit = true;
            let (start, sweep) = (director.pick(&clips.starts), director.pick(&clips.sweeps));
            play_at(&mut commands, start, (loud * START_GAIN).min(1.0), spot.pan);
            play_at(&mut commands, sweep, loud * SWEEP_GAIN, spot.pan);
        }
        roar.sweep -= dt;
        if roar.sweep <= 0.0 {
            roar.sweep = SWEEP_GAP_SECS;
            let sweep = director.pick(&clips.sweeps);
            play_at(&mut commands, sweep, loud * SWEEP_GAIN, spot.pan);
        }
        if !voiced.contains(&key)
            && roar.retry <= 0.0
            && let Some(bed) = director.pick(&clips.bed)
        {
            roar.retry = 1.0;
            commands.spawn((
                spatial_bundle(bed, loud * SWELL_FROM, spot.pan, PlaybackSettings::LOOP),
                RoarVoice { key, level: SWELL_FROM },
            ));
        }
    }
    director.flames = flames;
}

#[cfg(test)]
#[path = "flame_roar_tests.rs"]
mod tests;
