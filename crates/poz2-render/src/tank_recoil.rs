//! Hulls that rock when a round strikes them or their own gun fires.
//!
//! JD: a tank hit by an anti-tank round should visibly take the blow. The hull is a weight on
//! springs: a hit pushes its top the way the round was flying, its own shot pushes it away
//! from the muzzle, and either way it swings back and settles within about a second. The rock
//! is only drawn; the sim's hull never moves.

use bevy::prelude::*;
use poz2_sim::{ShotEvent, SimWorld, SquadId};

use crate::{CombatVfxParticle, CombatVfxState, MapScopedEntity, MuzzleLightPool, SharedAssets, SimResource, SquadVisual};

/// Spring stiffness and damping of the hull (per second squared, per second): about 1.7
/// swings a second, dying out within three.
const SPRING: f32 = 115.0;
const DAMPING: f32 = 6.0;
/// The most a hull tips (rad), however many rounds strike at once.
const MAX_TIP_RAD: f32 = 0.11;
/// Tipping speed (rad/s) a 76 mm round that goes through gives a medium hull.
const HIT_KICK: f32 = 0.95;
/// Share of it when the round glances off.
const DEFLECTED_SHARE: f32 = 0.7;
/// Tipping speed a medium hull takes from firing its own 76 mm gun.
const FIRE_KICK: f32 = 0.36;
/// Hitpoints of the hull those kicks are for; heavier ones move less.
const MEDIUM_HULL_HP: f32 = 640.0;
/// How near a shot's end a vehicle must stand to be what it struck.
const STRUCK_WITHIN_M: f32 = 3.0;

/// How far a hull is tipped off its suspension's rest, and how fast.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct HullRock {
    /// Tip of the hull's top to its left and ahead (rad).
    tip: Vec2,
    speed: Vec2,
    /// The tip in the transform now, taken out again before the suspension eases it.
    applied: Quat,
}

impl HullRock {
    /// Push the hull's top along world direction `dir` at `speed` rad/s.
    pub(crate) fn kick(&mut self, hull_yaw: f32, dir: Vec2, speed: f32) {
        let ahead = Vec2::new(hull_yaw.sin(), hull_yaw.cos());
        // Left of a hull facing +Z is +X.
        let left = Vec2::new(ahead.y, -ahead.x);
        self.speed += Vec2::new(dir.dot(left), dir.dot(ahead)) * speed;
    }

    pub(crate) fn step(&mut self, dt: f32) {
        // Short steps: a slow frame must not make the spring overshoot.
        let steps = (dt / 0.01).ceil().clamp(1.0, 20.0);
        let h = dt / steps;
        for _ in 0..steps as usize {
            self.speed += (self.tip * -SPRING - self.speed * DAMPING) * h;
            self.tip = (self.tip + self.speed * h).clamp_length_max(MAX_TIP_RAD);
        }
        if self.tip.length() < 1.0e-4 && self.speed.length() < 1.0e-3 {
            (self.tip, self.speed) = (Vec2::ZERO, Vec2::ZERO);
        }
    }

    /// The hull's rotation as the suspension left it, without the tip drawn last frame.
    pub(crate) fn without(&self, drawn: Quat) -> Quat {
        drawn * self.applied.inverse()
    }

    /// `rest` tipped as the hull now is.
    pub(crate) fn onto(&mut self, rest: Quat) -> Quat {
        self.applied = Quat::from_euler(EulerRot::YXZ, 0.0, self.tip.y, -self.tip.x);
        rest * self.applied
    }
}

/// How hard a round kicks, for the bore of its gun (a 76 mm one is 1).
fn round_weight(world: &SimWorld, shot: &ShotEvent) -> f32 {
    if hollow_charge(shot) {
        return 0.8;
    }
    let k = crate::weapon_caliber_mm(shot.weapon_stem.as_str()).map(|mm| mm / 76.0);
    let k = k.unwrap_or_else(|| {
        let from = Vec2::new(shot.from.0, shot.from.1);
        if world.field_defenses.iter().any(|d| Vec2::new(d.x, d.z).distance(from) < 2.0) {
            1.3
        } else if world.buildings.iter().any(|b| Vec2::new(b.x, b.z).distance(from) < 2.0) {
            0.4
        } else {
            crate::cannon_smoke_scale(world, shot)
        }
    });
    (k * k).clamp(0.08, 1.8)
}

/// How much a hull of these hitpoints moves for a kick, against a medium tank.
fn hull_give(hp: f32) -> f32 {
    (MEDIUM_HULL_HP / hp.max(1.0)).sqrt().clamp(0.65, 1.35)
}

/// A bazooka, Panzerschreck, PIAT or Panzerfaust round: no cannon to the sim, but it rocks
/// a hull all the same.
fn hollow_charge(shot: &ShotEvent) -> bool {
    crate::handheld_at::launcher_round(shot).is_some()
}

/// How hard an infantry snare rocks `struck` (a snare is no shot to the sim).
pub(crate) fn snare_kick(struck: &poz2_sim::Squad) -> f32 {
    HIT_KICK * 0.8 * hull_give(struck.hp_per_model)
}

/// One blow on a hull.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HullBlow {
    pub(crate) squad: SquadId,
    /// The way the round flew.
    pub(crate) dir: Vec2,
    /// Tipping speed it gives (rad/s).
    pub(crate) speed: f32,
    pub(crate) penetrated: bool,
    /// Seconds until the drawn round gets there.
    pub(crate) after: f32,
    /// Whether the viewer may see the spark.
    pub(crate) seen: bool,
}

/// The vehicle a shot struck and how it rocks it, if it was such a round.
pub(crate) fn hull_blow(world: &SimWorld, shot: &ShotEvent, viewer: Option<u8>) -> Option<HullBlow> {
    if !shot.hit || !(shot.is_cannon || hollow_charge(shot)) {
        return None;
    }
    let (from, to) = (Vec2::new(shot.from.0, shot.from.1), Vec2::new(shot.to.0, shot.to.1));
    let struck = world
        .squads
        .values()
        .filter(|s| s.role.is_vehicle() && s.models > 0 && s.team != shot.team)
        .map(|s| (s, Vec2::new(s.x, s.z).distance(to)))
        .filter(|(_, d)| *d < STRUCK_WITHIN_M)
        .min_by(|a, b| a.1.total_cmp(&b.1))?
        .0;
    let share = if shot.penetrated { 1.0 } else { DEFLECTED_SHARE };
    let towed = crate::at_gun_muzzle(world, shot, None).is_some();
    Some(HullBlow {
        squad: struck.id,
        dir: (to - from).normalize_or_zero(),
        speed: HIT_KICK * share * round_weight(world, shot) * hull_give(struck.hp_per_model),
        penetrated: shot.penetrated,
        // A round that is drawn flying lands its blow when it gets there.
        after: match crate::handheld_at::launcher_round(shot) {
            Some(round) => round.flight_secs(from.distance(to)),
            None if towed => crate::at_gun::at_round_flight_secs(from.distance(to)),
            None => 0.0,
        },
        seen: crate::shot_fx_seen(world, viewer, shot),
    })
}

/// The kick a vehicle's own gun gives it this tick: away from where the gun points.
pub(crate) fn firing_kick(sq: &poz2_sim::Squad) -> (Vec2, f32) {
    let yaw = crate::rendered_turret_yaw(sq);
    let k = crate::cannon_smoke_scale_for(sq);
    (-Vec2::new(yaw.sin(), yaw.cos()), FIRE_KICK * k * k.min(1.3) * hull_give(sq.hp_per_model))
}

/// Blows on their way, and the last tick read.
#[derive(Default)]
pub(crate) struct PendingBlows {
    tick: Option<u64>,
    blows: Vec<HullBlow>,
}

/// Rocks every hull a round strikes, with a flash and a shower of sparks off its plate.
pub(crate) fn rock_struck_hulls(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    shared: Option<Res<SharedAssets>>,
    mut vfx: ResMut<CombatVfxState>,
    mut lights: Option<ResMut<MuzzleLightPool>>,
    mut pending: Local<PendingBlows>,
    mut hulls: Query<(&mut SquadVisual, &Transform)>,
) {
    let world = &sim.world;
    for blow in &mut pending.blows {
        blow.after -= time.delta_secs();
    }
    if pending.tick != Some(world.tick) {
        pending.tick = Some(world.tick);
        let viewer = crate::pov_team(sim.fog_pov);
        pending.blows.extend(world.last_shots.iter().filter_map(|s| hull_blow(world, s, viewer)));
    }
    if pending.blows.iter().all(|b| b.after > 0.0) {
        return;
    }
    let landed: Vec<HullBlow> = pending.blows.iter().copied().filter(|b| b.after <= 0.0).collect();
    pending.blows.retain(|b| b.after > 0.0);
    for (mut hull, tf) in &mut hulls {
        let id = hull.squad_id;
        for blow in landed.iter().filter(|b| b.squad == id) {
            let yaw = world.squads.get(&blow.squad).map_or(0.0, |s| s.facing_yaw);
            hull.rock.kick(yaw, blow.dir, blow.speed);
            if let Some(shared) = shared.as_deref().filter(|_| blow.seen) {
                let at = tf.translation + Vec3::new(-blow.dir.x * 1.9, 1.35, -blow.dir.y * 1.9);
                spawn_plate_sparks(&mut commands, shared, &mut vfx, at, blow);
                if let Some(pool) = lights.as_deref_mut() {
                    pool.flash(at, 420_000.0, 11.0, 0.08);
                }
            }
        }
    }
}

/// A round on steel: a white flash that is gone in a blink, and hot flecks thrown back off
/// the plate. One that glances off throws more of them, onward along its flight.
fn spawn_plate_sparks(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, at: Vec3, blow: &HullBlow) {
    let mut fleck = |vel: Vec3, secs: f32, scale: f32, gravity: f32| {
        commands.spawn((
            Mesh3d(shared.vfx_sphere_mesh.clone()),
            MeshMaterial3d(shared.mat_muzzle_flash.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(scale)),
            bevy::pbr::NotShadowCaster,
            CombatVfxParticle {
                vel,
                age: 0.0,
                max_age: secs,
                start_scale: scale,
                end_scale: scale * 0.15,
                gravity,
                spin: 0.0,
            },
            MapScopedEntity,
        ));
    };
    fleck(Vec3::ZERO, 0.07, 0.95, 0.0);
    let (count, along) = if blow.penetrated { (6, -5.0) } else { (10, 6.0) };
    for _ in 0..count {
        let spread = Vec3::new(vfx.next_f32() - 0.5, vfx.next_f32(), vfx.next_f32() - 0.5) * 7.0;
        let vel = Vec3::new(blow.dir.x, 0.0, blow.dir.y) * along * (0.5 + vfx.next_f32()) + spread + Vec3::Y * 1.5;
        fleck(vel, 0.22 + vfx.next_f32() * 0.25, 0.11, 14.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::SquadRole;

    fn up_after(yaw: f32, dir: Vec2) -> (Vec3, Vec3) {
        let mut rock = HullRock::default();
        rock.kick(yaw, dir, HIT_KICK);
        for _ in 0..8 {
            rock.step(1.0 / 60.0);
        }
        let rest = Quat::from_rotation_y(yaw);
        let drawn = rock.onto(rest);
        assert!(rock.without(drawn).angle_between(rest) < 1e-3, "taken out again");
        (drawn * Vec3::Y, drawn * Vec3::Z)
    }

    /// The top of the hull goes the way the round flew, whichever way the hull faces.
    #[test]
    fn a_hit_tips_the_hull_along_the_flight_of_the_round() {
        for yaw in [0.0, 1.1, -2.4] {
            for dir in [Vec2::X, Vec2::NEG_Y, Vec2::new(0.6, 0.8)] {
                let (up, _) = up_after(yaw, dir);
                let tipped = Vec2::new(up.x, up.z);
                assert!(tipped.normalize().dot(dir) > 0.99, "yaw {yaw} {dir}: {tipped}");
                assert!(tipped.length() > 0.03, "visible: {tipped}");
            }
        }
        // Struck from the front: the nose goes up.
        let (_, nose) = up_after(0.0, Vec2::NEG_Y);
        assert!(nose.y > 0.03, "{nose}");
    }

    #[test]
    fn a_rocked_hull_swings_back_and_settles() {
        let mut rock = HullRock::default();
        rock.kick(0.0, Vec2::Y, HIT_KICK * 3.0);
        let mut swung_back = false;
        for _ in 0..240 {
            rock.step(1.0 / 60.0);
            assert!(rock.tip.length() <= MAX_TIP_RAD + 1e-5);
            swung_back |= rock.tip.y < -0.005;
        }
        assert!(swung_back, "past level once");
        assert_eq!(rock.tip, Vec2::ZERO);
        // A long frame leaves it finite and small.
        rock.kick(0.0, Vec2::Y, HIT_KICK);
        rock.step(0.1);
        assert!(rock.tip.is_finite() && rock.tip.length() <= MAX_TIP_RAD);
    }

    #[test]
    fn rounds_rock_the_tank_they_hit_and_no_other() {
        let mut w = crate::m20_replay_tests::flat_world(3);
        w.squads.clear();
        let gun = w.spawn_squad(0, SquadRole::LightTank).expect("tank");
        let struck = w.spawn_squad(1, SquadRole::LightTank).expect("tank");
        let next = w.spawn_squad(1, SquadRole::LightTank).expect("tank");
        for (id, x) in [(gun, 0.0), (struck, 30.0), (next, 36.0)] {
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (x, 0.0);
        }
        let shot = ShotEvent {
            from: (0.0, 0.0),
            to: (30.0, 0.0),
            team: w.squads[&gun].team,
            is_cannon: true,
            hit: true,
            penetrated: true,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
        };
        let through = hull_blow(&w, &shot, None).expect("a blow");
        assert_eq!((through.squad, through.dir), (struck, Vec2::X));
        assert_eq!(through.after, 0.0);
        let glanced = hull_blow(&w, &ShotEvent { penetrated: false, ..shot }, None).unwrap();
        assert!(glanced.speed < through.speed && glanced.speed > 0.0);
        assert_eq!(hull_blow(&w, &ShotEvent { hit: false, ..shot }, None), None, "a miss");
        assert_eq!(hull_blow(&w, &ShotEvent { is_cannon: false, ..shot }, None), None, "small arms");
        // A heavy hull takes it better.
        w.squads.get_mut(&struck).unwrap().hp_per_model = 1280.0;
        assert!(hull_blow(&w, &shot, None).unwrap().speed < through.speed);
        // Firing pushes the hull away from where its gun points, and less than a hit.
        let s = w.squads.get_mut(&gun).unwrap();
        s.turret_yaw = s.facing_yaw;
        let (dir, speed) = firing_kick(s);
        assert!(dir.dot(Vec2::new(s.facing_yaw.sin(), s.facing_yaw.cos())) < -0.99);
        assert!(speed > 0.05 && speed < through.speed, "{speed}");
    }
}
