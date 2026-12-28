//! Which tactical alerts are worth a word, and in what order.
//!
//! `audio.rs` turns the simulation's voice triggers into lines ([`TriggerRoute`]) and plays
//! them. Here is what decides between them: how urgent an alert is, whether the player can
//! see what it is about, and how long it is still news while another line is being spoken.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SimWorld, VoiceTriggerEvent};

use crate::audio::{
    CameraEar, TriggerKind, TriggerRoute, TriggerVoice, VoiceLine, squad_speaker,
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
/// Seconds between two under-attack calls of one running fight.
pub(crate) const UNDER_FIRE_GLOBAL_SECS: f32 = 3.5;
/// Seconds before the same squad calls again.
pub(crate) const UNDER_FIRE_SQUAD_SECS: f32 = 10.0;
/// The shortest gap between any two calls: about one spoken line. A squad out of sight, or
/// a fight that breaks out somewhere else, waits only this long.
pub(crate) const UNDER_FIRE_LINE_SECS: f32 = 1.5;
/// How long a hit is still worth reporting while another line is being spoken. Longer than
/// [`UNDER_FIRE_GLOBAL_SECS`], so no squad's warning is lost to the wait.
const UNDER_FIRE_NEWS_SECS: f32 = 5.0;
/// A squad unhurt for this long is newly engaged when it is hit again.
const UNDER_FIRE_CALM_SECS: f32 = 10.0;
/// Fights closer than this are one.
const UNDER_FIRE_FIGHT_M: f32 = 25.0;

#[derive(Clone, Copy, Debug)]
struct UnderFire {
    last_hit: f32,
    place: (f32, f32),
    /// Its fight had just begun at the hit still to be reported.
    newly: bool,
    /// The hit has not been spoken about.
    waiting: bool,
    called: Option<f32>,
}

/// Who is under attack and still to be warned about. A hit during another call waits here
/// for its turn; before, it was dropped, and a squad could be lost without a word.
#[derive(Default)]
pub(crate) struct UnderFireCalls {
    squads: HashMap<u32, UnderFire>,
    last_call: Option<(f32, (f32, f32))>,
}

impl UnderFireCalls {
    /// Squad `id` was hit at `place`.
    pub(crate) fn hit(&mut self, id: u32, place: (f32, f32), now: f32) {
        let prev = self.squads.get(&id).copied();
        let calm = prev.is_none_or(|p| now - p.last_hit >= UNDER_FIRE_CALM_SECS);
        self.squads.insert(id, UnderFire {
            last_hit: now,
            place,
            newly: calm || prev.is_some_and(|p| p.waiting && p.newly),
            waiting: true,
            called: prev.and_then(|p| p.called),
        });
    }

    /// The squad that calls out now, if any: those out of sight first, then those whose
    /// fight has just begun, then whoever has waited longest since a call.
    pub(crate) fn next(&mut self, unseen: impl Fn(u32) -> bool, now: f32) -> Option<u32> {
        self.squads.retain(|_, s| now - s.last_hit < UNDER_FIRE_CALM_SECS || s.called.is_some_and(|t| now - t < UNDER_FIRE_SQUAD_SECS));
        let since = self.last_call.map_or(f32::MAX, |(at, _)| now - at);
        if since < UNDER_FIRE_LINE_SECS {
            return None;
        }
        let elsewhere = |s: &UnderFire| {
            self.last_call.is_none_or(|(_, (x, z))| (s.place.0 - x).hypot(s.place.1 - z) > UNDER_FIRE_FIGHT_M)
        };
        let id = self
            .squads
            .iter()
            .filter(|(_, s)| s.waiting && now - s.last_hit <= UNDER_FIRE_NEWS_SECS)
            .filter(|(_, s)| s.called.is_none_or(|t| now - t >= UNDER_FIRE_SQUAD_SECS))
            .map(|(&id, s)| (id, s, unseen(id)))
            .filter(|(_, s, unseen)| since >= UNDER_FIRE_GLOBAL_SECS || *unseen || (s.newly && elsewhere(s)))
            .min_by(|(a, sa, ua), (b, sb, ub)| {
                let called = |s: &UnderFire| s.called.unwrap_or(f32::MIN);
                (!ua, !sa.newly)
                    .cmp(&(!ub, !sb.newly))
                    .then(called(sa).total_cmp(&called(sb)))
                    .then(a.cmp(b))
            })
            .map(|(id, ..)| id)?;
        let s = self.squads.get_mut(&id)?;
        (s.waiting, s.newly, s.called) = (false, false, Some(now));
        self.last_call = Some((now, s.place));
        Some(id)
    }

    /// Squads lost before their turn have their own line.
    pub(crate) fn forget_dead(&mut self, alive: impl Fn(u32) -> bool) {
        self.squads.retain(|&id, _| alive(id));
    }

    #[cfg(test)]
    pub(crate) fn called(&self, id: u32) -> bool {
        self.squads.get(&id).is_some_and(|s| s.called.is_some())
    }

    /// Forget the hits still waiting: nobody was listening.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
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
    fn a_hit_during_another_call_is_reported_when_its_turn_comes() {
        let mut calls = UnderFireCalls::default();
        let seen = |_: u32| false;
        calls.hit(1, (0.0, 0.0), 1.0);
        calls.hit(2, (5.0, 0.0), 1.0);
        assert_eq!(calls.next(seen, 1.0), Some(1));
        // One bullet, then nothing more: squad 2 still speaks, once.
        assert_eq!(calls.next(seen, 3.0), None, "the same fight waits its turn");
        assert_eq!(calls.next(seen, 1.0 + UNDER_FIRE_GLOBAL_SECS), Some(2));
        assert_eq!(calls.next(seen, 8.5), None, "said already");
        // Fire that goes on is called again after the squad's own wait, not before.
        calls.hit(1, (0.0, 0.0), 10.5);
        assert_eq!(calls.next(seen, 10.5), None);
        assert_eq!(calls.next(seen, 1.0 + UNDER_FIRE_SQUAD_SECS), Some(1));
        // A stale hit is no longer news.
        calls.hit(3, (0.0, 0.0), 11.5);
        assert_eq!(calls.next(seen, 11.5 + UNDER_FIRE_NEWS_SECS + 0.1), None);
    }

    #[test]
    fn squads_out_of_sight_and_new_fights_do_not_wait_for_the_army() {
        let mut calls = UnderFireCalls::default();
        let unseen = |id: u32| id >= 10;
        for id in [1, 2, 10] {
            calls.hit(id, (0.0, 0.0), 1.0);
        }
        assert_eq!(calls.next(unseen, 1.0), Some(10), "out of sight goes first");
        calls.hit(11, (0.0, 0.0), 1.2);
        assert_eq!(calls.next(unseen, 1.2), None, "two lines never talk over each other");
        assert_eq!(calls.next(unseen, 1.0 + UNDER_FIRE_LINE_SECS), Some(11));
        // On screen: the fight already called waits, a new one across the map does not.
        calls.hit(3, (80.0, 0.0), 2.6);
        assert_eq!(calls.next(unseen, 2.5 + UNDER_FIRE_LINE_SECS), Some(3));
        // Back where the first fight began, squad 1 has not been heard yet.
        assert_eq!(calls.next(unseen, 5.6), Some(1));
        assert_eq!(calls.next(unseen, 5.6 + UNDER_FIRE_GLOBAL_SECS), None, "squad 2's one hit is old news by now");
        calls.clear();
        assert_eq!(calls.next(unseen, 30.0), None);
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
