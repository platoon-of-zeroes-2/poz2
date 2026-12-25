//! A man who is killed falls where he stood.
//!
//! His body used to be laid where the *last* man on the squad's list had stood, facing as the
//! squad did give or take a third of a right angle, a head taller, and upright whatever he had
//! been doing: one soldier vanished and a stranger rose a few metres off and fell over. Now
//! the dead are known by name ([`crate::walk_motion::Footsteps`]) and each starts to fall in the
//! spot, the facing and the pose he was last drawn in. He falls the way the blow pushed him,
//! and comes to rest on the slope he fell on.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SimWorld, Squad, SquadId};

use crate::{UnitArtKind, anim::SoldierClipId, air_drops::Jump, soldier_pose::BodyEase, walk_motion::{feet, same_men}, wrap_pi};

/// A soldier gone from his squad since the last frame, as he was drawn in it.
#[derive(Debug, Clone)]
pub(crate) struct FallenMan {
    /// His place on the squad's list when he was last drawn.
    pub slot: usize,
    pub feet: Vec3,
    /// Which way he faced, and his lean.
    pub stance: Quat,
    /// His body, when a skeleton drove it.
    pub kind: Option<UnitArtKind>,
    /// He lay on the ground.
    pub lying: bool,
    /// Every joint of his skeleton, in the skeleton's order, and the way they were going.
    pub pose: Vec<Transform>,
    pub ease: BodyEase,
    /// The rest of his jump: he was shot on his lines, or lands where nobody can.
    pub jump: Option<Jump>,
}

impl FallenMan {
    /// Where he stood and the way he faced, on the map.
    pub fn spot(&self) -> (f32, f32, f32) {
        let ahead = self.stance * Vec3::Z;
        (self.feet.x, self.feet.z, ahead.x.atan2(ahead.z))
    }
}

/// Everybody who left his squad since the last frame, for `sync_corpses_and_gore`.
#[derive(Resource, Default)]
pub(crate) struct Fallen(HashMap<SquadId, Vec<FallenMan>>);

impl Fallen {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn add(&mut self, squad: SquadId, man: FallenMan) {
        self.0.entry(squad).or_default().push(man);
    }

    /// The `killed` among those who left `squad`. `walked` more went over to another squad
    /// alive: the simulation sends the last men on the list.
    pub fn take(&mut self, squad: SquadId, killed: usize, walked: usize) -> Vec<FallenMan> {
        let mut men = self.0.remove(&squad).unwrap_or_default();
        men.sort_by_key(|m| m.slot);
        men.truncate(men.len().saturating_sub(walked).min(killed));
        men
    }
}

/// Where every soldier of `sq` stands, from the middle of the squad, in the order of its list.
pub(crate) fn places(sq: &Squad) -> Vec<Vec2> {
    (0..sq.models as usize).map(|slot| feet(sq, slot) - Vec2::new(sq.x, sq.z)).collect()
}

/// M86: which places on a squad's list the `killed` who were not on the screen ([`Fallen`]) had:
/// it stood at `was` a frame ago and stands at `now` (nowhere, when it is gone). The simulation
/// takes a dead man off the list wherever he is on it and the rest move up, so he is the one
/// whose place nobody has now, not the last on the list. `walked` more left alive, from the end
/// of the list, and the men at `seen` are laid already.
pub(crate) fn places_of_the_unseen(was: &[Vec2], now: &[Vec2], killed: usize, walked: usize, seen: &[usize]) -> Vec<usize> {
    let alive = same_men(was, now);
    let mut gone: Vec<usize> = (0..was.len()).filter(|&slot| !alive.contains(&Some(slot))).collect();
    gone.truncate(gone.len().saturating_sub(walked).min(killed + seen.len()));
    gone.retain(|slot| !seen.contains(slot));
    gone.truncate(killed);
    gone
}

/// How near (m) a shot has to end to a man to be the one that killed him.
const BLOW_REACH_M: f32 = 1.6;

/// Which way the blow that killed the man at `at` pushed him: along the shot, or away from the
/// blast. `None` when nothing the simulation tells about came near him.
pub(crate) fn blow(world: &SimWorld, at: Vec2) -> Option<Vec2> {
    let shot = world
        .last_shots
        .iter()
        .filter(|s| !s.is_cannon)
        .map(|s| (Vec2::from(s.to).distance(at), Vec2::from(s.to) - Vec2::from(s.from)))
        .filter(|(d, _)| *d < BLOW_REACH_M)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, push)) = shot {
        return push.try_normalize();
    }
    world
        .explosions
        .iter()
        .map(|e| (Vec2::new(e.x, e.z), e.radius))
        .filter(|(c, r)| c.distance(at) < r + 2.0)
        .min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)))
        .and_then(|(c, _)| (at - c).try_normalize())
}

/// The fall of a man facing `yaw` pushed towards `push`, by retail's own table
/// (`death/directional/death_stopped_normal_*`: forward at 0 and 45 degrees, to his right at
/// 90 and 135, back at 180 and 225, to his left at 270 and 315). `variant` picks where nobody
/// knows what hit him, and between the two forward falls.
pub(crate) fn fall_for(yaw: f32, push: Option<Vec2>, variant: usize) -> SoldierClipId {
    let forward = if variant.is_multiple_of(2) { SoldierClipId::DeathForward1 } else { SoldierClipId::DeathForward2 };
    let Some(push) = push else {
        return if variant % 3 == 2 { SoldierClipId::DeathBack1 } else { forward };
    };
    // Degrees round from the way he faces towards his right hand, which is at +x when he
    // faces +z (retail's own axes; the clips are checked against this in the tests below).
    let turn = wrap_pi(push.x.atan2(push.y) - yaw).to_degrees().rem_euclid(360.0);
    match ((turn + 22.5).rem_euclid(360.0) / 90.0) as usize {
        0 => forward,
        1 => SoldierClipId::DeathRight1,
        2 => SoldierClipId::DeathBack1,
        _ => SoldierClipId::DeathLeft1,
    }
}

/// Steepest ground a body is laid along; on anything steeper it lies as on this.
const LIE_ALONG_UP_TO: f32 = 35.0;

/// The turn that lays something flat on level ground flat on the ground at `(x, z)`.
pub(crate) fn along_the_ground(ground: impl Fn(f32, f32) -> f32, x: f32, z: f32) -> Quat {
    const REACH_M: f32 = 0.7;
    let rise = |dx: f32, dz: f32| (ground(x + dx, z + dz) - ground(x - dx, z - dz)) / (2.0 * REACH_M);
    let slope = Vec2::new(rise(REACH_M, 0.0), rise(0.0, REACH_M)).clamp_length_max(LIE_ALONG_UP_TO.to_radians().tan());
    if !slope.is_finite() {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_arc(Vec3::Y, Vec3::new(-slope.x, 1.0, -slope.y).normalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn man(slot: usize) -> FallenMan {
        FallenMan {
            slot,
            feet: Vec3::new(slot as f32, 0.5, 2.0),
            stance: Quat::from_rotation_y(1.0),
            kind: None,
            lying: false,
            pose: Vec::new(),
            ease: BodyEase::default(),
            jump: None,
        }
    }

    /// A blow from any side throws a man away from it, whichever way he faces.
    #[test]
    fn m85_a_man_falls_the_way_he_was_pushed() {
        use SoldierClipId::*;
        for yaw in [0.0f32, 0.7, 2.5, -1.9, 3.1] {
            for (round, falls) in
                [(0.0f32, DeathForward1), (45.0, DeathForward1), (90.0, DeathRight1), (135.0, DeathRight1), (180.0, DeathBack1), (225.0, DeathBack1), (270.0, DeathLeft1), (315.0, DeathLeft1)]
            {
                let way = yaw + round.to_radians();
                let push = Vec2::new(way.sin(), way.cos());
                assert_eq!(fall_for(yaw, Some(push), 0), falls, "facing {yaw}, pushed {round} degrees to his right");
            }
        }
        // Two forward falls, so that a squad cut down together does not fall in step.
        assert_eq!(fall_for(0.0, Some(Vec2::Y), 1), DeathForward2);
        // Nobody knows what hit him: he falls all the same.
        for v in 0..12 {
            assert!(matches!(fall_for(0.3, None, v), DeathForward1 | DeathForward2 | DeathBack1));
        }
    }

    /// Retail's clips carry a man where the table says: checked on the clips themselves.
    #[test]
    fn m85_retail_falls_go_where_the_table_sends_them() {
        use SoldierClipId::*;
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let bones = crate::soldier_film_tests::soldier_bones(&vfs);
        let bank = crate::SoldierAnimBank::load_from_vfs(&vfs);
        let hips = bones.iter().position(|b| b.name.to_ascii_lowercase().ends_with("pelvis")).expect("he has hips");
        for (clip, way) in [
            (DeathForward1, Vec2::Y),
            (DeathForward2, Vec2::Y),
            (DeathBack1, Vec2::NEG_Y),
            (DeathRight1, Vec2::X),
            (DeathLeft1, Vec2::NEG_X),
        ] {
            let c = bank.clips.get(&clip).unwrap_or_else(|| panic!("{clip:?} is in the install"));
            let at = |u: f32| {
                let p = crate::soldier_film_tests::posed(&bones, c, u)[hips];
                (Vec2::new(p.x, p.z), p.y)
            };
            let ((from, up), (to, down)) = (at(0.0), at(1.0));
            assert!((to - from).normalize().dot(way) > 0.75, "{clip:?} goes {:?}", to - from);
            assert!(up > 0.8 && down < 0.35, "{clip:?} starts {up} m and ends {down} m up");
            assert_eq!(fall_for(0.0, Some(way), usize::from(clip == DeathForward2)), clip);
        }
    }

    /// The shot that ended nearest him pushed him along, else the blast he was in.
    #[test]
    fn m85_the_blow_is_the_shot_or_the_blast_that_reached_him() {
        let mut w = crate::m20_replay_tests::flat_world(85);
        let at = Vec2::new(4.0, 6.0);
        assert_eq!(blow(&w, at), None);
        w.explosions.push(poz2_sim::ExplosionEvent { x: 4.0, z: 3.0, radius: 5.0, remaining_secs: 0.4 });
        assert!(blow(&w, at).unwrap().distance(Vec2::Y) < 1.0e-5, "away from the blast");
        assert_eq!(blow(&w, Vec2::new(40.0, 6.0)), None, "a blast far away is none of his");
        let shot = |is_cannon: bool, to: (f32, f32)| poz2_sim::ShotEvent {
            from: (-20.0, 6.0),
            to,
            team: 1,
            is_cannon,
            hit: true,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: Default::default(),
        };
        w.last_shots.push(shot(false, (12.0, 6.0)));
        assert!(blow(&w, at).unwrap().distance(Vec2::Y) < 1.0e-5, "that shot went by");
        w.last_shots.push(shot(false, (4.3, 6.0)));
        assert!(blow(&w, at).unwrap().distance(Vec2::X) < 1.0e-5, "along the shot");
    }

    /// Of those who left, the first on the list were killed: the simulation moves the last
    /// ones to another squad.
    #[test]
    fn m85_the_dead_are_told_from_those_who_walked_over() {
        let mut f = Fallen::default();
        for slot in [4, 1, 5] {
            f.add(7, man(slot));
        }
        let slots = |men: Vec<FallenMan>| men.iter().map(|m| m.slot).collect::<Vec<_>>();
        assert_eq!(slots(f.take(7, 1, 2)), [1]);
        assert!(f.take(7, 3, 0).is_empty(), "each is taken once");
        f.add(7, man(2));
        f.add(7, man(0));
        assert_eq!(slots(f.take(7, 2, 0)), [0, 2]);
        f.add(7, man(3));
        f.clear();
        assert!(f.take(7, 1, 0).is_empty());
        let (x, z, yaw) = man(3).spot();
        assert!((x - 3.0).abs() < 1.0e-6 && (z - 2.0).abs() < 1.0e-6 && (yaw - 1.0).abs() < 1.0e-5);
    }

    /// M86: the dead whom nobody saw are the ones missing from the list, wherever they were on it.
    #[test]
    fn m86_the_unseen_dead_are_the_ones_missing_from_the_list() {
        let was: Vec<Vec2> = (0..6).map(|i| Vec2::new((i % 3) as f32 * 1.8, (i / 3) as f32 * 1.8)).collect();
        // Everybody but `dead`, a step on from where he was.
        let without = |dead: &[usize]| -> Vec<Vec2> {
            (0..6).filter(|i| !dead.contains(i)).map(|i| was[i] + Vec2::new(0.1, -0.05)).collect()
        };
        for a in 0..6 {
            assert_eq!(places_of_the_unseen(&was, &without(&[a]), 1, 0, &[]), [a]);
            for b in a + 1..6 {
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 2, 0, &[]), [a, b]);
                // One of the two was on the screen: only the other is left to lay.
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 1, 0, &[a]), [b]);
                assert_eq!(places_of_the_unseen(&was, &without(&[a, b]), 1, 0, &[b]), [a]);
            }
        }
        // The last two went over to a gun alive as the second man was killed.
        assert_eq!(places_of_the_unseen(&was, &without(&[1, 4, 5]), 1, 2, &[]), [1]);
        // The squad is gone: all of them.
        assert_eq!(places_of_the_unseen(&was, &[], 6, 0, &[]), [0, 1, 2, 3, 4, 5]);
        // A new man came in the moment another died.
        let mut now = without(&[2, 3]);
        now.push(Vec2::new(-9.0, 4.0));
        assert_eq!(places_of_the_unseen(&was, &now, 1, 0, &[]), [2]);
    }

    /// A body lies along the ground: level on level ground, along a slope, and never steeper
    /// than [`LIE_ALONG_UP_TO`].
    #[test]
    fn m85_a_body_lies_along_the_ground() {
        assert!(along_the_ground(|_, _| 3.0, 5.0, 5.0).angle_between(Quat::IDENTITY) < 1.0e-4);
        for deg in [8.0f32, 20.0, 34.0] {
            let rise = deg.to_radians().tan();
            for way in [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::new(0.6, -0.8)] {
                let q = along_the_ground(|x, z| rise * Vec2::new(x, z).dot(way), 12.0, -7.0);
                let (up_hill, level) = (q * Vec3::new(way.x, 0.0, way.y), q * Vec3::new(way.y, 0.0, -way.x));
                assert!((up_hill.y.asin().to_degrees() - deg).abs() < 0.05, "{deg} degrees towards {way}: {up_hill}");
                assert!(level.y.abs() < 1.0e-4, "across the slope he lies level: {level}");
            }
        }
        let wall = along_the_ground(|x, _| 50.0 * x, 0.0, 0.0);
        assert!((wall * Vec3::X).y.asin().to_degrees() < LIE_ALONG_UP_TO + 0.1);
        assert_eq!(along_the_ground(|_, _| f32::NAN, 0.0, 0.0), Quat::IDENTITY);
    }
}
