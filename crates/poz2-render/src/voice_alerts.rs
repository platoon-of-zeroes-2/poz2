//! Which tactical alerts are worth a word, and in what order.
//!
//! `audio.rs` turns the simulation's voice triggers into lines ([`TriggerRoute`]) and plays
//! them. Here is what decides between them: how urgent an alert is, whether the player can
//! see what it is about, and how long it is still news while another line is being spoken.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SimWorld, VoiceTriggerEvent};

use crate::audio::{
    CameraEar, TriggerKind, TriggerRoute, TriggerVoice, UNDER_FIRE_GLOBAL_SECS, VoiceLine,
    admit_under_fire, squad_speaker,
};
use crate::camera::{CAMERA_VFOV_DEG, DEFAULT_CAMERA_PITCH};

/// Where on the map `ev` happened. A refused order has no place.
pub(crate) fn event_place(ev: &VoiceTriggerEvent) -> Option<(f32, f32)> {
    use VoiceTriggerEvent as E;
    match ev {
        E::GrenadeIncoming { x, z, .. }
        | E::ModelLost { x, z, .. }
        | E::SquadWiped { x, z, .. }
        | E::VetGained { x, z, .. }
        | E::CaptureComplete { x, z, .. }
        | E::BuildingComplete { x, z, .. }
        | E::UpgradeComplete { x, z, .. }
        | E::VehicleCritical { x, z, .. }
        | E::RepairStarted { x, z, .. }
        | E::RepairComplete { x, z, .. }
        | E::EnemySpotted { x, z, .. }
        | E::EnemyKilled { x, z, .. }
        | E::GarrisonEnter { x, z, .. }
        | E::GarrisonExit { x, z, .. }
        | E::WeaponCaptured { x, z, .. } => Some((*x, *z)),
        E::ResourceDenied { .. } => None,
    }
}

/// Whether ground `(right, forward)` m from the camera's focus falls outside a 16:9 screen
/// at `zoom`. A wider screen shows more; it is warned as a 16:9 one is.
pub(crate) fn off_screen(local: Vec2, zoom: f32) -> bool {
    let (sin, cos) = DEFAULT_CAMERA_PITCH.sin_cos();
    let depth = local.y * cos + zoom;
    if depth <= 0.0 {
        return true;
    }
    let half_height = depth * (CAMERA_VFOV_DEG.to_radians() * 0.5).tan();
    (local.y * sin).abs() > half_height || local.x.abs() > half_height * (16.0 / 9.0)
}

// ---------------------------------------------------------------------------------------
// Waiting for a turn
// ---------------------------------------------------------------------------------------

/// Alerts waiting at once: more than this and the last would be old news.
const QUEUE_LEN: usize = 4;

/// Seconds an alert is still news when another line is being spoken. 0: now or never.
pub(crate) fn patience_secs(kind: TriggerKind) -> f32 {
    use TriggerKind as T;
    match kind {
        // The fuse is short: later the shout is for a grenade that has gone off.
        T::GrenadeIncoming => 1.0,
        T::ArtilleryIncoming | T::AirStrikeIncoming => 2.5,
        // Any longer and the tank is saved, or gone.
        T::VehicleCritical => 3.0,
        T::SquadWiped => 6.0,
        T::CaptureComplete | T::VetGained => 6.0,
        T::UpgradeComplete | T::BuildingComplete | T::WeaponCaptured => 8.0,
        T::RepairComplete => 4.0,
        T::EnemySpotted | T::EnemyKilled | T::ModelLost => 1.5,
        // An answer to what the player just did, or chatter.
        T::Popcap | T::ResourceDenied | T::RepairStarted | T::GarrisonEnter | T::GarrisonExit => 0.0,
    }
}

/// An alert on its way to being spoken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WaitingAlert {
    pub route: TriggerRoute,
    /// It happened where the player is not looking.
    unseen: bool,
    heard: f32,
}

impl WaitingAlert {
    /// Higher speaks first. What the player cannot see goes ahead of what they can, by one
    /// step of priority and a half.
    fn rank(&self) -> u8 {
        self.route.kind.priority() * 2 + if self.unseen { 3 } else { 0 }
    }

    fn stale(&self, clock: f32) -> bool {
        clock - self.heard > patience_secs(self.route.kind)
    }
}

#[derive(Default)]
pub(crate) struct AlertQueue(Vec<WaitingAlert>);

impl AlertQueue {
    /// Fresh news. It replaces an older alert of its kind that is still waiting.
    pub(crate) fn push(&mut self, route: TriggerRoute, unseen: bool, clock: f32) {
        self.0.retain(|w| w.route.kind != route.kind || w.heard == clock);
        self.0.push(WaitingAlert { route, unseen, heard: clock });
    }

    /// Everything still worth saying, the most pressing first. What is not spoken goes
    /// back with [`Self::put_back`].
    pub(crate) fn take(&mut self, clock: f32) -> Vec<WaitingAlert> {
        let mut all = std::mem::take(&mut self.0);
        all.retain(|w| !w.stale(clock));
        all.sort_by_key(|w| std::cmp::Reverse(w.rank()));
        all
    }

    /// Wait on: one alert of each kind, [`QUEUE_LEN`] in all.
    pub(crate) fn put_back(&mut self, alert: WaitingAlert) {
        let waits = patience_secs(alert.route.kind) > 0.0;
        if waits && self.0.len() < QUEUE_LEN && self.0.iter().all(|w| w.route.kind != alert.route.kind) {
            self.0.push(alert);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

// ---------------------------------------------------------------------------------------
// Under fire
// ---------------------------------------------------------------------------------------

/// How loud a pinned squad out of sight counts against those near the camera: behind a
/// fight on screen, ahead of one at the edge of hearing.
pub(crate) const UNSEEN_PIN_SCORE: f32 = 0.35;
/// A squad attacked out of sight may call this soon after the army's last call, instead of
/// [`UNDER_FIRE_GLOBAL_SECS`].
pub(crate) const UNSEEN_FIRE_GAP_SECS: f32 = 5.0;

/// [`admit_under_fire`], with the squads the player cannot see first: they are who the
/// alert is for.
pub(crate) fn admit_unseen_first(
    next_global: &mut f32,
    next_squad: &mut HashMap<u32, f32>,
    hit: &mut Vec<u32>,
    unseen: impl Fn(u32) -> bool,
    now: f32,
) -> Option<u32> {
    hit.sort_by_key(|&id| !unseen(id));
    if let Some(id) = admit_under_fire(next_global, next_squad, hit, now) {
        return Some(id);
    }
    if now < *next_global - UNDER_FIRE_GLOBAL_SECS + UNSEEN_FIRE_GAP_SECS {
        return None;
    }
    hit.retain(|&id| unseen(id));
    let mut early = now;
    let id = admit_under_fire(&mut early, next_squad, hit, now)?;
    *next_global = early;
    Some(id)
}

/// Whether squad `id` stands where the player is not looking.
pub(crate) fn squad_unseen(world: &SimWorld, ear: CameraEar, id: u32) -> bool {
    world.squads.get(&id).is_some_and(|s| ear.off_screen(s.x, s.z))
}

// ---------------------------------------------------------------------------------------
// Hulls close to breaking up
// ---------------------------------------------------------------------------------------

/// The share of its health at which a crew reports heavy damage: where the hull starts to
/// burn on screen.
pub(crate) const HULL_CRITICAL: f32 = 0.25;

/// The local player's vehicles and their health at the last look. The simulation raises
/// an event for a wrecked engine or gun, none for a hull shot nearly to pieces.
#[derive(Default)]
pub(crate) struct HullWatch(HashMap<u32, f32>);

impl HullWatch {
    /// The vehicles that fell below [`HULL_CRITICAL`] since the last look, and where.
    pub(crate) fn look(&mut self, world: &SimWorld, local: u8) -> Vec<(TriggerRoute, (f32, f32))> {
        let hulls = world.squads.values().filter(|s| s.owner == local && s.models > 0 && s.role.is_vehicle());
        let mut now = HashMap::new();
        let mut out = Vec::new();
        for s in hulls {
            let hp = s.hp_ratio();
            now.insert(s.id, hp);
            let fell = hp < HULL_CRITICAL && self.0.get(&s.id).is_some_and(|&was| was >= HULL_CRITICAL);
            if fell && let Some(speaker) = squad_speaker(world, s) {
                let voice = |line| Some(TriggerVoice::Voice(speaker, line));
                let route = TriggerRoute {
                    kind: TriggerKind::VehicleCritical,
                    voice: voice(VoiceLine::Damaged),
                    alt: voice(VoiceLine::DamagedEngine),
                    chime: None,
                };
                out.push((route, (s.x, s.z)));
            }
        }
        self.0 = now;
        out
    }
}

// ---------------------------------------------------------------------------------------
// Victory points
// ---------------------------------------------------------------------------------------

/// Ticket counts the announcer reports.
pub(crate) const VP_TIERS: [i32; 5] = [300, 200, 100, 50, 25];
/// From here down a ticket warning goes ahead of the other announcements.
pub(crate) const VP_URGENT_TIER: i32 = 100;

/// The ticket count to report when a side falls from `prev` to `cur`: the lowest one it
/// passed, so a big drop is one line. A side at 0 has lost, which has its own line.
pub(crate) fn vp_tier_crossed(prev: i32, cur: i32) -> Option<i32> {
    VP_TIERS.into_iter().rfind(|&tier| cur > 0 && prev > tier && cur <= tier)
}

// ---------------------------------------------------------------------------------------
// Without an install
// ---------------------------------------------------------------------------------------

/// Two short falling notes, a 16-bit mono WAV: the alert when no retail speech is loaded.
pub(crate) fn warning_tone() -> Vec<u8> {
    const RATE: u32 = 22_050;
    const NOTE_SECS: f32 = 0.13;
    let samples: Vec<i16> = [880.0f32, 660.0]
        .into_iter()
        .flat_map(|hz| {
            (0..(RATE as f32 * NOTE_SECS) as u32).map(move |i| {
                let t = i as f32 / RATE as f32;
                let swell = (t / 0.008).min(1.0) * ((NOTE_SECS - t) / 0.05).clamp(0.0, 1.0);
                ((std::f32::consts::TAU * hz * t).sin() * swell * 0.45 * f32::from(i16::MAX)) as i16
            })
        })
        .collect();
    let data = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    // PCM, mono.
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    wav
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{DEFAULT_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE};
    use poz2_sim::SquadRole;

    fn route(kind: TriggerKind) -> TriggerRoute {
        TriggerRoute { kind, voice: None, alt: None, chime: None }
    }

    fn kinds(q: &mut AlertQueue, clock: f32) -> Vec<TriggerKind> {
        q.take(clock).into_iter().map(|w| w.route.kind).collect()
    }

    #[test]
    fn the_screen_edge_grows_with_the_zoom() {
        let z = DEFAULT_CAMERA_DISTANCE;
        assert!(!off_screen(Vec2::ZERO, z));
        assert!(!off_screen(Vec2::new(20.0, 0.0), z));
        assert!(off_screen(Vec2::new(45.0, 0.0), z));
        assert!(off_screen(Vec2::new(-45.0, 0.0), z));
        assert!(!off_screen(Vec2::new(45.0, 0.0), MAX_CAMERA_DISTANCE));
        assert!(off_screen(Vec2::new(0.0, -60.0), z), "behind the camera");
        // The far edge of the picture reaches farther than the near one.
        assert!(!off_screen(Vec2::new(0.0, 30.0), z));
        assert!(off_screen(Vec2::new(0.0, -30.0), z));
    }

    #[test]
    fn urgent_and_unseen_alerts_speak_first() {
        use TriggerKind as T;
        let mut q = AlertQueue::default();
        q.push(route(T::GarrisonEnter), false, 1.0);
        q.push(route(T::SquadWiped), false, 1.0);
        q.push(route(T::VehicleCritical), false, 1.0);
        q.push(route(T::GrenadeIncoming), false, 1.0);
        assert_eq!(kinds(&mut q, 1.0), [T::GrenadeIncoming, T::VehicleCritical, T::SquadWiped, T::GarrisonEnter]);
        // A squad lost out of sight goes ahead of a tank hit in plain view.
        q.push(route(T::VehicleCritical), false, 1.0);
        q.push(route(T::SquadWiped), true, 1.0);
        assert_eq!(kinds(&mut q, 1.0), [T::SquadWiped, T::VehicleCritical]);
    }

    #[test]
    fn an_alert_waits_its_turn_but_not_for_ever_and_never_twice() {
        use TriggerKind as T;
        let mut q = AlertQueue::default();
        for kind in [T::SquadWiped, T::GrenadeIncoming, T::ResourceDenied] {
            q.push(route(kind), false, 10.0);
        }
        for w in q.take(10.0) {
            q.put_back(w);
        }
        // An answer to an order is not repeated later.
        assert_eq!(q.0.len(), 2);
        // A newer loss takes the waiting one's place.
        q.push(route(T::SquadWiped), true, 11.5);
        assert_eq!(kinds(&mut q, 11.5), [T::SquadWiped], "the grenade has gone off");
        q.push(route(T::SquadWiped), true, 20.0);
        assert!(kinds(&mut q, 27.0).is_empty());
        for kind in [T::SquadWiped, T::VehicleCritical, T::VetGained, T::CaptureComplete, T::UpgradeComplete] {
            q.push(route(kind), false, 30.0);
        }
        for w in q.take(30.0) {
            q.put_back(w);
            q.put_back(w);
        }
        assert_eq!(q.0.len(), QUEUE_LEN);
        q.clear();
        assert!(kinds(&mut q, 30.0).is_empty());
    }

    #[test]
    fn a_squad_attacked_out_of_sight_calls_first_and_sooner() {
        let (mut global, mut squads) = (0.0, HashMap::new());
        let unseen = |id: u32| id == 2;
        let mut admit = |hit: &[u32], now: f32| {
            admit_unseen_first(&mut global, &mut squads, &mut hit.to_vec(), unseen, now)
        };
        assert_eq!(admit(&[1, 2], 1.0), Some(2));
        assert_eq!(admit(&[1], 7.0), None, "in view: the army-wide wait holds");
        assert_eq!(admit(&[1], 13.5), Some(1));
        assert_eq!(admit(&[2], 16.0), None, "too soon even out of sight");
        assert_eq!(admit(&[2], 19.0), None, "its own wait");
        assert_eq!(admit(&[2], 27.0), Some(2));
    }

    #[test]
    fn a_crew_reports_its_hull_once_as_it_falls_below_a_quarter() {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        let local = w.squads[&tank].owner;
        let set = |w: &mut SimWorld, id: u32, share: f32| {
            let s = w.squads.get_mut(&id).unwrap();
            let hp = s.max_hp() * share;
            s.current_model_hp = hp;
            s.model_hps = vec![hp];
        };
        let mut watch = HullWatch::default();
        set(&mut w, tank, 0.2);
        assert!(watch.look(&w, local).is_empty(), "the first look only learns");
        set(&mut w, tank, 0.6);
        assert!(watch.look(&w, local).is_empty());
        set(&mut w, tank, 0.2);
        set(&mut w, foe, 0.2);
        let said = watch.look(&w, local);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].0.kind, TriggerKind::VehicleCritical);
        assert_eq!(said[0].1, (w.squads[&tank].x, w.squads[&tank].z));
        assert!(watch.look(&w, local).is_empty());
    }

    #[test]
    fn a_ticket_drop_is_reported_once_at_the_lowest_count_it_passed() {
        assert_eq!(vp_tier_crossed(101, 100), Some(100));
        assert_eq!(vp_tier_crossed(100, 99), None);
        assert_eq!(vp_tier_crossed(51, 50), Some(50));
        assert_eq!(vp_tier_crossed(26, 25), Some(25));
        assert_eq!(vp_tier_crossed(320, 40), Some(50));
        assert_eq!(vp_tier_crossed(10, 0), None);
        assert_eq!(vp_tier_crossed(500, 500), None);
    }

    #[test]
    fn the_made_up_tone_is_a_short_wav_that_does_not_clip() {
        let wav = warning_tone();
        let (rms, peak) = crate::audio::pcm16_levels(&wav).expect("a WAV the mixer reads");
        assert!((-20.0..-6.0).contains(&rms) && (-9.0..-4.0).contains(&peak), "{rms} {peak}");
        assert!(wav.len() < 16_000);
        // rodio reads it too.
        use bevy::audio::{Decodable, Source};
        let decoder = AudioSource { bytes: wav.into() }.decoder();
        assert_eq!((decoder.channels(), decoder.sample_rate()), (1, 22_050));
        assert!(decoder.count() > 4_000);
    }
}
