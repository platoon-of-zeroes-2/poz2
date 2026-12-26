//! How soldiers move on screen, filmed frame by frame.
//!
//! JD: "I still noticed some movement issues with infantry". The simulation steps eight
//! times a second and the screen draws sixty or more, so everything a man does between two
//! ticks is the client's work. A [`Stage`] runs the real simulation and the real drawing
//! system at any frame rate and films every man; [`Motion`] puts numbers on what an eye
//! calls jerky.

use std::time::Duration;

use super::*;
use crate::m20_replay_tests::flat_world;
use crate::m21_render_clarity_tests::sim_with;

/// The errand of a line infantryman whose place is `place` and moves at `pace`.
pub(crate) fn errand(place: Vec2, pace: Vec2) -> walk_motion::Errand {
    walk_motion::Errand { place, pace, top: member_max_step(3.5, 1.0), gather: MEMBER_MAX_ACCEL_MPS2 }
}

/// The errand of a man sent to stand at `place`.
pub(crate) fn errand_to(place: Vec2) -> walk_motion::Errand {
    errand(place, Vec2::ZERO)
}

/// Where a man sent from `from` to stand at `to` is drawn, 60 frames a second, until he is
/// there or `frames` have passed.
pub(crate) fn walk_path(from: Vec2, to: Vec2, walls: &[VisualObstacle], frames: usize) -> Vec<Vec2> {
    let mut man = walk_motion::Walker::at(from, true);
    let mut path = vec![from];
    for _ in 0..frames {
        man.go(&errand_to(to), &[], walls, 1.0, 1.0 / 60.0);
        path.push(man.pos);
        if man.pos == to {
            break;
        }
    }
    path
}

/// One soldier as drawn in one frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub slot: usize,
    pub at: Vec2,
    pub yaw: f32,
    pub running: bool,
    /// How fast (m/s) his legs carry him: none while he stands.
    pub legs: f32,
    /// The clips he is posed with. Only on a [`Stage::live`] one.
    pub doing: soldier_pose::Doing,
}

/// One frame of a film: how long it lasted, the simulation's tick when it was drawn, the men
/// in it and the squad's gun.
#[derive(Clone, Debug, Default)]
pub(crate) struct Frame {
    pub dt: f32,
    pub tick: u64,
    pub men: HashMap<Entity, Seen>,
    /// Where the crew's gun stands and the way it points.
    pub gun: Option<(Vec2, f32)>,
    /// Where every joint of every body is, the living by their entity and the dead by the
    /// body's. Only on a [`Stage::live`] one.
    pub limbs: HashMap<Entity, Vec<Vec3>>,
}

/// A client drawing one squad, and its film.
pub(crate) struct Stage {
    pub world: World,
    pub draw: Schedule,
    pub id: SquadId,
    pub film: Vec<Frame>,
    /// How suppressed the squad is kept.
    pressure: f32,
}

fn skeleton(squad_id: SquadId, slot_index: usize) -> anim::SoldierSkeletonRoot {
    anim::SoldierSkeletonRoot {
        squad_id,
        slot_index,
        art_kind: UnitArtKind::SovietInfantry,
        joint_entities: Vec::new(),
        phase: 0.0,
        fire_timer: 0.0,
        aim_timer: 0.0,
        last_shot_tick: 0,
        dying: false,
        grenade_timer: 0.0,
        grenade_total: 0.0,
        grenade_clip: anim::SoldierClipId::GrenadeThrow,
        last_grenade_id: 0,
        windup_seen: false,
        reload_timer: 0.0,
        reload_total: 0.0,
        last_mag: u32::MAX,
        crew_fire_timer: 0.0,
        crew_fire_total: 0.0,
        since_throw: 100.0,
        stance: Default::default(),
        ease: Default::default(),
    }
}

/// Where `joints`, a skeleton of `kind` that stands at `at`, are on the map.
pub(crate) fn joint_places(world: &World, kind: UnitArtKind, at: Transform, joints: &[Entity]) -> Option<Vec<Vec3>> {
    let bones = &world.resource::<UnitRenderLibrary>().skeletons.get(&kind)?.bones;
    let mut all: Vec<Mat4> = Vec::with_capacity(bones.len());
    for (b, j) in bones.iter().zip(joints) {
        let up = usize::try_from(b.parent).ok().and_then(|p| all.get(p)).copied();
        let up = up.unwrap_or_else(|| at.compute_matrix());
        all.push(up * world.get::<Transform>(*j)?.compute_matrix());
    }
    Some(all.iter().map(|m| m.w_axis.truncate()).collect())
}

impl Stage {
    pub fn new(w: SimWorld, id: SquadId) -> Self {
        let mut lib = UnitRenderLibrary::default();
        for sq in w.squads.values() {
            let faction = w.players.get(sq.owner as usize).map_or(Faction::Soviet, |p| p.faction);
            let gun = UnitArtKind::crew_weapon_for_retail_squad(faction.code(), sq.role, &sq.retail_squad, sq.weapon.is_mortar);
            for kind in [UnitArtKind::for_squad_unit(faction.code(), sq)].into_iter().chain(gun) {
                lib.parts.insert(kind, vec![(Handle::default(), Handle::default())]);
            }
        }
        let mut world = World::new();
        world.insert_resource(SimResource { paused: false, ..sim_with(w, FogPov::ObserverAll) });
        world.init_resource::<SimPoseInterpolation>();
        world.insert_resource(Time::<()>::default());
        world.insert_resource(SharedAssets::default());
        world.insert_resource(lib);
        world.insert_resource(SoldierAnimBank::default());
        world.insert_resource(CorpseTracker::default());
        world.insert_resource(fallen_soldiers::Fallen::default());
        let mut draw = Schedule::default();
        draw.add_systems(
            (
                update_sim_pose_alpha,
                walk_motion::keep_bodies_with_their_men,
                sync_squad_visuals,
                sync_corpses_and_gore,
            )
                .chain(),
        );
        Self { world, draw, id, film: Vec::new(), pressure: 0.0 }
    }

    /// The same with the soldiers' own bodies and retail's clips, so that the film shows
    /// their limbs.
    pub fn live(vfs: &Vfs, w: SimWorld, id: SquadId) -> Self {
        let mut kinds: Vec<UnitArtKind> = Vec::new();
        for sq in w.squads.values() {
            let faction = w.players.get(sq.owner as usize).map_or(Faction::Soviet, |p| p.faction);
            let own = UnitArtKind::for_squad_unit(faction.code(), sq);
            kinds.extend((0..sq.models as usize).map(|i| member_art_kind(sq, i, own)).chain([own]));
            kinds.extend(units::squad_crew_weapon_kind(sq));
        }
        if !w.active_paratrooper_drops().is_empty() {
            kinds.push(UnitArtKind::UsfParachute);
        }
        kinds.sort_by_key(|k| format!("{k:?}"));
        kinds.dedup();
        let targets = kinds.into_iter().filter_map(|k| units::retail_rgm_of(k).map(|p| (k, p)));
        let mut art = PreloadedUnitArt::load_targets(vfs, targets);
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut ibp = Assets::<SkinnedMeshInverseBindposes>::default();
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        let mut s = Self::new(w, id);
        s.world.insert_resource(lib);
        s.world.insert_resource(meshes);
        s.world.insert_resource(materials);
        s.world.insert_resource(SoldierAnimBank::load_from_vfs(vfs));
        s.draw.add_systems(animate_soldier_skeletons.after(sync_corpses_and_gore));
        s
    }

    /// Where every joint of every body is on the map.
    fn limbs(&mut self, root: Transform) -> HashMap<Entity, Vec<Vec3>> {
        let mut bodies: Vec<(Entity, UnitArtKind, Transform, Vec<Entity>)> = self
            .world
            .query::<(Entity, &anim::SoldierSkeletonRoot, &Transform, &Visibility)>()
            .iter(&self.world)
            .filter(|(_, s, _, v)| s.squad_id == self.id && **v != Visibility::Hidden)
            .map(|(e, s, t, _)| (e, s.art_kind, root * *t, s.joint_entities.clone()))
            .collect();
        let dead: Vec<(Entity, UnitArtKind, Transform, Vec<Entity>, Entity)> = self
            .world
            .query::<(Entity, &anim::DyingCorpseSkeleton, &Transform, &Parent)>()
            .iter(&self.world)
            .map(|(e, s, t, p)| (e, s.art_kind, *t, s.joint_entities.clone(), p.get()))
            .collect();
        for (e, kind, t, joints, corpse) in dead {
            let at = self.world.get::<Transform>(corpse).copied().unwrap_or_default();
            bodies.push((e, kind, at * t, joints));
        }
        bodies
            .into_iter()
            .filter_map(|(e, kind, at, joints)| Some((e, joint_places(&self.world, kind, at, &joints)?)))
            .collect()
    }

    /// Soldier `slot` is killed, as the simulation's own `kill_model_at` does it.
    pub fn kill(&mut self, slot: usize) {
        let id = self.id;
        let mut sim = self.sim();
        let sq = sim.world.squads.get_mut(&id).unwrap();
        sq.model_hps.remove(slot);
        if slot < sq.model_origins.len() {
            sq.model_origins.remove(slot);
        }
        let to_the_back = |v: &mut Vec<(f32, f32)>| {
            if slot < v.len() {
                let p = v.remove(slot);
                v.push(p);
            }
        };
        to_the_back(&mut sq.slot_offsets);
        to_the_back(&mut sq.slot_goal_offsets);
        sq.models -= 1;
    }

    /// The squad is suppressed this much (`0.5`: yellow) from now on.
    pub fn suppress(&mut self, level: f32) {
        self.pressure = level;
    }

    /// Where every body lies and the way it faces.
    pub fn bodies(&mut self) -> Vec<(Vec2, f32)> {
        let roots: Vec<(Transform, Entity)> = self
            .world
            .query_filtered::<(&Transform, &Children), With<BattlefieldCorpse>>()
            .iter(&self.world)
            // The blood under him comes first, he himself last.
            .map(|(t, c)| (*t, *c.last().expect("a body")))
            .collect();
        roots
            .into_iter()
            .map(|(root, body)| {
                let ahead = (root * *self.world.get::<Transform>(body).unwrap()).rotation * Vec3::Z;
                (Vec2::new(root.translation.x, root.translation.z), ahead.x.atan2(ahead.z))
            })
            .collect()
    }

    /// Soldier `slot` in the last frame.
    pub fn man(&self, slot: usize) -> Seen {
        *self.film.last().unwrap().men.values().find(|m| m.slot == slot).unwrap()
    }

    pub fn sim(&mut self) -> Mut<'_, SimResource> {
        self.world.resource_mut::<SimResource>()
    }

    pub fn order(&mut self, cmd: SimCommand) {
        let id = self.id;
        let owner = self.sim().world.squads[&id].owner;
        self.sim().world.apply_commands(owner, &[cmd]);
    }

    pub fn walk_to(&mut self, x: f32, z: f32) {
        let squad_id = self.id;
        self.order(SimCommand::Move { squad_id, x, z, facing: None });
    }

    /// One frame `dt` seconds long, the simulation stepped as `step_simulation` does.
    pub fn frame(&mut self, dt: f32) {
        let (id, pressure) = (self.id, self.pressure);
        self.world.resource_scope(|world, mut sim: Mut<SimResource>| {
            let mut interp = world.resource_mut::<SimPoseInterpolation>();
            if !sim.paused {
                sim.accumulator += dt * sim.speed_mult;
            }
            while sim.accumulator >= SIM_DT {
                sim.accumulator -= SIM_DT;
                interp.capture(&sim.world);
                if pressure > 0.0
                    && let Some(sq) = sim.world.squads.get_mut(&id)
                {
                    sq.suppression = pressure;
                }
                sim.world.step();
            }
            if pressure == 0.0
                && let Some(sq) = sim.world.squads.get_mut(&id)
            {
                sq.suppression = 0.0;
            }
        });
        self.world.resource_mut::<Time>().advance_by(Duration::from_secs_f32(dt));
        self.draw.run(&mut self.world);
        // A man is drawn through his skeleton from his first frame on.
        let bare: Vec<(Entity, usize)> = self
            .world
            .query_filtered::<(Entity, &SquadMemberVisual), Without<anim::SoldierSkeletonRoot>>()
            .iter(&self.world)
            .map(|(e, m)| (e, m.slot_index))
            .collect();
        for (e, slot) in bare {
            self.world.entity_mut(e).insert(skeleton(self.id, slot));
        }
        let tick = self.sim().world.tick;
        let mut shot = self.shoot();
        (shot.dt, shot.tick) = (dt, tick);
        self.film.push(shot);
    }

    /// What is on the screen now.
    fn shoot(&mut self) -> Frame {
        let id = self.id;
        let Some(squad) = self
            .world
            .query::<(&SquadVisual, &Transform)>()
            .iter(&self.world)
            .find(|(v, _)| v.squad_id == id)
            .map(|(_, t)| *t)
        else {
            return Frame::default();
        };
        let root = squad.translation;
        let on_map = |t: &Transform| Vec2::new(root.x + t.translation.x, root.z + t.translation.z);
        let men = self
            .world
            .query::<(
                Entity,
                &SquadMemberVisual,
                &Transform,
                &Visibility,
                Option<&anim::MemberGait>,
                Option<&anim::SoldierSkeletonRoot>,
            )>()
            .iter(&self.world)
            .filter(|(_, m, _, v, ..)| m.squad_id == id && **v != Visibility::Hidden)
            .map(|(e, m, t, _, g, bones)| {
                let yaw = t.rotation.to_euler(EulerRot::YXZ).0;
                let running = g.is_some_and(|g| g.moving);
                let legs = g.filter(|g| g.moving).map_or(0.0, |g| g.speed);
                let doing = bones.map(|b| b.ease.doing()).unwrap_or_default();
                (e, Seen { slot: m.slot_index, at: on_map(t), yaw, running, legs, doing })
            })
            .collect();
        let gun = self
            .world
            .query::<(&HmgGunVisual, &Transform)>()
            .iter(&self.world)
            .find(|(g, _)| g.squad_id == id)
            .map(|(_, t)| (on_map(t), t.rotation.to_euler(EulerRot::YXZ).0));
        Frame { men, gun, limbs: self.limbs(squad), ..default() }
    }

    /// `secs` seconds at `fps`, the frame time wandering by a tenth as a real one does.
    pub fn roll(&mut self, secs: f32, fps: f32) {
        let mut left = secs;
        let mut k = self.film.len() as f32;
        while left > 0.0 {
            let dt = (1.0 + 0.1 * (k * 2.4).sin()) / fps;
            self.frame(dt);
            left -= dt;
            k += 1.0;
        }
    }
}

/// How a squad's men moved in a film.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Motion {
    /// Metres walked, all men together, and the seconds they were on the move.
    pub walked: f32,
    pub moving_secs: f32,
    /// Hardest change of speed or direction (m/s²) and its root mean square on the move.
    pub hardest: f32,
    pub rough: f32,
    /// Changes of more than 1 m/s from one frame to the next.
    pub jolts: u32,
    /// Metres a man went back the way he had come a quarter of a second before.
    pub back: f32,
    /// Metres the men's feet slid over the ground: standing men moved, and running men moved
    /// further or less far than their legs carried them.
    pub slid: f32,
    /// Changes between running and standing, and those undone within a fifth of a second.
    pub flips: u32,
    pub flickers: u32,
    /// Root mean square change of speed (m/s²) in the frames in which the simulation stepped,
    /// over that in the others: 1 when a tick cannot be seen.
    pub ticking: f32,
    /// Fastest turn (rad/s), hardest change of it (rad/s²), and turning (rad) that led nowhere.
    pub spin: f32,
    pub twist: f32,
    pub fidget: f32,
}

/// Motion of every man of `film` from frame `from` on.
pub(crate) fn motion(film: &[Frame], from: usize) -> Motion {
    let mut out = Motion::default();
    let men: HashSet<Entity> = film.iter().flat_map(|f| f.men.keys().copied()).collect();
    // Squares of the changes of speed and how many: all, with a tick in the frame, without.
    let mut sums = [(0.0f64, 0u32); 3];
    for e in men {
        // Runs of frames in which he is drawn.
        let mut track: Vec<(f32, Seen)> = Vec::new();
        let mut ticks: Vec<u64> = Vec::new();
        for frame in film.iter().skip(from) {
            match frame.men.get(&e) {
                Some(s) => {
                    track.push((frame.dt, *s));
                    ticks.push(frame.tick);
                }
                None => {
                    track.clear();
                    ticks.clear();
                }
            }
        }
        if track.len() < 4 {
            continue;
        }
        let mut last_flip = f32::MAX;
        let vel: Vec<Vec2> = track.windows(2).map(|w| (w[1].1.at - w[0].1.at) / w[1].0).collect();
        let turn: Vec<f32> = track.windows(2).map(|w| wrap_pi(w[1].1.yaw - w[0].1.yaw) / w[1].0).collect();
        let quarter = (0.25 / (track.iter().map(|t| t.0).sum::<f32>() / track.len() as f32)).round() as usize;
        for i in 0..vel.len() {
            let dt = track[i + 1].0;
            let v = vel[i].length();
            out.walked += v * dt;
            if v > 0.05 {
                out.moving_secs += dt;
            }
            out.slid += (v - track[i + 1].1.legs).abs() * dt;
            last_flip += dt;
            if track[i + 1].1.running != track[i].1.running {
                out.flips += 1;
                out.flickers += u32::from(last_flip < 0.2);
                last_flip = 0.0;
            }
            out.spin = out.spin.max(turn[i].abs());
            if i >= quarter && vel[i].dot(vel[i - quarter]) < -0.02 {
                out.back += v * dt;
            }
            if i > 0 {
                let dv = (vel[i] - vel[i - 1]).length();
                let a = dv / dt;
                out.hardest = out.hardest.max(a);
                out.jolts += u32::from(dv > 1.0);
                if v > 0.05 {
                    // The change into this frame, whose place the last tick's end decides.
                    let ticked = ticks[i + 1] != ticks[i];
                    for k in [0, if ticked { 1 } else { 2 }] {
                        sums[k] = (sums[k].0 + f64::from(a * a), sums[k].1 + 1);
                    }
                }
                out.twist = out.twist.max((turn[i] - turn[i - 1]).abs() / dt);
            }
        }
        // Turning beyond what it took to get from each half second's heading to the next.
        let half = quarter * 2;
        for w in (0..turn.len()).collect::<Vec<_>>().chunks(half.max(1)) {
            let path: f32 = w.iter().map(|&i| turn[i].abs() * track[i + 1].0).sum();
            let net: f32 = w.iter().map(|&i| turn[i] * track[i + 1].0).sum::<f32>().abs();
            out.fidget += path - net;
        }
    }
    let rms = |k: usize| (sums[k].0 / f64::from(sums[k].1.max(1))).sqrt() as f32;
    out.rough = rms(0);
    out.ticking = if sums[1].1 > 0 && sums[2].1 > 0 { rms(1) / rms(2).max(1.0e-3) } else { 1.0 };
    out
}

impl std::fmt::Display for Motion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "walked {:6.1} m in {:5.1} s | hardest {:7.1} rough {:6.2} m/s2, jolts {:3}, ticks {:4.2} | back {:5.2} m, feet slid {:5.2} m, flips {:3} flickers {:2} | spin {:5.2} rad/s twist {:6.1} rad/s2 fidget {:5.2} rad",
            self.walked, self.moving_secs, self.hardest, self.rough, self.jolts, self.ticking, self.back, self.slid, self.flips, self.flickers, self.spin, self.twist, self.fidget
        )
    }
}

/// A squad alone on flat open ground at `(x, z)`.
pub(crate) fn alone(role: SquadRole, x: f32, z: f32) -> Stage {
    lone(None, role, x, z)
}

/// The same, with its retail bodies and clips from `vfs`.
pub(crate) fn lone(vfs: Option<&Vfs>, role: SquadRole, x: f32, z: f32) -> Stage {
    let mut w = flat_world(85);
    let start: Vec<SquadId> = w.squads.keys().copied().collect();
    let id = w.spawn_squad(0, role).unwrap();
    for s in start {
        w.squads.remove(&s);
    }
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = (x, z);
    match vfs {
        Some(vfs) => Stage::live(vfs, w, id),
        None => Stage::new(w, id),
    }
}

/// Everything [`alone`] can be told to do.
pub(crate) fn plays() -> Vec<(&'static str, fn(&mut Stage, f32))> {
    vec![
        ("march 40 m", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(20.0, fps);
        }),
        ("right angle", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(5.0, fps);
            s.walk_to(4.0, 40.0);
            s.roll(20.0, fps);
        }),
        ("about turn", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(5.0, fps);
            s.walk_to(-30.0, 0.0);
            s.roll(16.0, fps);
        }),
        ("stop", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(5.0, fps);
            let squad_id = s.id;
            s.order(SimCommand::Stop { squad_id });
            s.roll(4.0, fps);
        }),
        ("short hops", |s, fps| {
            for k in 0..5 {
                s.walk_to(-7.0 + 3.0 * k as f32, if k % 2 == 0 { 2.0 } else { -2.0 });
                s.roll(2.5, fps);
            }
        }),
        ("retreat", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(4.0, fps);
            let squad_id = s.id;
            s.order(SimCommand::Retreat { squad_id });
            s.roll(6.0, fps);
        }),
        ("losses walking", |s, fps| {
            s.walk_to(30.0, 0.0);
            s.roll(3.0, fps);
            s.kill(1);
            s.roll(1.5, fps);
            s.kill(0);
            s.roll(4.0, fps);
        }),
        ("losses standing", |s, fps| {
            s.roll(1.0, fps);
            s.kill(1);
            s.roll(3.0, fps);
            s.kill(0);
            s.roll(3.0, fps);
        }),
    ]
}

/// Whether the printers are asked for `what`: the variable `var` names a part of it, or is unset.
fn asked(var: &str, what: &str) -> bool {
    std::env::var(var).map_or(true, |v| what.to_ascii_lowercase().contains(&v.to_ascii_lowercase()))
}

/// Every squad on foot.
pub(crate) const ON_FOOT: [SquadRole; 4] = [SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::AtGun, SquadRole::Mortar];

#[test]
#[ignore = "prints how soldiers move (POZ2_M85_ROLE, POZ2_M85_PLAY, POZ2_M85_FPS)"]
fn m85_print_how_soldiers_move() {
    for role in ON_FOOT.into_iter().filter(|r| asked("POZ2_M85_ROLE", &format!("{r:?}"))) {
        for (name, play) in plays().into_iter().filter(|(n, _)| asked("POZ2_M85_PLAY", n)) {
            for fps in [30.0, 60.0, 144.0].into_iter().filter(|f| asked("POZ2_M85_FPS", &f.to_string())) {
                let mut s = alone(role, -10.0, 0.0);
                s.roll(1.0, fps);
                let from = s.film.len();
                play(&mut s, fps);
                println!("{role:?} {name:15} {fps:4} fps: {}", motion(&s.film, from));
            }
        }
    }
}

/// What a man does with his limbs, for a [`Stage::live`] one at 60 frames a second.
pub(crate) fn limb_plays() -> Vec<(&'static str, fn(&mut Stage))> {
    vec![
        ("suppressed standing", |s| {
            s.roll(1.0, 60.0);
            s.suppress(0.5);
            s.roll(1.5, 60.0);
            s.suppress(0.0);
            s.roll(1.5, 60.0);
        }),
        ("suppressed walking", |s| {
            s.walk_to(30.0, 0.0);
            s.roll(3.0, 60.0);
            s.suppress(0.5);
            s.roll(2.0, 60.0);
            s.suppress(0.0);
            s.roll(2.0, 60.0);
        }),
        ("start and stop", |s| {
            s.walk_to(4.0, 0.0);
            s.roll(8.0, 60.0);
        }),
        ("losses", |s| {
            s.roll(1.0, 60.0);
            s.kill(1);
            s.roll(2.0, 60.0);
            s.walk_to(30.0, 0.0);
            s.roll(3.0, 60.0);
            s.kill(1);
            s.roll(2.0, 60.0);
        }),
    ]
}

/// The fastest any limb goes in each quarter of a second, and which.
#[test]
#[ignore = "prints how fast the limbs go (POZ2_M85_PLAY)"]
fn m85_print_how_the_limbs_move() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    for (name, act) in limb_plays().into_iter().filter(|(n, _)| asked("POZ2_M85_PLAY", n)) {
        let mut s = lone(Some(&vfs), SquadRole::LineInfantry, -10.0, 0.0);
        s.roll(1.0, 60.0);
        let from = s.film.len();
        act(&mut s);
        let kind = *s.world.resource::<UnitRenderLibrary>().skeletons.keys().next().unwrap();
        let names: Vec<String> =
            s.world.resource::<UnitRenderLibrary>().skeletons[&kind].bones.iter().map(|b| b.name.clone()).collect();
        println!("{name}: {} joints", names.len());
        let mut at = 0.0;
        let mut top = (0.0f32, String::new());
        for k in from..s.film.len() {
            at += s.film[k].dt;
            for (e, now) in &s.film[k].limbs {
                let Some(was) = s.film[k - 1].limbs.get(e) else { continue };
                for (i, (a, b)) in was.iter().zip(now).enumerate() {
                    let v = a.distance(*b) / s.film[k].dt;
                    if v > top.0 {
                        let man = s.film[k].men.get(e).zip(s.film[k - 1].men.get(e)).map_or("a dead man".into(), |(m, p)| {
                            let d = m.doing;
                            format!(
                                "man {} at {:4.2} m/s in {:?} arms {:?} kick {:?}",
                                m.slot, m.at.distance(p.at) / s.film[k].dt, d.base, d.arms, d.kick
                            )
                        });
                        top = (v, format!("at {at:5.2} s, {} {:4.2} m up, {man}", names[i], b.y));
                    }
                }
            }
            if at % 0.25 < s.film[k].dt {
                println!("    until {at:5.2} s: {:6.2} m/s {}", top.0, top.1);
                top = (0.0, String::new());
            }
        }
    }
}

/// Every time a man starts or stops running, and how he was moving then.
#[test]
#[ignore = "prints when soldiers start and stop running (POZ2_M85_ROLE, POZ2_M85_PLAY)"]
fn m85_print_when_soldiers_start_and_stop() {
    for role in ON_FOOT.into_iter().filter(|r| asked("POZ2_M85_ROLE", &format!("{r:?}"))) {
        for (name, play) in plays().into_iter().filter(|(n, _)| asked("POZ2_M85_PLAY", n)) {
            let mut s = alone(role, -10.0, 0.0);
            s.roll(1.0, 60.0);
            let from = s.film.len();
            play(&mut s, 60.0);
            println!("{role:?} {name}");
            let mut at = 0.0;
            for k in from..s.film.len() {
                at += s.film[k].dt;
                let mut men: Vec<_> = s.film[k].men.iter().collect();
                men.sort_by_key(|(_, m)| m.slot);
                for (e, m) in men {
                    let Some(was) = s.film[k - 1].men.get(e) else { continue };
                    if was.running != m.running {
                        let v = |k: usize| {
                            s.film.get(k).zip(s.film.get(k - 1)).and_then(|(b, a)| {
                                Some((b.men.get(e)?.at - a.men.get(e)?.at).length() / b.dt)
                            })
                        };
                        println!(
                            "    {at:6.2} s man {} {} at ({:6.2},{:6.2}) speed {:4.2}; half a second before {:4.2} and after {:4.2}",
                            m.slot, if m.running { "starts" } else { "stops " }, m.at.x, m.at.y,
                            v(k).unwrap_or(0.0), v(k.saturating_sub(30).max(1)).unwrap_or(0.0), v(k + 30).unwrap_or(0.0),
                        );
                    }
                }
            }
        }
    }
}

/// One man of a marching squad, frame by frame.
#[test]
#[ignore = "prints one soldier's walk"]
fn m85_print_one_soldiers_walk() {
    let slot: usize = std::env::var("POZ2_M85_SLOT").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut s = alone(SquadRole::LineInfantry, -10.0, 0.0);
    s.roll(1.0, 60.0);
    s.walk_to(14.0, 0.0);
    s.roll(3.0, 60.0);
    s.walk_to(14.0, 14.0);
    let mut last: Option<Seen> = None;
    for k in 0..480 {
        s.frame(1.0 / 60.0);
        let man = s.man(slot);
        let id = s.id;
        let sim = s.sim();
        let (alpha, sq) = (sim.accumulator / SIM_DT, &sim.world.squads[&id]);
        let truth = Vec2::new(sq.x + sq.slot_offsets[slot].0, sq.z + sq.slot_offsets[slot].1);
        if let Some(p) = last {
            let v = (man.at - p.at) * 60.0;
            println!(
                "{k:3} a {alpha:4.2} at ({:6.2},{:6.2}) v {:5.2} dir {:6.1} yaw {:6.1} run {} | sim ({:6.2},{:6.2}) off {:4.2} speed {:4.2}",
                man.at.x, man.at.y, v.length(), v.x.atan2(v.y).to_degrees(), man.yaw.to_degrees(), u8::from(man.running),
                truth.x, truth.y, man.at.distance(truth), sq.cur_speed
            );
        }
        last = Some(man);
    }
}

pub(crate) fn soldier_bones(vfs: &Vfs) -> Vec<poz2_art::RgmBone> {
    let path = units::retail_rgm_of(UnitArtKind::SovietInfantry).expect("the Conscript has a model");
    poz2_art::RgmModel::parse(&vfs.read(path).expect("the Conscript's model")).expect("parses").bones
}

/// World position of every bone of `bones` posed at `u` of `clip`.
pub(crate) fn posed(bones: &[poz2_art::RgmBone], clip: &poz2_art::RgaClip, u: f32) -> Vec<Vec3> {
    let mut out: Vec<Mat4> = Vec::with_capacity(bones.len());
    for b in bones {
        let (mut q, mut t) = (b.local_rot, b.local_pos);
        if let Some(c) = clip.channels.get(&b.name.to_ascii_lowercase()) {
            let (cq, ct) = c.sample(u);
            q = cq;
            t = ct.unwrap_or(t);
        }
        let local = Mat4::from_rotation_translation(Quat::from_xyzw(q[0], q[1], q[2], q[3]).normalize(), Vec3::from_array(t));
        let parent = usize::try_from(b.parent).ok().and_then(|p| out.get(p)).copied().unwrap_or(Mat4::IDENTITY);
        out.push(parent * local);
    }
    out.iter().map(|m| m.w_axis.truncate()).collect()
}

/// `(ground speed, share of the cycle a foot is down)` of a walk or run clip: how fast the
/// planted foot travels back under the body, which is how fast the body must travel forward
/// for the foot to stand still on the ground.
pub(crate) fn ground_speed(bones: &[poz2_art::RgmBone], clip: &poz2_art::RgaClip) -> Option<(f32, f32)> {
    let feet: Vec<usize> = bones
        .iter()
        .enumerate()
        .filter(|(_, b)| b.name.to_ascii_lowercase().contains("legtoe"))
        .map(|(i, _)| i)
        .collect();
    const N: usize = 120;
    let poses: Vec<Vec<Vec3>> = (0..=N).map(|k| posed(bones, clip, k as f32 / N as f32)).collect();
    let step = clip.duration / N as f32;
    let (mut dist, mut secs, mut down, mut all) = (0.0, 0.0, 0u32, 0u32);
    for &f in &feet {
        let low = poses.iter().map(|p| p[f].y).fold(f32::MAX, f32::min);
        for w in poses.windows(2) {
            all += 1;
            if w[0][f].y < low + 0.03 && w[1][f].y < low + 0.03 {
                let d = w[1][f] - w[0][f];
                dist += Vec2::new(d.x, d.z).length();
                secs += step;
                down += 1;
            }
        }
    }
    (secs > 0.0).then(|| (dist / secs, down as f32 / all.max(1) as f32))
}

/// The loops a man on foot walks and runs in, as the client loads them.
pub(crate) fn loops(vfs: &Vfs) -> Vec<(anim::SoldierClipId, poz2_art::RgaClip)> {
    use anim::SoldierClipId as C;
    let bank = SoldierAnimBank::load_from_vfs(vfs);
    [C::Walk, C::CombatWalk, C::CombatJog, C::Run, C::CrouchRun, C::Sprint]
        .into_iter()
        .map(|id| (id, bank.clips.get(&id).cloned().unwrap_or_else(|| panic!("{id:?} is loaded"))))
        .collect()
}

/// When in the loop, `0..1`, each foot (left, right) comes down.
pub(crate) fn footfalls(bones: &[poz2_art::RgmBone], clip: &poz2_art::RgaClip) -> [Vec<f32>; 2] {
    const N: usize = 240;
    let poses: Vec<Vec<Vec3>> = (0..N).map(|k| posed(bones, clip, k as f32 / N as f32)).collect();
    ["lleg", "rleg"].map(|leg| {
        let toe = bones
            .iter()
            .position(|b| b.name.to_ascii_lowercase().contains(&format!("{leg}toe")))
            .expect("the soldier has toes");
        // Down: travelling back under the body, the way the ground goes.
        let back = |k: usize| poses[(k + 1) % N][toe].z < poses[k][toe].z - 1.0e-4;
        let low = poses.iter().map(|p| p[toe].y).fold(f32::MAX, f32::min);
        let down = |k: usize| back(k) && poses[k][toe].y < low + 0.06;
        // A foot that is down for less than a twentieth of the loop only scuffs the ground.
        (0..N)
            .filter(|&k| down(k) && !(1..=6).any(|b| down((k + N - b) % N)) && (0..N / 20).filter(|j| down((k + j) % N)).count() > N / 40)
            .map(|k| k as f32 / N as f32)
            .collect()
    })
}

#[test]
#[ignore = "prints when each foot comes down in the retail loops"]
fn m85_print_where_the_feet_come_down() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let bones = soldier_bones(&vfs);
    for (id, clip) in loops(&vfs) {
        let [left, right] = footfalls(&bones, &clip);
        let p = |v: &[f32]| v.iter().map(|u| format!("{u:4.2}")).collect::<Vec<_>>().join(" ");
        println!(
            "{id:?}: {:4.2} s, {:?} m/s, {:?} m; left {} | right {}",
            clip.duration,
            ground_speed(&bones, &clip).map(|g| (g.0 * 100.0).round() / 100.0),
            anim::loop_ground_m(id),
            p(&left),
            p(&right),
        );
    }
}

/// Where a man who faces +z has his head and his hips at the end of each of the falls.
#[test]
#[ignore = "prints which way the retail deaths fall"]
fn m85_print_which_way_the_dead_fall() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let bones = soldier_bones(&vfs);
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    let at = |n: &str| bones.iter().position(|b| b.name.to_ascii_lowercase().ends_with(n)).unwrap();
    let (head, hips) = (at("hat"), at("pelvis"));
    for id in [
        anim::SoldierClipId::DeathForward1,
        anim::SoldierClipId::DeathForward2,
        anim::SoldierClipId::DeathBack1,
        anim::SoldierClipId::DeathRight1,
        anim::SoldierClipId::DeathLeft1,
        anim::SoldierClipId::DeathProne,
    ] {
        let c = &bank.clips[&id];
        for u in [0.0, 0.33, 0.66, 1.0] {
            let p = posed(&bones, c, u);
            println!("{id:?} {u:4.2}: head {:5.2} hips {:5.2}", p[head], p[hips]);
        }
    }
}

/// The fastest any joint goes in each retail clip the client plays, and when.
#[test]
#[ignore = "prints where the retail clips jump"]
fn m85_print_where_the_clips_jump() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let bones = soldier_bones(&vfs);
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    let mut rows: Vec<String> = bank
        .clips
        .iter()
        .map(|(id, c)| {
            const FPS: f32 = 60.0;
            let n = (c.duration * FPS).ceil().max(1.0) as usize;
            let mut top = (0.0f32, 0.0f32, "");
            let mut was = posed(&bones, c, 0.0);
            for k in 1..=n {
                let now = posed(&bones, c, k as f32 / n as f32);
                for (i, (a, b)) in was.iter().zip(&now).enumerate() {
                    let v = a.distance(*b) * n as f32 / c.duration.max(0.05);
                    if v > top.0 {
                        top = (v, k as f32 / FPS, bones[i].name.as_str());
                    }
                }
                was = now;
            }
            let gap = posed(&bones, c, 1.0).iter().zip(posed(&bones, c, 0.0)).map(|(a, b)| a.distance(b)).fold(0.0, f32::max);
            format!("{:6.2} m/s at {:4.2} of {:4.2} s {:24} end to start {gap:5.2} m {id:?}", top.0, top.1, c.duration, top.2)
        })
        .collect();
    rows.sort();
    println!("{}", rows.join("\n"));
}

#[test]
#[ignore = "prints the speed of the retail locomotion clips"]
fn m85_print_how_fast_the_clips_run() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let bones = soldier_bones(&vfs);
    println!("{:?}", bones.iter().map(|b| b.name.as_str()).filter(|n| n.contains("leg") || n.contains("toe") || n.contains("foot")).collect::<Vec<_>>());
    let needle = std::env::var("POZ2_M85_CLIP").unwrap_or_else(|_| "forward".into());
    for rga in [
        "data/art/armies/common/base/basemotion/basemotion.rga",
        "data/art/armies/common/weapons/rifle/rifle.rga",
    ] {
        let clips = poz2_art::RgaArchive::parse_all(&vfs.read(rga).unwrap()).unwrap();
        println!("{rga}: {} clips", clips.len());
        let mut names: Vec<&String> = clips.keys().filter(|n| n.contains(&needle)).collect();
        names.sort();
        let hips = bones.iter().position(|b| b.name.to_ascii_lowercase().ends_with("pelvis")).unwrap();
        for n in names {
            let c = &clips[n];
            let (a, b) = (posed(&bones, c, 0.0)[hips], posed(&bones, c, 1.0)[hips]);
            println!(
                "    {n:60} {:5.2} s, {:3} bones{}, {:?}; hips from {:4.2} to {:4.2} m up, moved ({:5.2}, {:5.2})",
                c.duration, c.channels.len(), if c.channels.contains_key("rifle_bone") { " with rifle" } else { "" },
                ground_speed(&bones, c), a.y, b.y, b.x - a.x, b.z - a.z
            );
        }
    }
}
