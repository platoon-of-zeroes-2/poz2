//! The planes and flares behind a call that only lifts the fog.
//!
//! Most reconnaissance calls are flown by the sim ([`SimWorld::recon_flight`]), whose planes are
//! drawn with the others it flies. What it keeps as a lit circle ([`ReconReveal`]) or as a mark on
//! a vehicle has no plane of its own there, and gets one here. Retail flies the army's own fighter: once
//! across for the short looks (`aerial_superiority_recon_plane`, the Major's run), round and
//! round for a minute for the loiters (`il-2_recon`, `recon_plane`, `recon_loiter`), and over
//! a marked or a command vehicle wherever that drives (`follow_target`). Early Warning is no
//! plane at all: guns behind the lines fire parachute flares over the sector.

use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use poz2_sim::commanders::directional_air_strikes::AircraftKind;
use poz2_sim::{Faction, ReconReveal, SimWorld, SquadId};

use crate::battle_fx::{self, ExplosionFxAssets};
use crate::aircraft_flight::{self, ANSWER_SECS, Flight, Flown, Skyline, Trim, dir, smooth};
use crate::soldier_pose::damp;
use crate::{
    CombatVfxState, MapScopedEntity, SharedAssets, SimPoseInterpolation, SimResource, UnitRenderLibrary, spawn_kit_flare,
};

/// What a call that only lifts the fog sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReconKind {
    /// One plane, straight across.
    Pass,
    /// One plane, round and round.
    Circle,
    /// Parachute flares fired from off the map.
    Flares,
}

/// A lit circle has no id: its side, place and size tell it from the others.
pub(crate) type ReconKey = (u8, u32, u32, u32);

/// A reconnaissance call under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReconCall {
    pub key: ReconKey,
    pub kind: ReconKind,
    pub team: u8,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// Seconds it lasts, and has left.
    pub secs: f32,
    pub left: f32,
    /// The plane, for a call that is one army's alone; else the army's own.
    pub plane: Option<ReconPlane>,
}

impl ReconCall {
    /// Seconds since the call.
    pub(crate) fn elapsed(&self) -> f32 {
        self.secs - self.left
    }
}

/// Least radius (m) a flight lifts the fog over: the Major's short run. A marked vehicle and
/// a mortar's flare light 30 m, a tripwire flare 25 m.
const FLIGHT_RADIUS_M: f32 = 39.5;
/// The sector Early Warning lights (m), for longer than any plane sees so little.
const EARLY_WARNING_RADIUS_M: f32 = 40.0;
/// Longest (s) and widest (m) a single pass sees.
const PASS_MAX_SECS: f32 = 20.5;
const PASS_MAX_RADIUS_M: f32 = 50.5;
/// A circle lit for the rest of the match is no plane's.
const FOREVER_SECS: f32 = 600.0;
/// Neither is one lit from tick to tick (what a smoke plane sees on its way, a detector) or
/// one as wide as the map (an interrogation).
const GLIMPSE_SECS: f32 = 1.0;
const WIDEST_M: f32 = 200.0;

/// What lit `r`, asked when it is first seen; `None` for a marked target or a squad's flare.
pub(crate) fn recon_kind(r: &ReconReveal) -> Option<ReconKind> {
    if !(FLIGHT_RADIUS_M..WIDEST_M).contains(&r.radius) || !(GLIMPSE_SECS..FOREVER_SECS).contains(&r.remaining_secs) {
        return None;
    }
    Some(if r.remaining_secs <= PASS_MAX_SECS && r.radius <= PASS_MAX_RADIUS_M {
        ReconKind::Pass
    } else if (r.radius - EARLY_WARNING_RADIUS_M).abs() < 1.0 {
        ReconKind::Flares
    } else {
        ReconKind::Circle
    })
}

/// Seconds and metres (`loiter_area_radius`) of the plane over a marked vehicle and over a
/// British command vehicle. No other mark lasts a minute.
const MARK_SECS: f32 = 60.0;
const FOLLOW_RADIUS_M: f32 = 70.0;

/// The vehicles a plane keeps over: its key, the vehicle, the seconds left and the plane.
fn followed(world: &SimWorld) -> impl Iterator<Item = (ReconKey, SquadId, f32, ReconPlane)> + '_ {
    let marked = world.m23.marked.iter().map(|(id, secs)| ((u8::MAX, id, 0u32), *secs, MARK_PLANE));
    let command = world.m72.spotter_planes.iter().map(|(id, secs)| ((u8::MAX, id, 1u32), *secs, recon_plane_of(Faction::British)));
    marked.chain(command).map(|((tag, &id, what), secs, plane)| ((tag, id, what, 0), id, secs, plane))
}

/// The reconnaissance calls of the match, followed from tick to tick.
#[derive(Debug, Default, Clone)]
pub(crate) struct ReconWatch {
    calls: Vec<ReconCall>,
}

impl ReconWatch {
    pub(crate) fn update(&mut self, world: &SimWorld) {
        let key = |r: &ReconReveal| (r.team, r.x.to_bits(), r.z.to_bits(), r.radius.to_bits());
        self.calls.retain(|c| world.recon_reveals.iter().any(|r| key(r) == c.key) || followed(world).any(|f| f.0 == c.key));
        for r in &world.recon_reveals {
            if let Some(c) = self.calls.iter_mut().find(|c| c.key == key(r)) {
                if r.remaining_secs <= c.left + 0.5 {
                    c.left = r.remaining_secs;
                } else {
                    // Called again on the same spot.
                    (c.secs, c.left) = (r.remaining_secs, r.remaining_secs);
                }
            } else if let Some(kind) = recon_kind(r) {
                let left = r.remaining_secs;
                let (team, x, z, radius) = (r.team, r.x, r.z, r.radius);
                self.calls.push(ReconCall { key: key(r), kind, team, x, z, radius, secs: left, left, plane: None });
            }
        }
        for (key, squad, left, plane) in followed(world) {
            let Some(s) = world.squads.get(&squad) else { continue };
            if let Some(c) = self.calls.iter_mut().find(|c| c.key == key) {
                // Marked again: it stays the longer.
                c.secs += (left - c.left).max(0.0);
                (c.left, c.x, c.z) = (left, s.x, s.z);
            } else if key.2 == 1 || left > MARK_SECS - GLIMPSE_SECS {
                let team = if key.2 == 1 { s.team } else { u8::from(s.team == 0) };
                let (kind, radius) = (ReconKind::Circle, FOLLOW_RADIUS_M);
                self.calls.push(ReconCall { key, kind, team, x: s.x, z: s.z, radius, secs: left, left, plane: Some(plane) });
            }
        }
    }

    pub(crate) fn calls(&self) -> &[ReconCall] {
        &self.calls
    }
}

/// Seconds between two flares of Early Warning, and how far (m) from its centre they open
/// (retail `radius` 10).
pub(crate) const WARNING_FLARE_GAP_SECS: f32 = 21.0;
const WARNING_FLARE_SCATTER_M: f32 = 10.0;

/// Where flare `n` of a warning opens.
pub(crate) fn warning_flare_spot(call: &ReconCall, n: u32) -> (f32, f32) {
    // The golden angle never lines two of them up.
    let (a, r) = (n as f32 * 2.399_963, if n == 0 { 0.0 } else { WARNING_FLARE_SCATTER_M * 0.8 });
    (call.x + r * a.sin(), call.z + r * a.cos())
}

/// An aircraft sent to look, and its retail squad (`attrib/sbps`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReconPlane {
    pub kind: AircraftKind,
    squad: &'static str,
}

/// What Mark Vehicle sends.
const MARK_PLANE: ReconPlane = ReconPlane { kind: AircraftKind::Il2, squad: "il-2_sturmovik_mark_vehicle_squad_mp" };

impl ReconPlane {
    fn flight(&self) -> Flight {
        *aircraft_flight::flight_of(self.squad).unwrap_or(&aircraft_flight::FLIGHTS[0].1)
    }
}

/// The fighter an army sends to look.
pub(crate) fn recon_plane_of(faction: Faction) -> ReconPlane {
    let (kind, squad) = match faction {
        Faction::Wehrmacht | Faction::Okw => (AircraftKind::Stuka, "stuka_air_cap_squad"),
        Faction::UsForces => (AircraftKind::P47, "p47_recon"),
        Faction::British => (AircraftKind::Typhoon, "recon_hawker_typhoon_mp"),
        Faction::Soviet => (AircraftKind::Il2, "il-2_sturmovik_recon_squad_mp"),
    };
    ReconPlane { kind, squad }
}

/// Seconds from the call until a circling plane joins its circle, and a single pass is over
/// the centre: it flies in from out of sight.
pub(crate) const COMES_SECS: f32 = 5.0;
/// Seconds a plane is still drawn once it has turned for home.
const HOME_SECS: f32 = 7.0;

/// The way a recon plane flies, seen from what it looks at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReconRoute {
    /// Heading (`atan2(dx, dz)`) it comes in on: away from its own base.
    heading: f32,
    /// Radius (m) of its circle; `0` for a single pass.
    circle: f32,
    /// Seconds from the call until it turns for home.
    leaves: f32,
    flight: Flight,
}

impl ReconRoute {
    /// The route of `call`, coming from `home`.
    pub(crate) fn new(call: &ReconCall, home: (f32, f32), flight: Flight) -> Self {
        let (dx, dz) = (call.x - home.0, call.z - home.1);
        let heading = if dx.hypot(dz) > 1.0 { dx.atan2(dz) } else { 0.0 };
        let circle = if call.kind == ReconKind::Circle { (call.radius * 0.8).clamp(30.0, 60.0) } else { 0.0 };
        let leaves = if circle > 0.0 { call.secs.max(COMES_SECS + 2.0) } else { COMES_SECS };
        Self { heading, circle, leaves, flight }
    }

    /// Where it is over the ground at `t` seconds.
    fn track(&self, t: f32) -> Flown {
        let speed = self.flight.speed;
        if self.circle <= 0.0 {
            return Flown { at: dir(self.heading) * speed * (t - self.leaves), heading: self.heading, speed, turning: 0.0 };
        }
        // Straight in along the tangent, round, and straight out along another.
        let omega = speed / self.circle;
        let turned = omega * (t.min(self.leaves) - COMES_SECS).max(0.0);
        let heading = self.heading + turned;
        let on_circle = dir(heading - FRAC_PI_2) * self.circle;
        let straight = if t < COMES_SECS { t - COMES_SECS } else { (t - self.leaves).max(0.0) };
        let turning = if (COMES_SECS..self.leaves).contains(&t) { omega } else { 0.0 };
        Flown { at: on_circle + dir(heading) * speed * straight, heading, speed, turning }
    }

    /// Height (m) over the ground at `t` seconds.
    fn height(&self, t: f32) -> f32 {
        let low = self.flight.circling();
        low + (self.flight.exit - low).max(0.0) * smooth((t - self.leaves) / 5.0)
    }

    /// Its call is over at `t`, before its time: what it kept over is lost.
    fn cut_short(&mut self, t: f32) {
        if self.circle > 0.0 {
            self.leaves = self.leaves.min(t.max(COMES_SECS));
        }
    }

    /// Whether it is out of sight at `t` seconds.
    fn is_home(&self, t: f32) -> bool {
        t > self.leaves + HOME_SECS
    }
}

/// How fast (1/s) the circle of a plane goes after what it keeps over.
const KEEP_OVER_RATE: f32 = 1.5;

/// A recon plane in the sky.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ReconPlaneVisual {
    key: ReconKey,
    route: ReconRoute,
    /// Seconds since its call.
    t: f32,
    /// What its route is seen from, and how that moves (m/s).
    centre: Vec2,
    drift: Vec2,
    trim: Trim,
}

impl ReconPlaneVisual {
    fn new(key: ReconKey, route: ReconRoute, centre: Vec2) -> Self {
        Self { key, route, t: f32::NEG_INFINITY, centre, drift: Vec2::ZERO, trim: Trim::default() }
    }

    /// Fly on to `t` seconds after the call, looking at `over`.
    fn fly(&mut self, world: &SimWorld, sky: Option<&Skyline>, t: f32, over: Vec2) -> (Vec3, Quat) {
        let secs = t - self.t;
        if (0.0..0.6).contains(&secs) {
            let (off, going) = (self.centre - over, self.drift);
            let (off, going) = damp(off.extend(0.0), going.extend(0.0), KEEP_OVER_RATE, secs);
            (self.centre, self.drift) = (over + off.truncate(), going.truncate());
        } else {
            (self.centre, self.drift) = (over, Vec2::ZERO);
        }
        self.t = t;
        let f = self.route.track(t);
        let (at, going) = (self.centre + f.at, dir(f.heading) * f.speed + self.drift);
        let y = aircraft_flight::told_height(world, sky, at, going, self.route.height(t + ANSWER_SECS));
        self.trim.follow(y, aircraft_flight::lean_into(f.turning), secs);
        (Vec3::new(at.x, self.trim.y, at.y), self.trim.rotation(going.x.atan2(going.y), going.length()))
    }
}

/// Fly the plane of every reconnaissance call, and open the flares of Early Warning.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_recon_calls(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    fx: Option<Res<ExplosionFxAssets>>,
    interp: Option<Res<SimPoseInterpolation>>,
    sky: Option<Res<Skyline>>,
    mut vfx: ResMut<CombatVfxState>,
    (mut watch, mut flown, mut flares): (Local<ReconWatch>, Local<HashSet<ReconKey>>, Local<HashMap<ReconKey, u32>>),
    mut planes: Query<(Entity, &mut ReconPlaneVisual, &mut Transform)>,
) {
    let world = &sim.world;
    if watch.calls().is_empty() && planes.is_empty() && world.recon_reveals.is_empty() && followed(world).next().is_none() {
        return;
    }
    watch.update(world);
    let (calls, sky) = (watch.calls(), sky.as_deref());
    let alive = |k: &ReconKey| calls.iter().any(|c| c.key == *k);
    flown.retain(alive);
    flares.retain(|k, _| alive(k));
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);
    let dt = if sim.paused { 0.0 } else { time.delta_secs().clamp(0.0, 0.1) };

    for (ent, mut v, mut tf) in &mut planes {
        let (t, over) = match calls.iter().find(|c| c.key == v.key) {
            Some(c) => (c.elapsed() + lead, Vec2::new(c.x, c.z)),
            None => {
                let t = v.t;
                v.route.cut_short(t);
                (t + dt, v.centre)
            }
        };
        if v.route.is_home(t) {
            commands.entity(ent).despawn_recursive();
            continue;
        }
        (tf.translation, tf.rotation) = v.fly(world, sky, t, over);
    }
    for c in calls {
        if c.kind == ReconKind::Flares {
            let due = (c.elapsed() / WARNING_FLARE_GAP_SECS) as u32 + 1;
            let opened = flares.entry(c.key).or_insert(due - 1);
            if *opened < due {
                let (x, z) = warning_flare_spot(c, *opened);
                *opened = due;
                spawn_kit_flare(&mut commands, &shared, &mut vfx, world, x, z);
            }
            continue;
        }
        if !flown.insert(c.key) {
            continue;
        }
        let Some(owner) = world.players.iter().find(|p| p.team == c.team) else { continue };
        let plane = c.plane.unwrap_or_else(|| recon_plane_of(owner.faction));
        let (route, t) = (ReconRoute::new(c, (owner.hq_x, owner.hq_z), plane.flight()), c.elapsed() + lead);
        if route.is_home(t) {
            continue;
        }
        let over = Vec2::new(c.x, c.z);
        let mut v = ReconPlaneVisual::new(c.key, route, over);
        let (pos, rot) = v.fly(world, sky, t, over);
        let root = commands
            .spawn((
                Transform::from_translation(pos).with_rotation(rot),
                Visibility::Visible,
                v,
                crate::minimap::PlaneOnMap { team: c.team },
                MapScopedEntity,
            ))
            .id();
        battle_fx::spawn_plane_body(&mut commands, &shared, unit_lib.as_deref(), fx.as_deref(), plane.kind, root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(radius: f32, secs: f32) -> ReconReveal {
        ReconReveal { team: 0, x: 20.0, z: -10.0, radius, remaining_secs: secs }
    }

    fn call(radius: f32, secs: f32) -> ReconCall {
        let mut w = crate::m20_replay_tests::flat_world(85);
        w.recon_reveals = vec![lit(radius, secs)];
        let mut watch = ReconWatch::default();
        watch.update(&w);
        watch.calls()[0]
    }

    /// Each call as retail answers it.
    #[test]
    fn a_recon_call_is_told_from_a_flare_and_a_marked_target() {
        use ReconKind::*;
        for (what, radius, secs, want) in [
            ("recon_loiter, il-2_recon, recon_plane", 75.0, 60.0, Some(Circle)),
            ("major_quick_recon_run_improved", 75.0, 12.0, Some(Circle)),
            ("major_quick_recon_run", 40.0, 12.0, Some(Pass)),
            ("aerial_superiority_recon_plane", 50.0, 15.0, Some(Pass)),
            ("allied_strategic_bombing's Typhoon", 50.0, 20.0, Some(Pass)),
            ("early_warning", 40.0, 60.0, Some(Flares)),
            // Its plane keeps over the vehicle, not over this circle.
            ("mark_vehicle", 30.0, 60.0, None),
            ("a mortar's flare", poz2_sim::KIT_FLARE_REVEAL_RADIUS_M, poz2_sim::KIT_FLARE_REVEAL_SECS, None),
            ("a tripwire flare", poz2_sim::TRIPWIRE_FLARE_REVEAL_RADIUS_M, 20.0, None),
            ("lit for good", 80.0, 1.0e6, None),
            ("a smoke plane's own eyes", 41.4, 0.1875, None),
            ("the eyes of a spotter plane", 70.0, 0.1875, None),
            ("an interrogation", 1000.0, 10.0, None),
        ] {
            assert_eq!(recon_kind(&lit(radius, secs)), want, "{what}");
        }
    }

    /// The clock of a call runs with the sim's, and starts over when it is made again.
    #[test]
    fn a_call_is_followed_until_it_is_made_again() {
        let mut w = crate::m20_replay_tests::flat_world(85);
        let mut watch = ReconWatch::default();
        w.recon_reveals = vec![lit(75.0, 60.0), lit(30.0, 60.0)];
        watch.update(&w);
        assert_eq!(watch.calls().len(), 1);
        w.recon_reveals[0].remaining_secs = 41.0;
        watch.update(&w);
        assert_eq!(watch.calls()[0].elapsed(), 19.0);
        w.recon_reveals[0].remaining_secs = 60.0;
        watch.update(&w);
        assert_eq!(watch.calls()[0].elapsed(), 0.0);
        w.recon_reveals.clear();
        watch.update(&w);
        assert!(watch.calls().is_empty());
    }

    /// At 60 frames a second a plane never jumps, turns on the spot or snaps upright, and it
    /// points the way it flies, over a call as over a vehicle on the move.
    #[test]
    fn a_recon_plane_flies_without_a_jump() {
        let world = crate::m20_replay_tests::flat_world(85);
        let ground = world.height_at(0.0, 0.0);
        for faction in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::British] {
            let plane = recon_plane_of(faction);
            for (radius, secs, drives) in [(75.0, 60.0, 0.0), (75.0, 12.0, 0.0), (50.0, 15.0, 0.0), (40.0, 12.0, 0.0), (70.0, 45.0, 7.0)] {
                let c = call(radius, secs);
                let what = format!("{faction:?}, {radius} m");
                let route = ReconRoute::new(&c, (-120.0, 40.0), plane.flight());
                let start = Vec2::new(c.x, c.z);
                let mut v = ReconPlaneVisual::new(c.key, route, start);
                let dt = 1.0 / 60.0;
                let mut last = v.fly(&world, None, 0.0, start);
                let first = last.0;
                let (mut nearest, mut t, mut over) = (f32::MAX, dt, start);
                while !route.is_home(t) {
                    // The vehicle drives and stops.
                    if (t / 9.0) as u32 % 2 == 1 {
                        over.x += drives * dt;
                    }
                    let (pos, rot) = v.fly(&world, None, t, over);
                    let step = pos - last.0;
                    let mps = step.length() * 60.0;
                    assert!((plane.flight().speed - 9.0..plane.flight().speed + 9.0).contains(&mps), "{what} at {t} s: {mps} m/s");
                    assert!(rot.angle_between(last.1) < 0.03, "{what} at {t} s: turns {} rad", rot.angle_between(last.1));
                    let nose = rot * Vec3::Z;
                    assert!(nose.dot(step.normalize()) > 0.99, "{what} at {t} s: slides sideways");
                    assert!((17.0..75.0).contains(&(pos.y - ground)), "{what} at {t} s: {} m up", pos.y - ground);
                    nearest = nearest.min(Vec2::new(pos.x, pos.z).distance(over));
                    last = (pos, rot);
                    t += dt;
                }
                assert!(nearest <= radius, "{what}: never nearer than {nearest} m");
                // It comes in from its own side and is well away when it is taken out of the sky.
                let from = Vec2::new(first.x, first.z) - start;
                assert!(from.dot(Vec2::new(-120.0, 40.0) - start) > 0.0 && from.length() > 150.0, "{what}: comes from {from}");
                assert!(Vec2::new(last.0.x, last.0.z).distance(over) > 150.0, "{what}: vanishes overhead");
            }
        }
    }

    /// A marked vehicle has a plane over it that goes where it goes, and so has a British
    /// command vehicle; what the sim sees by from tick to tick is no call.
    #[test]
    fn a_plane_keeps_over_a_marked_vehicle() {
        let mut w = crate::m20_replay_tests::flat_world(85);
        let id = w.spawn_squad(1, poz2_sim::SquadRole::LightTank).unwrap();
        let mut watch = ReconWatch::default();
        // The kits' marks last half as long at most and send nobody.
        w.m23.marked.insert(id, 30.0);
        watch.update(&w);
        assert!(watch.calls().is_empty(), "{:?}", watch.calls());
        w.m23.marked.insert(id, 60.0);
        w.m72.spotter_planes.insert(id, 45.0);
        for k in 0..4 {
            w.recon_reveals = vec![ReconReveal { team: 1, x: k as f32, z: 0.0, radius: 70.0, remaining_secs: 0.1875 }];
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (10.0 * k as f32, 5.0);
            watch.update(&w);
            assert_eq!(watch.calls().len(), 2, "{:?}", watch.calls());
            assert!(watch.calls().iter().all(|c| c.x == 10.0 * k as f32 && c.kind == ReconKind::Circle));
        }
        let kinds: Vec<_> = watch.calls().iter().map(|c| (c.team, c.plane.unwrap().kind)).collect();
        assert!(kinds.contains(&(0, AircraftKind::Il2)) && kinds.contains(&(1, AircraftKind::Typhoon)), "{kinds:?}");
        w.squads.remove(&id);
        w.m23.marked.clear();
        w.m72.spotter_planes.clear();
        w.recon_reveals.clear();
        watch.update(&w);
        assert!(watch.calls().is_empty());
    }
}
