//! The last metre of a tank that is knocked out.
//!
//! A living hull is drawn between two ticks of the sim, a little behind it; its wreck stands
//! where the sim has it. So a tank killed on the move jumped ahead by up to a tick's drive the
//! moment it died, and its turret snapped to where the wreck has it. Here the wreck takes over
//! from the pose the hull was last drawn in, and runs out, sags and turns its gun aside from
//! there, frame by frame.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SquadId, TankWreck};

use crate::battlefield_jump::BattleTime;
use crate::battle_fx::hull_settle_lift;
use crate::{SimResource, SquadVisual, TankTurretVisual};

/// Seconds a hull rolls on after it is knocked out.
pub(crate) const RUN_OUT_SECS: f32 = 0.7;
/// Seconds a turret that stays on takes to sag onto its ring, and its gun to droop.
pub(crate) const SAG_SECS: f32 = 0.6;
/// A wreck is that of a hull last drawn no further away than this (m).
const SAME_HULL_M: f32 = 6.0;
/// How long (s) the last pose of a hull that is gone is kept.
const KEEP_SECS: f32 = 1.0;

/// How a hull was last drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LastHull {
    pub at: Transform,
    /// Its turret, in the hull.
    pub turret: Quat,
    stem: String,
    gone_secs: f32,
}

#[derive(Resource, Default)]
pub(crate) struct LastHulls(HashMap<SquadId, LastHull>);

impl LastHulls {
    /// The hull `wreck` was, if it was drawn a moment ago.
    pub(crate) fn take(&mut self, wreck: &TankWreck) -> Option<LastHull> {
        let away = |h: &LastHull| h.at.translation.xz().distance(Vec2::new(wreck.x, wreck.z));
        let (&id, _) = self
            .0
            .iter()
            .filter(|(_, h)| h.stem == wreck.retail_squad && away(h) < SAME_HULL_M)
            .min_by(|(_, a), (_, b)| (b.gone_secs > 0.0).cmp(&(a.gone_secs > 0.0)).then(away(a).total_cmp(&away(b))))?;
        self.0.remove(&id)
    }
}

/// Notes, at the end of a frame, where every hull was drawn in it.
pub(crate) fn remember_hulls(
    time: BattleTime,
    sim: Res<SimResource>,
    mut last: ResMut<LastHulls>,
    hulls: Query<(&SquadVisual, &GlobalTransform)>,
    turrets: Query<(&TankTurretVisual, &Transform, &GlobalTransform)>,
) {
    let dt = time.frame_secs(0.25);
    for h in last.0.values_mut() {
        h.gone_secs += dt;
    }
    let mut note = |id: SquadId, at: Transform, turret: Quat| {
        if let Some(sq) = sim.world.squads.get(&id).filter(|sq| sq.role.is_vehicle()) {
            let h = last.0.entry(id).or_insert_with(|| LastHull {
                at,
                turret,
                stem: sq.retail_squad.clone(),
                gone_secs: 0.0,
            });
            (h.at, h.turret, h.gone_secs) = (at.with_scale(Vec3::ONE), turret, 0.0);
        }
    };
    for (hull, at) in &hulls {
        note(hull.squad_id, at.compute_transform(), Quat::IDENTITY);
    }
    for (turret, own, at) in &turrets {
        let hull = at.to_matrix() * own.to_matrix().inverse();
        note(turret.squad_id, Transform::from_matrix(hull), own.rotation);
    }
    last.0.retain(|_, h| h.gone_secs < KEEP_SECS);
}

/// A hull that was knocked out on its way: it rolls on to where its wreck stands, kicked up by
/// the blast and settling onto its suspension.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct RunOut {
    pub from: Transform,
    pub rest: Transform,
}

impl RunOut {
    /// Its pose `age` seconds after the hit.
    pub(crate) fn pose(&self, age: f32) -> Transform {
        let mut at = eased(&self.from, &self.rest, age / RUN_OUT_SECS);
        at.translation.y += hull_settle_lift(age);
        at
    }
}

/// Something of a wreck that sags from one pose to another where it is.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct Sag {
    pub age: f32,
    pub from: Transform,
    pub rest: Transform,
}

/// Between two poses, fast at first and slowing down.
fn eased(from: &Transform, to: &Transform, u: f32) -> Transform {
    let left = 1.0 - u.clamp(0.0, 1.0);
    if left <= 0.0 {
        return *to;
    }
    let u = 1.0 - left * left;
    Transform {
        translation: from.translation.lerp(to.translation, u),
        rotation: from.rotation.slerp(to.rotation, u),
        scale: to.scale,
    }
}

pub(crate) fn sag_wrecks(time: BattleTime, mut commands: Commands, mut parts: Query<(Entity, &mut Sag, &mut Transform)>) {
    for (part, mut sag, mut at) in &mut parts {
        sag.age += time.frame_secs(0.25);
        *at = eased(&sag.from, &sag.rest, sag.age / SAG_SECS);
        if sag.age >= SAG_SECS {
            commands.entity(part).remove::<Sag>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a hull drawn at 8 m/s, a metre short of its wreck: no frame moves it further than
    /// it drove before, it never goes back, and it ends exactly where the wreck stands.
    #[test]
    fn a_hull_rolls_on_from_where_it_was_drawn() {
        let from = Transform::from_xyz(0.0, 0.0, -1.0).with_rotation(Quat::from_rotation_y(0.1));
        let run = RunOut { from, rest: Transform::from_xyz(0.0, -0.06, 0.0) };
        assert!(run.pose(0.0).translation.distance(from.translation) < 1e-3, "it starts where it was drawn");
        let dt = 1.0 / 60.0;
        let (mut at, mut frames) = (run.pose(0.0), 0);
        for k in 1..=60 {
            let now = run.pose(k as f32 * dt);
            let step = now.translation.z - at.translation.z;
            assert!((-1e-5..8.0 * dt).contains(&step), "frame {k} moves it {step} m");
            assert!((now.translation.y - at.translation.y).abs() < 0.15, "frame {k} throws it");
            frames += usize::from(step > 1e-4);
            at = now;
        }
        assert!(frames > 30, "in motion for {frames} frames, not a few jumps");
        assert_eq!(at, run.rest);
    }

    #[test]
    fn a_wreck_finds_the_hull_it_was() {
        let hull = |x: f32, stem: &str, gone_secs| LastHull {
            at: Transform::from_xyz(x, 0.0, 0.0),
            turret: Quat::from_rotation_y(1.0),
            stem: stem.into(),
            gone_secs,
        };
        let mut last = LastHulls::default();
        last.0.insert(1, hull(1.5, "tiger", 0.02));
        last.0.insert(2, hull(0.5, "tiger", 0.0));
        last.0.insert(3, hull(0.1, "ostwind", 0.02));
        let wreck = |x: f32| TankWreck {
            id: 9,
            faction: poz2_sim::Faction::Wehrmacht,
            role: poz2_sim::SquadRole::LightTank,
            display_name: "Tiger".into(),
            x,
            z: 0.0,
            yaw: 0.0,
            retail_squad: "tiger".into(),
        };
        assert_eq!(last.take(&wreck(0.0)).unwrap().at.translation.x, 1.5, "the one that is gone, not its neighbour");
        assert!(last.take(&wreck(40.0)).is_none());
    }
}
