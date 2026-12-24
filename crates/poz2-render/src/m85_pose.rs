//! M85: a soldier's limbs on the way from one thing he does to the next.
//!
//! Filmed joint by joint (`m85_walk_tests`), a man who was suppressed hit the ground in a
//! tenth of a second, his head at 24 m/s, and his hands flew up to his shoulder and down again
//! at 18 m/s every time he set off or stopped: every joint went a fixed share of the way to
//! its new pose in each frame, fastest in the very first. Now
//!
//! * he gets down and up again as retail does it, with its own clips for that ([`Stance`]);
//! * whatever else he changes to, his limbs keep the way and the speed they had and lose them
//!   gradually ([`BodyEase`]); once they have, he is exactly in the clip's pose, his feet
//!   where the clip plants them.

use bevy::prelude::*;

use crate::anim::SoldierClipId;

/// The clips a man's pose is made of. When they change, his limbs have somewhere else to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Doing {
    pub base: Option<SoldierClipId>,
    /// Where his arms are taken from, when not from `base`.
    pub arms: Option<SoldierClipId>,
    /// The kick of a shot laid over it all, and the tick the shot was fired in.
    pub kick: Option<(SoldierClipId, u64)>,
    /// The rifle hangs on his back, or he is being lifted over a wall.
    pub slung: bool,
    pub lifted: bool,
}

/// How eagerly (1/s) limbs let go of what they were doing: a shot's kick at once, a change of
/// height in its own time, everything else in a quarter of a second.
const LET_GO: f32 = 14.0;
const LET_GO_KICK: f32 = 32.0;
const LET_GO_STANCE: f32 = 10.0;
/// By then (times one over the rate) nothing is left of it.
const LET_GO_OVER: f32 = 9.0;
/// A joint whose clip turns it faster than this (rad/s) has been given another place to be.
const JUMP_RAD_S: f32 = 30.0;
const JUMP_RAD: f32 = 0.12;

/// What a joint still has to lose: how far it is from where its clips want it and how fast
/// that is changing, as a turn (rad about an axis) and a shift (m).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Left {
    turn: Vec3,
    turning: Vec3,
    shift: Vec3,
    shifting: Vec3,
}

/// `(x, v)` after `secs` of a critically damped spring of rate `y` pulling it to nothing.
pub(crate) fn damp(x: Vec3, v: Vec3, y: f32, secs: f32) -> (Vec3, Vec3) {
    let e = (-y * secs).exp();
    let j = v + x * y;
    ((x + j * secs) * e, (v - j * (y * secs)) * e)
}

/// The turn that takes `from` to `to`, the short way.
fn turn_between(from: Quat, to: Quat) -> Vec3 {
    let q = to * from.inverse();
    (if q.w < 0.0 { -q } else { q }).to_scaled_axis()
}

type Joint = (Quat, Vec3);

/// A body's limbs on the way into what it does now.
#[derive(Clone, Debug, Default)]
pub struct BodyEase {
    doing: Doing,
    /// How far through his clip he was last drawn.
    at: f32,
    /// Every joint as it was drawn the frame before last, and how long that frame lasted.
    before: Vec<Joint>,
    secs: f32,
    left: Vec<Left>,
    rate: f32,
    /// Seconds until nothing is left.
    over: f32,
    begins: bool,
    /// Cosine of half the turn that is a jump in this frame.
    jump_cos: f32,
}

impl BodyEase {
    /// Nobody saw him just now: he may stand as he likes.
    pub fn forget(&mut self) {
        self.before.clear();
        self.left.clear();
        self.over = 0.0;
        self.doing = Doing::default();
    }

    /// What he was last drawn doing.
    #[cfg(test)]
    pub fn doing(&self) -> Doing {
        self.doing
    }

    /// Whether the clip he is in begins again, being `u` of the way through now: he throws
    /// another grenade, or it is a loop whose end is not quite its start.
    pub fn starts_over(&mut self, base: SoldierClipId, u: f32) -> bool {
        let was = std::mem::replace(&mut self.at, u);
        self.doing.base == Some(base) && u + 1.0e-3 < was
    }

    /// He is `doing` this in a frame `secs` long, perhaps over `again`. Before the joints are
    /// posed.
    pub fn frame(&mut self, doing: Doing, again: bool, joints: usize, secs: f32) {
        let was = std::mem::replace(&mut self.doing, doing);
        self.begins = (was != doing || again) && self.before.len() == joints && was.base.is_some();
        self.jump_cos = (0.5 * (JUMP_RAD + JUMP_RAD_S * secs)).min(1.5).cos();
        if self.begins {
            let low = |c: Option<SoldierClipId>| c.is_some_and(SoldierClipId::is_low);
            let kicked = Doing { kick: None, ..was } == Doing { kick: None, ..doing } && !again;
            self.rate = if kicked {
                // Whatever else he was still letting go of takes its time all the same.
                if self.over > 0.0 { self.rate } else { LET_GO_KICK }
            } else if low(was.base) != low(doing.base) {
                LET_GO_STANCE
            } else {
                LET_GO
            };
            self.over = LET_GO_OVER / self.rate;
            self.left.resize(joints, Left::default());
        } else {
            self.over -= secs;
            if self.over <= 0.0 {
                self.left.clear();
            }
        }
    }

    /// Joint `i`, drawn as `shown` last frame, on its way to `to`. `was` is where the same
    /// clips had it a frame ago, asked for only when it is needed.
    pub fn joint(&mut self, i: usize, shown: Joint, to: Joint, was: impl FnOnce() -> Joint, secs: f32) -> Joint {
        let Some(&before) = self.before.get(i) else {
            // His first frame.
            self.before.resize(self.before.len().max(i), to);
            self.before.push(to);
            return to;
        };
        let jumps = to.0.dot(shown.0).abs() < self.jump_cos
            && self.left.get(i).is_none_or(|l| *l == Left::default());
        if (self.begins || jumps) && secs > 0.0 {
            let was = was();
            let held = if self.secs > 0.0 { 1.0 / self.secs } else { 0.0 };
            if !self.begins {
                self.left.resize(self.left.len().max(i + 1), Left::default());
                self.rate = self.rate.max(LET_GO);
                self.over = self.over.max(LET_GO_OVER / self.rate);
            }
            self.left[i] = Left {
                turn: turn_between(was.0, shown.0),
                turning: turn_between(before.0, shown.0) * held - turn_between(was.0, to.0) / secs,
                shift: shown.1 - was.1,
                shifting: (shown.1 - before.1) * held - (to.1 - was.1) / secs,
            };
        }
        self.before[i] = shown;
        let Some(l) = self.left.get_mut(i) else { return to };
        (l.turn, l.turning) = damp(l.turn, l.turning, self.rate, secs);
        (l.shift, l.shifting) = damp(l.shift, l.shifting, self.rate, secs);
        ((Quat::from_scaled_axis(l.turn) * to.0).normalize(), to.1 + l.shift)
    }

    /// Every joint of this frame is posed.
    pub fn framed(&mut self, secs: f32) {
        self.secs = secs;
        self.begins = false;
    }
}

/// How far (s) into its clip a man is who gets up into a run. In the first seventh of a second
/// retail folds one leg under him through a full turn, his ankle at 32 m/s; from here on his
/// limbs find their own way to it.
const RISES_FROM_SECS: f32 = 0.14;

/// A man on his feet or on the ground, or on the way from one to the other.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stance {
    /// `None` until he is first seen.
    flat: Option<bool>,
    /// The clip that takes him there and how long (s) it has been playing.
    change: Option<(SoldierClipId, f32)>,
}

impl Stance {
    /// Something else has him: he is on his feet, or `flat` on the ground.
    pub fn held(flat: bool) -> Self {
        Self { flat: Some(flat), change: None }
    }

    /// The clip that takes a man who is to do `want` down or up, and how far through it he is,
    /// `secs` later. `None` when he is where he wants to be. `length` gives a clip's length
    /// (s), when it is there.
    pub fn go(
        &mut self,
        want: SoldierClipId,
        moving: bool,
        secs: f32,
        length: impl Fn(SoldierClipId) -> Option<f32>,
    ) -> Option<(SoldierClipId, f32)> {
        let flat = want.is_prone();
        // He is needed at once: he serves the gun, throws, goes over the wall.
        let at_once = want.is_crew()
            || matches!(
                want,
                SoldierClipId::Vault
                    | SoldierClipId::GrenadeThrow
                    | SoldierClipId::GrenadeThrowProne
                    | SoldierClipId::MolotovThrow
                    | SoldierClipId::RifleGrenadeFire
                    | SoldierClipId::PanzerfaustFire
            );
        if at_once || self.flat.is_none() {
            *self = Self::held(flat);
            return None;
        }
        if self.flat != Some(flat) {
            let clip = match (flat, moving) {
                (true, true) => SoldierClipId::RunToProne,
                (true, false) => SoldierClipId::StopToProne,
                (false, true) => SoldierClipId::ProneToRun,
                (false, false) => SoldierClipId::ProneToStop,
            };
            // Half way down he changes his mind: he is half way up already.
            let done = self.change.and_then(|(c, at)| Some(1.0 - at / length(c)?)).unwrap_or(0.0);
            let from = if clip == SoldierClipId::ProneToRun { RISES_FROM_SECS } else { 0.0 };
            self.flat = Some(flat);
            self.change = length(clip).map(|l| (clip, (done.clamp(0.0, 1.0) * l).max(from)));
        }
        let (clip, at) = self.change.as_mut()?;
        *at += secs;
        let (clip, at) = (*clip, *at);
        match length(clip) {
            Some(l) if at < l => Some((clip, at / l)),
            _ => {
                self.change = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SoldierClipId::*;

    fn doing(base: SoldierClipId) -> Doing {
        Doing { base: Some(base), ..Default::default() }
    }

    /// A joint that swings to and fro in one clip and stands still, turned well away from
    /// there and moved, in the other.
    fn clip(base: SoldierClipId, t: f32) -> Joint {
        if base == Run {
            (Quat::from_rotation_x(0.6 * (t * 9.0).sin()), Vec3::new(0.0, 0.9 + 0.03 * (t * 18.0).sin(), 0.0))
        } else {
            (Quat::from_rotation_y(1.4) * Quat::from_rotation_x(-0.5), Vec3::new(0.05, 0.5, 0.0))
        }
    }

    /// The joint of a man who does `what(t)`, at `fps` for two seconds: when, and where.
    fn film(fps: f32, what: impl Fn(f32) -> SoldierClipId) -> Vec<(f32, Joint)> {
        let (mut ease, dt) = (BodyEase::default(), 1.0 / fps);
        let mut at = clip(what(0.0), 0.0);
        (0..(2.0 * fps) as usize)
            .map(|k| {
                let t = k as f32 * dt;
                let base = what(t);
                ease.frame(doing(base), false, 1, dt);
                at = ease.joint(0, at, clip(base, t), || clip(base, t - dt), dt);
                ease.framed(dt);
                (t, at)
            })
            .collect()
    }

    /// While a man goes on with what he does he is in his clip's pose, to the last digit: no
    /// lag, his planted feet where the clip has them.
    #[test]
    fn m85_a_man_is_exactly_in_his_clips_pose() {
        for (t, at) in film(60.0, |_| Run) {
            assert_eq!(at, clip(Run, t));
        }
    }

    /// When he changes what he does his limbs neither jump nor change their speed at once,
    /// and are where the new clip wants them soon after, at any frame rate, also when he
    /// changes his mind half way.
    #[test]
    fn m85_limbs_pass_smoothly_from_one_thing_to_the_next() {
        let runs: [fn(f32) -> SoldierClipId; 3] = [
            |t| if t < 0.7 { Run } else { StandIdle },
            |t| if t < 0.7 { StandIdle } else { Run },
            |t| if t < 0.7 || (0.82..0.9).contains(&t) { Run } else { StandIdle },
        ];
        for (k, what) in runs.into_iter().enumerate() {
            let films: Vec<Vec<(f32, Joint)>> = [30.0, 60.0, 144.0].into_iter().map(|fps| film(fps, what)).collect();
            for (film, fps) in films.iter().zip([30.0f32, 60.0, 144.0]) {
                let speed: Vec<Vec3> = film.windows(2).map(|w| turn_between(w[0].1.0, w[1].1.0) * fps).collect();
                let top = speed.iter().map(|s| s.length()).fold(0.0, f32::max);
                assert!(top < 16.0, "way {k} at {fps} fps: {top} rad/s");
                let kick = speed.windows(2).map(|w| (w[1] - w[0]).length()).fold(0.0, f32::max);
                // Up to 1.7 radians off and going the wrong way at 5.4 rad/s, let go of at 14
                // a second: 14² * 1.7 + 2 * 14 * 5.4 rad/s² is the hardest a limb is pulled.
                assert!(kick * fps < 600.0, "way {k} at {fps} fps: its speed changes by {kick} rad/s in a frame");
                for (t, at) in film.iter().filter(|(t, _)| *t > 1.6) {
                    assert_eq!(*at, clip(what(*t), *t), "way {k} at {fps} fps, {t} s");
                }
            }
            for (t, at) in &films[0] {
                let same = films[2][(t * 144.0).round() as usize].1;
                let off = (at.0.angle_between(same.0), at.1.distance(same.1));
                assert!(off.0 < 0.5 && off.1 < 0.1, "way {k} at {t} s: {off:?} apart at 30 and 144 fps");
            }
        }
    }

    /// A shot's kick is felt at once and gone in a tenth of a second, and does not hurry
    /// what his limbs were still doing.
    #[test]
    fn m85_a_shot_kicks_and_the_next_one_kicks_again() {
        let dt = 1.0 / 60.0;
        // As retail's: a quarter of a radian back within a twentieth of a second.
        let kick = |since: f32| Quat::from_rotation_x(-0.25 * (since / 0.05) * (1.0 - since / 0.05).exp());
        let mut ease = BodyEase::default();
        let mut at = (Quat::IDENTITY, Vec3::ZERO);
        let mut shots = Vec::new();
        for k in 0..60 {
            let shot = (k >= 10).then(|| (10 + (k - 10) / 8 * 8) as u64);
            let to = shot.map_or(Quat::IDENTITY, |s| kick((k as u64 - s) as f32 * dt));
            ease.frame(Doing { kick: shot.map(|s| (StandFireOverlay, s)), ..doing(StandAim) }, false, 1, dt);
            at = ease.joint(0, at, (to, Vec3::ZERO), || (to, Vec3::ZERO), dt);
            ease.framed(dt);
            shots.push(at.0.to_scaled_axis().x);
        }
        assert!(shots[..10].iter().all(|x| x.abs() < 1.0e-5));
        for s in [10, 18, 26, 34] {
            let low = shots[s..s + 8].iter().copied().fold(0.0, f32::min);
            assert!((-0.36..-0.08).contains(&low), "shot at {s}: {low}");
        }
        for w in shots.windows(2) {
            // The kick itself goes a sixth of a radian in its first frame.
            assert!((w[1] - w[0]).abs() < 0.18, "it does not jump: {} to {}", w[0], w[1]);
        }
    }

    /// A clip that starts over does not snap back to its first frame.
    #[test]
    fn m85_a_clip_that_starts_over_does_not_snap() {
        let dt = 1.0 / 60.0;
        // A loop whose end is a third of a radian from its start.
        let pose = |u: f32| (Quat::from_rotation_z(0.33 * u), Vec3::new(0.1 * u, 0.0, 0.0));
        let mut ease = BodyEase::default();
        let mut at = pose(0.0);
        let mut last = 0.0f32;
        for k in 0..400 {
            let u = (k as f32 * dt / 2.0).rem_euclid(1.0);
            let again = ease.starts_over(CrouchIdle, u);
            assert_eq!(again, u < last);
            last = u;
            let was = at;
            ease.frame(doing(CrouchIdle), again, 1, dt);
            at = ease.joint(0, at, pose(u), || pose((u - dt / 2.0).max(0.0)), dt);
            ease.framed(dt);
            assert!(was.0.angle_between(at.0) < 0.04 && was.1.distance(at.1) < 0.012, "frame {k}: {:?}", (was, at));
        }
        // Another clip that begins at its beginning is not the same one starting over.
        assert!(!ease.starts_over(StandIdle, 0.0));
    }

    /// Whoever was not on the screen simply stands as he does when he is.
    #[test]
    fn m85_nobody_saw_him_change() {
        let mut ease = BodyEase::default();
        let dt = 1.0 / 60.0;
        for k in 0..3 {
            ease.frame(doing(Run), false, 1, dt);
            ease.joint(0, clip(Run, k as f32 * dt), clip(Run, k as f32 * dt), || clip(Run, 0.0), dt);
            ease.framed(dt);
        }
        ease.forget();
        ease.frame(doing(StandIdle), false, 1, dt);
        assert_eq!(ease.joint(0, clip(Run, 0.1), clip(StandIdle, 0.1), || clip(StandIdle, 0.1), dt), clip(StandIdle, 0.1));
    }

    fn secs(clip: SoldierClipId) -> Option<f32> {
        Some(match clip {
            StopToProne | ProneToStop => 0.7,
            RunToProne => 0.77,
            ProneToRun => 0.47,
            _ => 1.0,
        })
    }

    /// He gets down and up with retail's clips for it, from the first frame to the last.
    #[test]
    fn m85_he_gets_down_and_up_as_retail_does() {
        let dt = 1.0 / 60.0;
        for (moving, down, up) in [(false, StopToProne, ProneToStop), (true, RunToProne, ProneToRun)] {
            let mut s = Stance::default();
            assert_eq!(s.go(StandIdle, moving, dt, secs), None, "he is on his feet when first seen");
            for (want, clip) in [(ProneIdle, down), (StandIdle, up)] {
                let mut last = 0.0;
                let mut frames = 0;
                while let Some((c, u)) = s.go(want, moving, dt, secs) {
                    assert_eq!(c, clip);
                    assert!(u > last && u < 1.0, "{clip:?} runs forward: {last} to {u}");
                    (last, frames) = (u, frames + 1);
                }
                let skipped = if clip == ProneToRun { RISES_FROM_SECS } else { 0.0 };
                assert!((frames as f32 * dt + skipped - secs(clip).unwrap()).abs() < 2.5 * dt, "{clip:?}: {frames} frames");
                assert_eq!(s.go(want, moving, dt, secs), None);
            }
        }
        // First seen lying: he lies.
        let mut s = Stance::default();
        assert_eq!(s.go(ProneAim, false, dt, secs), None);
    }

    /// Half way down he thinks better of it and gets up from there. A grenade, a wall or the
    /// gun does not wait for him to have got up, and without the clips he is simply there.
    #[test]
    fn m85_he_may_change_his_mind_half_way_down() {
        let mut s = Stance::default();
        s.go(StandIdle, false, 0.016, secs);
        let Some((StopToProne, down)) = s.go(ProneIdle, false, 0.21, secs) else { panic!("he gets down") };
        assert!((down - 0.3).abs() < 1.0e-3);
        let Some((ProneToStop, up)) = s.go(StandIdle, false, 0.0, secs) else { panic!("he gets up again") };
        assert!((up - 0.7).abs() < 1.0e-3, "three tenths down is seven tenths up: {up}");
        for now in [GrenadeThrow, Vault, MgCrewOperate] {
            let mut s = Stance::default();
            s.go(ProneIdle, false, 0.016, secs);
            assert_eq!(s.go(now, false, 0.016, secs), None, "{now:?}");
            assert_eq!(s.go(StandIdle, false, 0.016, secs).is_some(), now.is_prone(), "{now:?}");
        }
        let mut s = Stance::default();
        s.go(StandIdle, false, 0.016, secs);
        assert_eq!(s.go(ProneIdle, false, 0.016, |_| None), None);
    }
}
