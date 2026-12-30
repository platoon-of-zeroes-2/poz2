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
use crate::speech_tuning::SpeechTuning;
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
        // Longer than [`UNDER_FIRE_VOICE_HOLD`]: the call that opens a fight does not swallow the
        // news of the man it cost.
        T::ModelLost => 3.0,
        T::EnemySpotted | T::EnemyKilled => 1.5,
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
/// The shortest gap between any two calls: about one spoken line. What the player cannot see,
/// and a vehicle hit hard, waits only this long.
pub(crate) const UNDER_FIRE_LINE_SECS: f32 = 1.5;
/// How long a hit is still worth reporting while another line is being spoken.
const UNDER_FIRE_NEWS_SECS: f32 = 5.0;
/// Seconds before the same crew reports another hard hit.
pub(crate) const HARD_HIT_SQUAD_SECS: f32 = 15.0;
/// The share of its whole health a vehicle loses at once to a gun made to kill it: more than
/// machine guns take in a tick, less than the weakest anti-tank round does.
const HARD_HIT_SHARE: f32 = 0.05;
/// Seconds other voices keep out of the way of an under-attack call.
pub(crate) const UNDER_FIRE_VOICE_HOLD: f32 = 1.6;

/// #90: one call of a category speaks for every squad within [`AREA_CALL_M`] metres of it, for
/// this many seconds. A mortar round between three squads used to be called out by each.
pub(crate) const AREA_CALL_SECS: f32 = 9.0;
pub(crate) const AREA_CALL_M: f32 = 35.0;

/// When and where the calls of one category were made.
#[derive(Default)]
pub(crate) struct AreaCalls(Vec<(f32, (f32, f32))>);

impl AreaCalls {
    /// Whether a call near `place` still speaks for it.
    pub(crate) fn spoken_for(&self, (x, z): (f32, f32), now: f32) -> bool {
        self.0
            .iter()
            .any(|&(at, (cx, cz))| now - at < AREA_CALL_SECS && (cx - x).hypot(cz - z) <= AREA_CALL_M)
    }

    pub(crate) fn spoke(&mut self, place: (f32, f32), now: f32) {
        self.0.retain(|(at, _)| now - at < AREA_CALL_SECS);
        self.0.push((now, place));
    }
}

/// How much of a squad the player sees by himself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Watched {
    OnScreen,
    /// Off the screen, but selected: he knows about it, and is told once.
    Selected,
    No,
}

/// A stretch of ground where own squads are being hit: retail's combat zone.
#[derive(Clone, Copy, Debug)]
struct Fight {
    id: u32,
    place: (f32, f32),
    reach: f32,
    began: f32,
    last_hit: f32,
    called: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct Struck {
    fight: u32,
    last_hit: f32,
    /// A hard hit nobody has spoken about.
    hard: Option<f32>,
    called: Option<f32>,
    hard_called: Option<f32>,
}

/// Who is under attack and still to be warned about.
///
/// One call opens a fight and the fight is quiet from then on (#125): the squads in it used to
/// report every scratch in turn, on screen or not. A fight on screen is called at most once in
/// [`SpeechTuning::under_fire_secs`], one out of sight at once and then again that often.
#[derive(Default)]
pub(crate) struct UnderFireCalls {
    pub tuning: SpeechTuning,
    fights: Vec<Fight>,
    next_fight: u32,
    squads: HashMap<u32, Struck>,
    last_call: Option<f32>,
    /// The last call about something on screen.
    last_seen_call: Option<f32>,
}

impl UnderFireCalls {
    /// Squad `id` was hit at `place`; `hard` when its hull was struck by a gun that can kill it.
    pub(crate) fn hit(&mut self, id: u32, place: (f32, f32), hard: bool, now: f32) {
        self.forget_old(now);
        let far = |f: &Fight| (f.place.0 - place.0).hypot(f.place.1 - place.1);
        let near = self.fights.iter_mut().filter(|f| far(f) <= f.reach).min_by(|a, b| far(a).total_cmp(&far(b)));
        let fight = match near {
            Some(f) => {
                f.last_hit = now;
                f.reach = (f.reach + self.tuning.fight_grows_m).min(self.tuning.fight_max_m.max(AREA_CALL_M));
                f.id
            }
            None => {
                self.next_fight += 1;
                let id = self.next_fight;
                self.fights.push(Fight { id, place, reach: AREA_CALL_M, began: now, last_hit: now, called: None });
                id
            }
        };
        let prev = self.squads.get(&id).copied();
        self.squads.insert(id, Struck {
            fight,
            last_hit: now,
            hard: if hard { Some(now) } else { prev.and_then(|p| p.hard) },
            called: prev.and_then(|p| p.called),
            hard_called: prev.and_then(|p| p.hard_called),
        });
    }

    /// A fight is over some time after its last hit, and stays called out for a while longer: a
    /// lull does not make it a new one.
    fn forget_old(&mut self, now: f32) {
        let SpeechTuning { fight_secs, under_fire_secs, .. } = self.tuning;
        let lately = |at: Option<f32>, secs: f32| at.is_some_and(|t| now - t < secs);
        self.fights.retain(|f| now - f.last_hit < fight_secs || lately(f.called, under_fire_secs));
        self.squads.retain(|_, s| {
            now - s.last_hit < fight_secs || lately(s.called, under_fire_secs) || lately(s.hard_called, HARD_HIT_SQUAD_SECS)
        });
    }

    /// The squad that calls out now, if any: a vehicle hit hard first, then a fight the player
    /// does not see, then a new one on his screen, then a reminder of one he has turned from.
    pub(crate) fn next(&mut self, watched: impl Fn(u32) -> Watched, now: f32) -> Option<u32> {
        self.forget_old(now);
        if self.last_call.is_some_and(|at| now - at < UNDER_FIRE_LINE_SECS) {
            return None;
        }
        let rested = |at: Option<f32>, secs: f32| at.is_none_or(|t| now - t >= secs);
        let pause = self.tuning.under_fire_secs;
        let rank = |id: u32, s: &Struck| -> Option<u8> {
            if s.hard.is_some_and(|t| now - t <= UNDER_FIRE_NEWS_SECS) && rested(s.hard_called, HARD_HIT_SQUAD_SECS) {
                return Some(0);
            }
            if now - s.last_hit > UNDER_FIRE_NEWS_SECS || !rested(s.called, pause) {
                return None;
            }
            let fight = self.fights.iter().find(|f| f.id == s.fight)?;
            match (watched(id), fight.called) {
                (Watched::OnScreen, None) => {
                    let news = now - fight.began <= UNDER_FIRE_NEWS_SECS;
                    (news && rested(self.last_seen_call, pause)).then_some(2)
                }
                (_, None) => Some(1),
                (Watched::No, called) => rested(called, pause).then_some(3),
                _ => None,
            }
        };
        let (rank, id) = self.squads.iter().filter_map(|(&id, s)| Some((rank(id, s)?, id))).min()?;
        let s = self.squads.get_mut(&id)?;
        s.called = Some(now);
        s.hard = None;
        if rank == 0 {
            s.hard_called = Some(now);
        }
        if let Some(fight) = self.fights.iter_mut().find(|f| f.id == s.fight) {
            fight.called = Some(now);
        }
        self.last_call = Some(now);
        if watched(id) == Watched::OnScreen {
            self.last_seen_call = Some(now);
        }
        Some(id)
    }

    /// Squads lost before their turn have their own line.
    pub(crate) fn forget_dead(&mut self, calling: impl Fn(u32) -> bool) {
        self.squads.retain(|&id, _| calling(id));
    }

    #[cfg(test)]
    pub(crate) fn called(&self, id: u32) -> bool {
        self.squads.get(&id).is_some_and(|s| s.called.is_some())
    }

    /// Forget the hits still waiting: nobody was listening.
    pub(crate) fn clear(&mut self) {
        *self = Self { tuning: self.tuning, ..Self::default() };
    }
}

/// Whether the hull of `sq`, at `before` health a moment ago, was hit by something that can kill
/// it: an anti-tank gun, a mine, a satchel. The simulation names no attacker of a lost hit point.
pub(crate) fn hard_hit(before: f32, sq: &poz2_sim::Squad) -> bool {
    sq.role.is_vehicle() && before - sq.total_hp() >= sq.max_hp() * HARD_HIT_SHARE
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

    const SEEN: fn(u32) -> Watched = |_| Watched::OnScreen;
    const UNSEEN: fn(u32) -> Watched = |_| Watched::No;

    fn pause() -> f32 {
        SpeechTuning::default().under_fire_secs
    }

    /// Play `secs` seconds from `from` at the simulation's pace and return who called, and when.
    /// `hits` says who is hit in each tick, where, and whether hard.
    fn fight(
        calls: &mut UnderFireCalls,
        (from, secs): (f32, f32),
        watched: impl Fn(u32) -> Watched,
        hits: impl Fn(u32) -> Vec<(u32, (f32, f32), bool)>,
    ) -> Vec<(u32, f32)> {
        let mut said = Vec::new();
        for tick in 0..(secs * poz2_sim::SIM_TICK_HZ as f32) as u32 {
            let now = from + tick as f32 / poz2_sim::SIM_TICK_HZ as f32;
            for (id, place, hard) in hits(tick) {
                calls.hit(id, place, hard, now);
            }
            said.extend(calls.next(&watched, now).map(|id| (id, now)));
        }
        said
    }

    /// Five squads in a line, `at` its left end, one of them scratched in every tick.
    fn chip_damage(at: f32) -> impl Fn(u32) -> Vec<(u32, (f32, f32), bool)> {
        move |tick| vec![(tick % 5, (at + (tick % 5) as f32 * 9.0, 0.0), false)]
    }

    /// #125: a minute of shooting on the screen, five squads in it, is one call as it begins.
    /// It used to be one every nine seconds.
    #[test]
    fn a_minute_of_shooting_on_the_screen_is_called_out_once() {
        let mut calls = UnderFireCalls::default();
        let said = fight(&mut calls, (10.0, 60.0), SEEN, chip_damage(0.0));
        assert_eq!(said, [(0, 10.0)]);
        // A second one beside it that begins later, on the same screen: a couple in all.
        let mut calls = UnderFireCalls::default();
        let both = |tick: u32| {
            let mut hits = chip_damage(0.0)(tick);
            if tick > 100 {
                hits.push((20 + tick % 3, (-90.0, 0.0), false));
            }
            hits
        };
        let said = fight(&mut calls, (10.0, 60.0), SEEN, both);
        assert!((1..=2).contains(&said.len()), "{said:?}");
    }

    /// A lull in a fight does not start it over; a fight much later in the same place is news.
    #[test]
    fn a_lull_does_not_make_a_new_fight() {
        let mut calls = UnderFireCalls::default();
        assert_eq!(fight(&mut calls, (0.0, 5.0), SEEN, chip_damage(0.0)).len(), 1);
        let after = SpeechTuning::default().fight_secs + 6.0;
        assert_eq!(fight(&mut calls, (after, 5.0), SEEN, chip_damage(0.0)), []);
        assert_eq!(fight(&mut calls, (after + 6.0 + pause(), 5.0), SEEN, chip_damage(0.0)).len(), 1);
    }

    /// An ambush out of sight is heard within a spoken line of its first shot, whatever is going
    /// on in front of the player, and he is reminded of it while he looks elsewhere.
    #[test]
    fn an_ambush_out_of_sight_is_called_out_promptly_and_again_later() {
        let mut calls = UnderFireCalls::default();
        let ambush = 8;
        let watched = |id| if id == 9 { Watched::No } else { Watched::OnScreen };
        let both = |tick: u32| {
            let mut hits = chip_damage(0.0)(tick);
            if tick >= ambush {
                hits.push((9, (110.0, 0.0), false));
            }
            hits
        };
        let said = fight(&mut calls, (0.0, 60.0), watched, both);
        let far: Vec<f32> = said.iter().filter(|(id, _)| *id == 9).map(|(_, at)| *at).collect();
        let began = ambush as f32 / poz2_sim::SIM_TICK_HZ as f32;
        assert!(far[0] - began <= UNDER_FIRE_LINE_SECS, "{far:?}");
        assert_eq!(said.len() - far.len(), 1, "the one on the screen stays at one: {said:?}");
        assert!(far.windows(2).all(|w| w[1] - w[0] >= pause()), "{far:?}");
        assert!((2..=3).contains(&far.len()), "{far:?}");
        // A squad he has selected he knows about: told at once, and once.
        let mut calls = UnderFireCalls::default();
        let picked = fight(&mut calls, (0.0, 60.0), |_| Watched::Selected, |_| vec![(9, (110.0, 0.0), false)]);
        assert_eq!(picked, [(9, 0.0)]);
    }

    /// Two ambushes at once are two calls, one after the other.
    #[test]
    fn fights_out_of_sight_do_not_wait_for_each_other() {
        let mut calls = UnderFireCalls::default();
        let hits = |tick: u32| match tick {
            0 => vec![(1, (0.0, 0.0), false), (2, (5.0, 0.0), false), (3, (-90.0, 0.0), false)],
            _ => vec![],
        };
        let said = fight(&mut calls, (1.0, 10.0), UNSEEN, hits);
        assert_eq!(said, [(1, 1.0), (3, 1.0 + UNDER_FIRE_LINE_SECS)], "squad 1 spoke for squad 2 beside it");
        calls.clear();
        assert_eq!(calls.next(UNSEEN, 12.0), None);
        // A hit nobody could report in time is no longer news.
        calls.hit(4, (0.0, 0.0), false, 20.0);
        assert_eq!(calls.next(UNSEEN, 20.0 + UNDER_FIRE_NEWS_SECS + 0.1), None);
    }

    /// A tank the player watches is hit by an anti-tank gun in the middle of a running fight: its
    /// crew says so at once. Machine-gun fire on its plates says nothing.
    #[test]
    fn a_hard_hit_on_a_vehicle_is_called_out_in_a_running_fight() {
        let mut calls = UnderFireCalls::default();
        let duel = |tick: u32| {
            let mut hits = chip_damage(0.0)(tick);
            // One round every four seconds, from the tenth second on.
            hits.push((7, (20.0, 0.0), tick >= 80 && tick % 32 == 16));
            hits
        };
        let said = fight(&mut calls, (0.0, 60.0), SEEN, duel);
        let tank: Vec<f32> = said.iter().filter(|(id, _)| *id == 7).map(|(_, at)| *at).collect();
        assert_eq!(tank[0], 80.0 / poz2_sim::SIM_TICK_HZ as f32, "{said:?}");
        assert!(tank.windows(2).all(|w| w[1] - w[0] >= HARD_HIT_SQUAD_SECS), "{tank:?}");
        assert_eq!(said.len() - tank.len(), 1, "{said:?}");
    }

    #[test]
    fn a_hard_hit_is_a_share_of_the_hull_and_never_a_soldier() {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let hull = w.squads[&tank].total_hp();
        assert!(hard_hit(hull * 1.1, &w.squads[&tank]));
        assert!(!hard_hit(hull * 1.01, &w.squads[&tank]), "a burst on the plates");
        assert!(!hard_hit(w.squads[&men].total_hp() * 2.0, &w.squads[&men]));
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
        assert_eq!((decoder.channels().get(), decoder.sample_rate().get()), (1, 22_050));
        assert!(decoder.count() > 4_000);
    }
}
