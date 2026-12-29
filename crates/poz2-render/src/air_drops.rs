//! What comes down by parachute, and what is thrown out without one.
//!
//! The simulation keeps the time of every fall and knows where it ends. On the screen all of it
//! came down in jerks, eight a second: a supply crate, a plain box under half a ball, a metre
//! and a half at a time; a paratrooper, standing at ease in mid-air under a stiff canopy that
//! hung from his boots and was gone the moment he touched the ground. Now
//!
//! * everything falls evenly from frame to frame;
//! * a man hangs on his lines, lands and gets to his feet, or comes down dead, as retail's own
//!   clips have it ([`Jump`]), and the same clips swing his canopy and blow it over
//!   ([`hang_canopies`]);
//! * a crate is the one retail drops for what is in it ([`look_of`]), thrown out bare or on the
//!   lines of a canopy;
//! * what the fog hides from the viewer is not drawn.

use std::collections::{HashMap, HashSet};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::render::primitives::Aabb;
use bevy::render::view::VisibilitySystems;
use bevy::transform::TransformSystem;
use poz2_art::{RgaArchive, RgaClip, normalize_clip_name};
use poz2_sim::commanders::paradrops::{ParachuteModel, ParatrooperDrop};
use poz2_sim::commanders::commander_cards::CrateKind;
use poz2_sim::{ParadropWeapon, SIM_DT, SimWorld, Squad, SquadId, SupplyCrate};
use poz2_vfs::Vfs;

use crate::anim::{self, SkeletonJoint, SoldierAnimBank, SoldierClipId};
use crate::fallen_soldiers::along_the_ground;
use crate::aircraft_flight::smooth;
use crate::units::{UnitArtKind, UnitRenderLibrary, UnitSkeleton};
use crate::{
    CombatVfxState, DroppedSlotItemVisual, DroppedWeaponVisual, FogShroudState, MapScopedEntity, RetailSetPieceAssets,
    SharedAssets, SimPoseInterpolation, SimResource, TerrainCraterDeform,
    crater_offset_at, paradrop_cargo_position, pov_team, projectile_seen,
    spawn_art_parts, spawn_chute_dome, spawn_ground_dust, supply_crate_pieces, visible_squad_ids,
};

pub(crate) struct DropsPlugin;

impl Plugin for DropsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, seat_lost_weapons.after(crate::sync_fire_grenades_and_drops));
        app.add_systems(
            PostUpdate,
            hang_canopies.before(TransformSystem::TransformPropagate).before(VisibilitySystems::VisibilityPropagate),
        );
    }
}

// --- Retail's clips ---------------------------------------------------------------------------

const MEN_RGA: &str = "data/art/armies/aef/soldiers/paratrooper/paratrooper.rga";
const CARGO_RGA: &str = "data/art/armies/aef/props/parachute/parachute.rga";

/// Retail's clips of a jump and of a canopy over a load, by archive and name. A paratrooper's
/// clips move his canopy as well as himself.
pub(crate) const CLIPS: [(&str, &str, SoldierClipId); 8] = [
    (MEN_RGA, "paratrooper_descent_01", SoldierClipId::ParaHang),
    (MEN_RGA, "paratrooper_descent_dead", SoldierClipId::ParaHangDead),
    (MEN_RGA, "paratrooper_landing_01", SoldierClipId::ParaLand1),
    (MEN_RGA, "landing_02", SoldierClipId::ParaLand2),
    (MEN_RGA, "landing_03", SoldierClipId::ParaLand3),
    (MEN_RGA, "landing_dead_01", SoldierClipId::DeathLanding),
    (CARGO_RGA, "univ_cargo_decent", SoldierClipId::CanopyHangs),
    (CARGO_RGA, "land01", SoldierClipId::CanopyFalls),
];

pub(crate) fn load_clips(vfs: &Vfs, clips: &mut HashMap<SoldierClipId, RgaClip>) {
    for rga in [MEN_RGA, CARGO_RGA] {
        let ours = || CLIPS.iter().filter(|c| c.0 == rga);
        let names: Vec<&str> = ours().map(|c| c.1).collect();
        let Some(mut found) = vfs.read(rga).ok().and_then(|b| RgaArchive::parse_filtered(&b, &names).ok()) else {
            continue;
        };
        for (_, name, id) in ours() {
            if let Some(clip) = found.remove(&normalize_clip_name(name)) {
                clips.insert(*id, clip);
            }
        }
    }
}

fn secs_of(bank: &SoldierAnimBank, clip: SoldierClipId) -> Option<f32> {
    bank.clips.get(&clip).map(|c| c.duration.max(0.05))
}

// --- The man ----------------------------------------------------------------------------------

/// A man on his way down under a canopy, or just down. Retail's clips have him from there until
/// he stands on his own feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Jump {
    /// Where he lands and which way he faces.
    pub spot: Vec2,
    pub heading: f32,
    /// Seconds until he is down; less than nothing since then.
    pub left: f32,
    /// How fast he sinks (m/s).
    speed: f32,
    /// He comes down on a roof, a rock or a tree, and dies of it.
    doomed: bool,
}

/// How long (s) after he is down a man is caught in his harness, whoever needs him.
const CAUGHT_SECS: f32 = 1.0;
/// A man whose hips are lower than this (m) lies on the ground.
const LIES_BELOW_M: f32 = 0.5;

impl Jump {
    /// `man` of `drop`, `lead` seconds past the last tick.
    fn of(drop: &ParatrooperDrop, man: &ParachuteModel, lead: f32) -> Self {
        Self {
            spot: Vec2::new(man.land_x, man.land_z),
            heading: drop.heading,
            left: man.fall_secs - drop.elapsed_secs - lead,
            speed: man.start_altitude_m / man.fall_secs.max(0.01),
            doomed: man.doomed,
        }
    }

    /// The jump of the man in `slot` of `squad`, who was drawn in `was` a frame, `secs` of the
    /// match, ago. The simulation counts the men of a drop as they left the plane, so once he
    /// is known he is known by the spot he comes down on: the squad's list moves up when one of
    /// them is killed.
    pub fn next(was: Option<Self>, world: &SimWorld, squad: SquadId, slot: usize, lead: f32, secs: f32) -> Option<Self> {
        let drop = world.active_paratrooper_drops().iter().find(|d| d.squad_id == squad);
        let mut men = drop.iter().flat_map(|d| d.models.iter().map(|m| (m.model_index, Self::of(d, m, lead))));
        match was {
            Some(was) => {
                let same = men.find(|(_, j)| j.spot == was.spot);
                Some(same.map_or(Self { left: was.left - secs, ..was }, |(_, j)| j))
            }
            None => men.find(|(i, j)| *i == slot && j.hangs()).map(|(_, j)| j),
        }
    }

    pub fn hangs(&self) -> bool {
        self.left > 0.0
    }

    /// Metres his feet are to come down yet.
    pub fn height(&self) -> f32 {
        self.speed * self.left.max(0.0)
    }

    /// Killed now, he would come down dead.
    pub fn comes_down_dead(&self) -> bool {
        self.hangs() || self.doomed
    }

    /// Which way he lands: one of retail's three, each man his own, or for good.
    fn lands(&self) -> SoldierClipId {
        if self.doomed {
            return SoldierClipId::DeathLanding;
        }
        let which = (self.spot.x.to_bits() ^ self.spot.y.to_bits().rotate_left(16)).wrapping_mul(0x9E37_79B9) >> 24;
        [SoldierClipId::ParaLand1, SoldierClipId::ParaLand2, SoldierClipId::ParaLand3][which as usize % 3]
    }

    /// The clip he and his canopy are in, and how far through it, alive or `dead`.
    pub fn clip(&self, bank: &SoldierAnimBank, dead: bool) -> Option<(SoldierClipId, f32)> {
        let clip = match (self.hangs(), dead) {
            (true, false) => SoldierClipId::ParaHang,
            (true, true) => SoldierClipId::ParaHangDead,
            (false, false) => self.lands(),
            (false, true) => SoldierClipId::DeathLanding,
        };
        let through = self.left / secs_of(bank, clip)?;
        // The hanging loop ends where the landing begins, so that is where he touches down.
        Some((clip, if self.hangs() { 1.0 - through.fract() } else { (-through).min(1.0) }))
    }

    /// Whether his landing has laid him on the ground.
    pub fn lies(&self, bank: &SoldierAnimBank) -> bool {
        let hips = || {
            let (clip, u) = self.clip(bank, false)?;
            bank.clips[&clip].channels.get("metarig_pelvis")?.sample(u).1
        };
        !self.hangs() && hips().is_some_and(|h| h[1] < LIES_BELOW_M)
    }

    /// Whether he is still at it: in the air, caught in his harness, or getting up with nobody
    /// who `needs` him.
    pub fn goes_on(&self, bank: &SoldierAnimBank, needs: impl FnOnce() -> bool) -> bool {
        self.hangs()
            || self.clip(bank, false).is_some_and(|(_, u)| u < 1.0) && (-self.left < CAUGHT_SECS || !needs())
    }
}

/// Whether there is no time for the man in `slot` to get out of his harness: his squad is off,
/// under fire, or has him shoot or throw.
pub(crate) fn needed(world: &SimWorld, sq: &Squad, slot: usize) -> bool {
    sq.target_pos.is_some()
        || sq.cur_speed > 0.3
        || sq.retreating
        || sq.garrisoned_in.is_some()
        || anim::soldier_is_prone(anim::body_stance_state(sq))
        || anim::soldier_fired_small_arms(world, sq, slot)
        || (sq.active_throw_windup().is_some() && anim::windup_thrower_slot(sq) == Some(slot))
}

// --- What hangs under a canopy ----------------------------------------------------------------

/// What a canopy carries.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Load {
    Man(SquadId, Jump),
    Gun(u32),
    Crate(u32),
}

impl Load {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Man(a, j), Self::Man(b, k)) => a == b && j.spot == k.spot,
            _ => self == other,
        }
    }
}

/// A load `left` seconds before it comes down, or since.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hanging {
    load: Load,
    team: u8,
    left: f32,
    /// Over which spot of the map, how high above the ground (m) and facing which way.
    at: Vec2,
    height: f32,
    yaw: f32,
    /// How far its canopy has opened, `0..1`.
    open: f32,
}

impl Hanging {
    /// The same with `left` seconds to go, by nobody's clock but its own: only a dead man still
    /// has a way to fall when the simulation has done with him.
    fn with_left(self, left: f32) -> Self {
        let height = if let Load::Man(_, jump) = self.load { Jump { left, ..jump }.height() } else { 0.0 };
        Self { left, height, ..self }
    }

    /// Its foot: what stands there is on the ground once the load is down.
    fn foot(&self, ground: &impl Fn(f32, f32) -> f32) -> Transform {
        let y = ground(self.at.x, self.at.y) + self.height;
        Transform::from_xyz(self.at.x, y, self.at.y).with_rotation(Quat::from_rotation_y(self.yaw))
    }
}

/// Retail's `paradrop_ext/drop_speed` (m/s) of a crate thrown out bare and of one on a canopy.
pub(crate) const BARE_MPS: f32 = 10.0;
pub(crate) const CANOPY_MPS: f32 = 5.5;

/// How high (m) a crate is `left` seconds before it comes down. The simulation has it in the air
/// for three, and retail throws it out thirty metres up: on a canopy it is slowed to its speed
/// on the way.
fn crate_height(left: f32, canopy: bool) -> f32 {
    let s = left.max(0.0);
    if canopy { (CANOPY_MPS + 1.5 * s) * s } else { BARE_MPS * s }
}

/// What retail drops for what is in `c`, and whether that hangs under a canopy: a load of
/// munitions, of fuel or of medical supplies is thrown out as it is, everything else comes in
/// a closed crate.
pub(crate) fn look_of(world: &SimWorld, c: &SupplyCrate) -> (UnitArtKind, bool) {
    match world.m72.cards.crates.get(&c.id) {
        Some(CrateKind::Medical) => (UnitArtKind::SupplyMedical, false),
        Some(CrateKind::SvtRifles) => (UnitArtKind::ParadropCrate, true),
        None if c.manpower > 0.0 || (c.fuel > 0.0 && c.munitions > 0.0) => (UnitArtKind::ParadropCrate, true),
        None if c.fuel > 0.0 => (UnitArtKind::SupplyFuel, false),
        None => (UnitArtKind::SupplyMunitions, false),
    }
}

/// The supply crates `viewer` sees: those of his own side, and what comes down where he has eyes.
pub(crate) fn crates_seen(world: &SimWorld, viewer: Option<u8>) -> impl Iterator<Item = &SupplyCrate> {
    world.supply_crates.iter().filter(move |c| projectile_seen(world, viewer, c.owner_team, c.x, c.z))
}

/// The models of [`look_of`].
pub(crate) const CRATES: [(UnitArtKind, &str); 4] = [
    (
        UnitArtKind::SupplyMunitions,
        "data/art/armies/german/structures/supply_drop_munitions/supply_drop_munitions.rgm",
    ),
    (UnitArtKind::SupplyFuel, "data/art/armies/german/structures/supply_drop_fuel/supply_drop_fuel.rgm"),
    (UnitArtKind::SupplyMedical, "data/art/armies/german/structures/supply_drop_medical/supply_drop_medical.rgm"),
    (UnitArtKind::ParadropCrate, "data/art/armies/aef/props/univ_paradrop_crate/univ_paradrop_crate.rgm"),
];

/// Crate `c`, `lead` seconds past the last tick.
fn crate_now(c: &SupplyCrate, canopy: bool, lead: f32) -> Hanging {
    let left = if c.fall_remaining > 0.0 { c.fall_remaining - lead } else { 0.0 };
    Hanging {
        load: Load::Crate(c.id),
        team: c.owner_team,
        left,
        at: Vec2::new(c.x, c.z),
        height: crate_height(left, canopy),
        // No two of them lie alike.
        yaw: c.id as f32 * 2.4,
        open: 1.0,
    }
}

/// How long (s) the canopy of a gun takes to open. The gun falls fast until then.
const OPENS_SECS: f32 = 0.9;

/// The dropped gun `pw`, `lead` seconds past the last tick.
fn gun_now(world: &SimWorld, pw: &ParadropWeapon, lead: f32) -> Hanging {
    let p = paradrop_cargo_position(&paradrop_render_state(pw, lead / SIM_DT), 0.0);
    let left = pw.fall_remaining - lead;
    Hanging {
        load: Load::Gun(pw.id),
        team: world.players.get(pw.owner as usize).map_or(0, |o| o.team),
        left,
        at: Vec2::new(p.x, p.z),
        height: p.y,
        yaw: pw.plane_yaw,
        open: smooth((pw.fall_total - left) / OPENS_SECS),
    }
}

/// Everything the simulation has under a canopy, `lead` seconds past the last tick.
fn in_the_air(world: &SimWorld, lead: f32) -> Vec<Hanging> {
    let men = world.active_paratrooper_drops().iter().flat_map(|d| {
        d.models.iter().map(move |m| {
            let jump = Jump::of(d, m, lead);
            Hanging {
                load: Load::Man(d.squad_id, jump),
                team: d.team,
                left: jump.left,
                at: jump.spot,
                height: jump.height(),
                yaw: jump.heading,
                open: 1.0,
            }
        })
    });
    let guns = world.paradrop_weapons.iter().filter(|p| p.released() && p.fall_remaining > 0.0);
    let crates = world.supply_crates.iter().filter(|c| c.fall_remaining > 0.0 && look_of(world, c).1);
    men.chain(guns.map(|p| gun_now(world, p, lead))).chain(crates.map(|c| crate_now(c, true, lead))).collect()
}

// --- The canopy -------------------------------------------------------------------------------

/// The canopy over a load, or what is left of it on the ground.
#[derive(Component)]
pub(crate) struct Canopy {
    it: Hanging,
    /// The man on its lines was shot.
    dead: bool,
    joints: Vec<Entity>,
}

/// All a canopy ever covers around the foot of its load: it stands eleven metres high, blows
/// over to its left or behind it, and sinks into the ground.
const REACH: (Vec3, Vec3) = (Vec3::new(-6.0, -5.5, -12.5), Vec3::new(11.5, 12.5, 8.0));

/// A crate or a gun swings on its lines until this long (s) before it comes down.
const STEADY_SECS: f32 = 1.2;
/// A canopy has settled along the slope by then (s).
const SETTLES_SECS: f32 = 1.5;

/// The joints of retail's canopy, and its clips.
pub(crate) struct Rig<'a> {
    skel: &'a UnitSkeleton,
    bank: &'a SoldierAnimBank,
    /// The joint a crate hangs on.
    load: usize,
}

impl<'a> Rig<'a> {
    /// `None` without retail's art.
    pub(crate) fn of(lib: &'a UnitRenderLibrary, bank: &'a SoldierAnimBank) -> Option<Self> {
        let skel = lib.skeletons.get(&UnitArtKind::UsfParachute)?;
        let load = skel.bone_keys.iter().position(|k| k == "supply_bone")?;
        CLIPS.iter().all(|(.., id)| bank.clips.contains_key(id)).then_some(Self { skel, bank, load })
    }

    fn at_rest(&self, joint: usize) -> Transform {
        let bone = &self.skel.bones[joint];
        Transform::from_translation(Vec3::from_array(bone.local_pos))
            .with_rotation(Quat::from_array(bone.local_rot).normalize())
    }

    /// Every joint in its parent, `u` of the way through `clip`.
    fn at(&self, clip: SoldierClipId, u: f32) -> Vec<Transform> {
        let clip = &self.bank.clips[&clip];
        let posed = |(i, key): (usize, &String)| {
            let mut joint = self.at_rest(i);
            if let Some(chan) = clip.channels.get(key) {
                let (turn, place) = chan.sample(u);
                joint.rotation = Quat::from_array(turn).normalize();
                joint.translation = place.map_or(joint.translation, Vec3::from_array);
            }
            joint
        };
        self.skel.bone_keys.iter().enumerate().map(posed).collect()
    }

    /// The canopy over a crate or a gun `left` seconds before that comes down: they swing on
    /// it, hang still in the end, and once they are down it blows over. `None` when that is over.
    fn over_cargo(&self, left: f32) -> Option<Vec<Transform>> {
        let through = |clip| secs_of(self.bank, clip).map(|secs| left / secs);
        if left <= 0.0 {
            let u = -through(SoldierClipId::CanopyFalls)?;
            return (u < 1.0).then(|| self.at(SoldierClipId::CanopyFalls, u));
        }
        let mut pose = self.at(SoldierClipId::CanopyHangs, 1.0 - through(SoldierClipId::CanopyHangs)?.fract());
        let still = smooth(1.0 - left / STEADY_SECS);
        if still > 0.0 {
            for (joint, to) in pose.iter_mut().zip(self.at(SoldierClipId::CanopyFalls, 0.0)) {
                joint.translation = joint.translation.lerp(to.translation, still);
                joint.rotation = joint.rotation.slerp(to.rotation, still);
            }
        }
        Some(pose)
    }

    /// Where on its canopy a crate or a gun hangs then, against standing at its foot. It comes
    /// to that as the canopy comes to hang still, so that it does not hop when it is down.
    fn hook(&self, left: f32) -> Transform {
        let Some(pose) = (left > 0.0).then(|| self.over_cargo(left)).flatten() else { return Transform::IDENTITY };
        let hung = pose[self.load].compute_matrix() * self.at_rest(self.load).compute_matrix().inverse();
        let (_, turn, place) = hung.to_scale_rotation_translation();
        let still = smooth(1.0 - left / STEADY_SECS);
        Transform::from_translation(place * (1.0 - still)).with_rotation(turn.slerp(Quat::IDENTITY, still))
    }

    /// The canopy over `it`; `None` once it lies there for good.
    fn over(&self, it: &Hanging, dead: bool) -> Option<Vec<Transform>> {
        let Load::Man(_, jump) = it.load else { return self.over_cargo(it.left) };
        let (clip, u) = Jump { left: it.left, ..jump }.clip(self.bank, dead)?;
        (it.left > 0.0 || u < 1.0).then(|| self.at(clip, u))
    }
}

/// Where the canopy of `it` stands. On the ground it settles along the slope.
fn canopy_stands(it: &Hanging, ground: &impl Fn(f32, f32) -> f32) -> Transform {
    let mut t = it.foot(ground);
    let settled = smooth(-it.left / SETTLES_SECS);
    if settled > 0.0 {
        t.rotation = Quat::IDENTITY.slerp(along_the_ground(ground, it.at.x, it.at.y), settled) * t.rotation;
    }
    let wide = 0.2 + 0.8 * it.open;
    t.with_scale(Vec3::new(wide, 0.5 + 0.5 * it.open, wide))
}

/// Where the gun `pw` hangs, `lead` seconds past the last tick.
pub(crate) fn gun_stands(
    world: &SimWorld,
    pw: &ParadropWeapon,
    lead: f32,
    rig: Option<&Rig>,
    ground: impl Fn(f32, f32) -> f32,
) -> Transform {
    let it = gun_now(world, pw, lead);
    it.foot(&ground) * rig.map_or(Transform::IDENTITY, |r| r.hook(it.left))
}

/// Hangs a canopy over everything the simulation has on one, keeps the two together, and lets
/// it blow over when its load is down.
pub(crate) fn hang_canopies(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    (interp, fog, craters): (
        Option<Res<SimPoseInterpolation>>,
        Option<Res<FogShroudState>>,
        Option<Res<TerrainCraterDeform>>,
    ),
    (lib, bank): (Option<Res<UnitRenderLibrary>>, Option<Res<SoldierAnimBank>>),
    corpses: Query<&anim::DyingCorpseSkeleton>,
    mut canopies: Query<(Entity, &mut Canopy, &mut Transform, &mut Visibility), Without<SkeletonJoint>>,
    mut joints: Query<&mut Transform, With<SkeletonJoint>>,
) {
    let world = &sim.world;
    let (lead, pace) = interp.as_deref().map_or((0.0, 1.0), |i| (i.ordnance_lead, i.pace.unwrap_or(1.0)));
    let mut air = in_the_air(world, lead);
    if air.is_empty() && canopies.is_empty() {
        return;
    }
    let (Some(lib), Some(bank)) = (lib, bank) else { return };
    let Some(rig) = Rig::of(&lib, &bank) else { return };
    let secs = time.delta_secs().clamp(0.001, 0.1) * pace;
    let squads = visible_squad_ids(&sim, fog.as_deref(), interp.as_deref().unwrap_or(&SimPoseInterpolation::default()));
    let shown = |it: &Hanging| {
        let seen = match it.load {
            Load::Man(squad, _) if world.squads.contains_key(&squad) => squads.contains(&squad),
            _ => projectile_seen(world, pov_team(sim.fog_pov), it.team, it.at.x, it.at.y),
        };
        if seen { Visibility::Visible } else { Visibility::Hidden }
    };
    let ground = |x: f32, z: f32| {
        world.dug_surface_at(x, z, crater_offset_at(craters.as_deref(), x, z))
    };
    for (entity, mut canopy, mut stands, mut visibility) in &mut canopies {
        let canopy = &mut *canopy;
        let known = air.iter().position(|h| h.load.same(&canopy.it.load)).map(|i| air.swap_remove(i));
        // A man shot on its lines keeps the time from then on.
        let shot = |jump: Jump| corpses.iter().filter_map(|c| c.hangs).find(|(j, _)| j.spot == jump.spot);
        let shot = if let Load::Man(_, jump) = canopy.it.load { shot(jump) } else { None };
        canopy.dead |= shot.is_some();
        canopy.it = match (shot, known) {
            (Some((jump, _)), _) => canopy.it.with_left(jump.left),
            (None, Some(it)) if !canopy.dead => it,
            _ => canopy.it.with_left(canopy.it.left - secs),
        };
        let Some(pose) = rig.over(&canopy.it, canopy.dead) else {
            commands.entity(entity).despawn_recursive();
            continue;
        };
        *stands = canopy_stands(&canopy.it, &ground);
        visibility.set_if_neq(shown(&canopy.it));
        for (joint, to) in canopy.joints.iter().zip(pose) {
            if let Ok(mut joint) = joints.get_mut(*joint) {
                *joint = to;
            }
        }
    }
    for it in air.into_iter().filter(|it| it.left > 0.0) {
        let root = commands.spawn((canopy_stands(&it, &ground), shown(&it), MapScopedEntity)).id();
        let pose = rig.over(&it, false);
        let Some(rigged) =
            anim::stand_on_joints(&mut commands, root, UnitArtKind::UsfParachute, &lib, pose.as_deref())
        else {
            commands.entity(root).despawn_recursive();
            return;
        };
        for part in rigged.parts {
            commands.entity(part).insert(Aabb::from_min_max(REACH.0, REACH.1));
        }
        commands.entity(root).insert(Canopy { it, dead: false, joints: rigged.joints });
    }
}

// --- Supply crates ----------------------------------------------------------------------------

/// A supply crate (`SimWorld::supply_crates`), falling or on the ground.
#[derive(Component)]
pub(crate) struct CrateVisual {
    id: u32,
    canopy: bool,
    falls: bool,
    /// What it hangs under where there is no retail canopy.
    dome: Option<Entity>,
}

/// It leans onto the slope over the last metres of its fall.
const LEANS_FROM_M: f32 = 2.0;

/// Where crate `it` hangs, falls or stands.
fn crate_stands(it: &Hanging, rig: Option<&Rig>, ground: &impl Fn(f32, f32) -> f32) -> Transform {
    let mut t = it.foot(ground) * rig.map_or(Transform::IDENTITY, |r| r.hook(it.left));
    let down = 1.0 - it.height / LEANS_FROM_M;
    if down > 0.0 {
        t.rotation = Quat::IDENTITY.slerp(along_the_ground(ground, it.at.x, it.at.y), down) * t.rotation;
    }
    t
}

/// Draws every supply crate as the one retail drops for what is in it.
pub(crate) fn sync_crates(
    mut commands: Commands,
    sim: Res<SimResource>,
    (interp, craters): (Option<Res<SimPoseInterpolation>>, Option<Res<TerrainCraterDeform>>),
    (lib, bank): (Option<Res<UnitRenderLibrary>>, Option<Res<SoldierAnimBank>>),
    (shared, fx): (Res<SharedAssets>, Option<Res<RetailSetPieceAssets>>),
    mut vfx: Option<ResMut<CombatVfxState>>,
    mut crates: Query<(Entity, &mut CrateVisual, &mut Transform, &mut Visibility)>,
) {
    let world = &sim.world;
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);
    let rig = lib.as_deref().zip(bank.as_deref()).and_then(|(lib, bank)| Rig::of(lib, bank));
    let ground = |x: f32, z: f32| {
        world.dug_surface_at(x, z, crater_offset_at(craters.as_deref(), x, z))
    };
    let seen = |c: &SupplyCrate| projectile_seen(world, pov_team(sim.fog_pov), c.owner_team, c.x, c.z);
    let shown = |c: &SupplyCrate| if seen(c) { Visibility::Visible } else { Visibility::Hidden };
    let stands = |it: &Hanging, canopy: bool| crate_stands(it, rig.as_ref().filter(|_| canopy), &ground);
    let mut drawn = HashSet::new();
    for (entity, mut crate_, mut transform, mut visibility) in &mut crates {
        let Some(c) = world.supply_crates.iter().find(|c| c.id == crate_.id) else {
            commands.entity(entity).despawn_recursive();
            continue;
        };
        drawn.insert(c.id);
        let it = crate_now(c, crate_.canopy, lead);
        transform.set_if_neq(stands(&it, crate_.canopy));
        visibility.set_if_neq(shown(c));
        if crate_.falls && it.left <= 0.0 {
            crate_.falls = false;
            if let Some(dome) = crate_.dome.take() {
                commands.entity(dome).despawn_recursive();
            }
            if let Some(vfx) = vfx.as_deref_mut().filter(|_| seen(c)) {
                let foot = Vec3::new(c.x, ground(c.x, c.z), c.z);
                spawn_ground_dust(&mut commands, &shared, vfx, foot, if crate_.canopy { 0.5 } else { 0.8 });
            }
        }
    }
    for c in world.supply_crates.iter().filter(|c| !drawn.contains(&c.id)) {
        let (kind, canopy) = look_of(world, c);
        let it = crate_now(c, canopy, lead);
        let root = commands.spawn((stands(&it, canopy), shown(c), MapScopedEntity)).id();
        if let Some(parts) = lib.as_deref().and_then(|l| l.parts.get(&kind)) {
            spawn_art_parts(&mut commands, root, parts, Vec3::ZERO);
        } else {
            for piece in supply_crate_pieces() {
                let material = [&shared.mat_crate, &shared.mat_crate_lid, &shared.mat_crate_strap][piece.kind.min(2) as usize];
                let part = commands
                    .spawn((
                        Mesh3d(shared.unit_box_mesh.clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::from_translation(piece.offset).with_scale(piece.scale),
                    ))
                    .id();
                commands.entity(root).add_child(part);
            }
        }
        let falls = it.left > 0.0;
        let dome = fx.as_deref().filter(|_| canopy && falls && rig.is_none());
        let dome = dome.map(|fx| spawn_chute_dome(&mut commands, root, fx));
        commands.entity(root).insert(CrateVisual { id: c.id, canopy, falls, dome });
    }
}

/// A gun without its crew, and a weapon left lying, are on the ground as it is drawn. They stood
/// on it as it was before the shells: the gun of a crew killed in a crater jumped up to hang
/// over it.
pub(crate) fn seat_lost_weapons(
    sim: Res<SimResource>,
    craters: Option<Res<TerrainCraterDeform>>,
    mut lost: Query<&mut Transform, Or<(With<DroppedWeaponVisual>, With<DroppedSlotItemVisual>)>>,
) {
    for mut stands in &mut lost {
        let Vec3 { x, z, .. } = stands.translation;
        let y = sim.world.dug_surface_at(x, z, crater_offset_at(craters.as_deref(), x, z));
        if stands.translation.y != y {
            stands.translation.y = y;
        }
    }
}

/// How far a drop's plane is on its way ([`poz2_sim::ParadropWeapon::plane_progress`] or
/// [`poz2_sim::commanders::aircraft_in_flight::TroopPlane::plane_progress`]) as drawn `alpha`
/// (`0..=1`) of the way into the next tick.
pub fn plane_render_progress(progress: f32, alpha: f32) -> f32 {
    // Never cross a threshold the sim has not: the plane goes on the sim's own tick, so a drawn
    // value at exactly 1 would flicker it for a frame.
    if progress < 1.0 {
        let step = poz2_sim::SIM_DT * alpha.clamp(0.0, 1.0);
        (progress + step / poz2_sim::PARADROP_PLANE_SECS).min(PARADROP_DRAWN_PROGRESS_MAX)
    } else {
        progress
    }
}

/// The paradrop's plane progress and parachute seconds left as drawn this frame: the sim
/// values advanced `alpha` (`0..=1`) of the way into the next 8 Hz tick at the sim's own
/// rates, so the C-47 and the swinging gun glide instead of stepping every 125 ms. The gun
/// reaches the ground exactly when the sim lands it.
pub fn paradrop_render_progress(pw: &poz2_sim::ParadropWeapon, alpha: f32) -> (f32, f32) {
    let step = poz2_sim::SIM_DT * alpha.clamp(0.0, 1.0);
    // The gun, like its plane, goes on the sim's own tick: never drawn at exactly 0 before that.
    let fall = if pw.released() && pw.fall_remaining > 0.0 {
        (pw.fall_remaining - step).max(PARADROP_DRAWN_FALL_MIN_S)
    } else {
        pw.fall_remaining
    };
    (plane_render_progress(pw.plane_progress, alpha), fall)
}

/// Highest plane progress drawn while the sim's plane is still on its way.
const PARADROP_DRAWN_PROGRESS_MAX: f32 = 0.9999;
/// Least parachute time drawn while the sim's gun is still in the air (1 mm off the ground).
const PARADROP_DRAWN_FALL_MIN_S: f32 = 1.0e-4;

/// A copy of `pw` as drawn this frame ([`paradrop_render_progress`]).
pub fn paradrop_render_state(pw: &poz2_sim::ParadropWeapon, alpha: f32) -> poz2_sim::ParadropWeapon {
    let (plane_progress, fall_remaining) = paradrop_render_progress(pw, alpha);
    poz2_sim::ParadropWeapon { plane_progress, fall_remaining, ..pw.clone() }
}

/// [`poz2_sim::ParadropWeapon::fall_fraction`] of a drawn `fall_remaining`.
#[cfg(test)]
pub fn paradrop_fall_fraction(pw: &poz2_sim::ParadropWeapon, fall_remaining: f32) -> f32 {
    if pw.fall_total <= 0.0 { 0.0 } else { (fall_remaining / pw.fall_total).clamp(0.0, 1.0) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::m20_replay_tests::flat_world;
    use crate::m21_render_clarity_tests::sim_with;
    use crate::soldier_film_tests::{Stage, joint_places};
    use crate::{FogPov, SquadRole};
    use poz2_art::RgmBone;

    /// A canopy of two joints and one part, and clips of it in which nothing moves, each three
    /// seconds long: enough to hang things on where retail's are not to be had.
    pub(crate) fn paper_canopy() -> (UnitRenderLibrary, SoldierAnimBank) {
        let bone = |name: &str| RgmBone {
            name: name.into(),
            parent: -1,
            local_pos: [0.0; 3],
            local_rot: [0.0, 0.0, 0.0, 1.0],
        };
        let bones = vec![bone("parachute_root"), bone("supply_bone")];
        let bone_keys = bones.iter().map(|b| b.name.clone()).collect();
        let mut lib = UnitRenderLibrary::default();
        lib.parts.insert(UnitArtKind::UsfParachute, vec![(Handle::default(), Handle::default())]);
        lib.skin_palettes.insert(
            UnitArtKind::UsfParachute,
            vec![Some(crate::units::SubmeshSkinData { inverse_bindposes: Handle::default(), palette_to_skel: vec![Some(0)] })],
        );
        lib.skeletons.insert(UnitArtKind::UsfParachute, UnitSkeleton { bones, bone_keys, rifle_bone_index: None });
        let still = |name: &str| RgaClip { name: name.into(), duration: 3.0, channels: HashMap::new() };
        (lib, SoldierAnimBank { clips: CLIPS.iter().map(|(_, name, id)| (*id, still(name))).collect() })
    }

    /// A squad of `n` on its way down on open ground, each man as high up (m) and landing where
    /// (across the squad's middle) `men` says, and doomed or not.
    fn jumpers(vfs: Option<&Vfs>, men: &[(f32, bool)]) -> Stage {
        let mut w = flat_world(85);
        let start: Vec<SquadId> = w.squads.keys().copied().collect();
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        for s in start {
            w.squads.remove(&s);
        }
        let heading = 0.6f32;
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z, sq.facing_yaw) = (4.0, -3.0, heading);
        let n = (sq.models as usize).min(men.len());
        sq.models = n as u32;
        sq.model_hps.truncate(n);
        sq.model_origins.truncate(n);
        let place = |i: usize| (5.0 * (i as f32 - 0.5 * n as f32), 0.7 * i as f32);
        sq.slot_offsets = (0..n).map(place).collect();
        sq.slot_goal_offsets = sq.slot_offsets.clone();
        let models = (0..n).map(|i| ParachuteModel {
            model_index: i,
            start_altitude_m: men[i].0,
            land_x: 4.0 + place(i).0,
            land_z: -3.0 + place(i).1,
            fall_secs: men[i].0 / poz2_sim::commanders::paradrops::PARADROP_DROP_SPEED_MPS,
            doomed: men[i].1,
        });
        let drop = ParatrooperDrop {
            squad_id: id,
            team: 0,
            target_x: 4.0,
            target_z: -3.0,
            centre_x: 4.0,
            centre_z: -3.0,
            heading,
            near_beacon: false,
            elapsed_secs: 0.0,
            models: models.collect(),
        };
        w.m57.drops.push(drop);
        let mut stage = match vfs {
            Some(vfs) => Stage::live(vfs, w, id),
            None => Stage::new(w, id),
        };
        stage.draw.add_systems(hang_canopies.after(crate::sync_corpses_and_gore));
        stage
    }

    /// Where the joints of every canopy are, by the spot its load comes down on.
    fn canopies(stage: &mut Stage) -> Vec<(Vec2, Vec<Vec3>)> {
        let all: Vec<(Vec2, Transform, Vec<Entity>)> = stage
            .world
            .query::<(&Canopy, &Transform)>()
            .iter(&stage.world)
            .map(|(c, t)| (c.it.at, *t, c.joints.clone()))
            .collect();
        let places = |t, joints: &[Entity]| joint_places(&stage.world, UnitArtKind::UsfParachute, t, joints).unwrap();
        all.into_iter().map(|(at, t, joints)| (at, places(t, &joints))).collect()
    }

    /// The joint of `kind` with this name.
    fn joint(stage: &Stage, kind: UnitArtKind, name: &str) -> usize {
        let keys = &stage.world.resource::<UnitRenderLibrary>().skeletons[&kind].bone_keys;
        keys.iter().position(|k| k == name).unwrap_or_else(|| panic!("{kind:?} has no {name}"))
    }

    const MAN: UnitArtKind = UnitArtKind::SovietInfantry;
    const SILK: UnitArtKind = UnitArtKind::UsfParachute;

    /// Four men come down, the second of them on a roof. Each hangs from his canopy's lines and
    /// sinks evenly at any frame rate, comes to the ground without a jolt, and is on his feet
    /// again a few seconds later, the unlucky one excepted; and the canopies are gone.
    #[test]
    fn m85_a_paratrooper_hangs_lands_and_gets_up() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        for fps in [30.0f32, 60.0, 144.0] {
            let falls = [(9.0f32, false), (10.5, true), (12.0, false), (13.2, false)];
            let mut stage = jumpers(Some(&vfs), &falls);
            let (hips, ribs) = (joint(&stage, MAN, "metarig_pelvis"), joint(&stage, MAN, "metarig_ribcage"));
            let hook = joint(&stage, SILK, "parachute_connector");
            let mut was: HashMap<Entity, Vec<Vec3>> = HashMap::new();
            let (mut t, mut hardest, mut fastest, mut slack, mut hung) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0);
            let mut sinks: HashMap<Entity, f32> = HashMap::new();
            while t < 8.0 {
                let dt = 1.0 / fps;
                stage.frame(dt);
                t += dt;
                let silk = canopies(&mut stage);
                let film = stage.film.last().unwrap();
                for (man, limbs) in &film.limbs {
                    let Some(before) = was.get(man) else { continue };
                    let top = before.iter().zip(limbs).map(|(a, b)| a.distance(*b) / dt).fold(0.0, f32::max);
                    fastest = fastest.max(top);
                    let v = (limbs[hips].y - before[hips].y) / dt;
                    if let Some(v0) = sinks.insert(*man, v) {
                        hardest = hardest.max((v - v0).abs());
                    }
                    let hangs = film.men.get(man).is_some_and(|m| m.doing.base == Some(SoldierClipId::ParaHang));
                    if hangs && before[hips].y > 2.6 {
                        assert!((v + 6.0).abs() < 0.35, "{fps} fps: he sinks at {v} m/s");
                        let lines = silk.iter().map(|(_, c)| c[hook].distance(limbs[ribs])).fold(f32::MAX, f32::min);
                        slack = slack.max(lines);
                        hung += 1;
                    }
                }
                was.clone_from(&film.limbs);
            }
            println!("{fps} fps: joints at most {fastest:.1} m/s, hips change by {hardest:.2} m/s, lines {slack:.2} m off");
            assert!(hung as f32 > 6.0 * fps, "{fps} fps: they were filmed in the air");
            assert!(fastest < 19.0, "{fps} fps: a joint goes at {fastest} m/s");
            // The hardest a man is slowed when he hits the ground is what retail's clip has.
            assert!(hardest < 6.0, "{fps} fps: his hips jump by {hardest} m/s");
            assert!(slack < 0.2, "{fps} fps: the lines are {slack} m from his back");
            assert!(canopies(&mut stage).is_empty(), "{fps} fps: a canopy is left");
            let film = stage.film.last().unwrap();
            let up = film.limbs.iter().filter(|(_, l)| l[hips].y > 0.8).count();
            let flat = film.limbs.iter().filter(|(_, l)| l[hips].y < 0.4).count();
            assert_eq!((up, flat), (3, 1), "{fps} fps");
        }
    }

    /// A man shot in the air hangs dead on his lines, comes down with his canopy as fast as the
    /// others, and stays where he falls. Nothing marks the ground under him while he hangs.
    #[test]
    fn m85_a_man_shot_in_the_air_comes_down_under_his_canopy() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let mut stage = jumpers(Some(&vfs), &[(15.0, false), (18.0, false), (16.2, false)]);
        let hips = joint(&stage, MAN, "metarig_pelvis");
        stage.roll(1.0, 60.0);
        stage.kill(1);
        let frames = 60 * 7;
        let mut way: Vec<(f32, Vec3)> = Vec::new();
        for k in 0..frames {
            let before = stage.film.last().unwrap().clone();
            stage.frame(1.0 / 60.0);
            let now = stage.film.last().unwrap();
            let body = now.limbs.iter().find(|(e, _)| !now.men.contains_key(e)).map(|(_, l)| l.clone());
            let body = body.unwrap_or_else(|| panic!("frame {k}: no body"));
            if k == 0 {
                // He takes over from the man who hung there, in the pose he was in.
                let living = before.limbs.iter().find(|(e, _)| !now.limbs.contains_key(e)).map(|(_, l)| l).unwrap();
                let off = living.iter().zip(&body).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
                assert!(off < 0.2, "he jumps {off} m when he is hit");
                let marks = stage.world.query_filtered::<&Children, With<crate::BattlefieldCorpse>>();
                let marks = { marks }.iter(&stage.world).map(|c| c.len()).sum::<usize>();
                assert_eq!(marks, 1, "his body and nothing on the ground");
            }
            way.push(((k as f32 + 1.0) / 60.0, body[hips]));
        }
        assert_eq!(stage.film.last().unwrap().men.len(), 2, "the others live");
        let in_the_air: Vec<f32> = way.windows(2).filter(|w| w[0].1.y > 3.0).map(|w| 60.0 * (w[0].1.y - w[1].1.y)).collect();
        assert!(in_the_air.len() > 90, "he was {} frames in the air", in_the_air.len());
        assert!(in_the_air.iter().all(|v| (v - 6.0).abs() < 0.6), "{in_the_air:?}");
        let fastest = way.windows(2).map(|w| 60.0 * w[0].1.distance(w[1].1)).fold(0.0, f32::max);
        // The third frame of retail's own clip has them at 10.7 m/s.
        assert!(fastest < 11.0, "his hips go at {fastest} m/s");
        let last = way.last().unwrap().1;
        assert!(last.y < 0.4, "he lies: {last}");
        let after = way.iter().filter(|w| w.0 > 6.0).map(|w| w.1.distance(last)).fold(0.0, f32::max);
        assert!(after < 0.01, "he lies still, not {after} m");
    }

    /// What the simulation counts eight times a second comes down evenly at any frame rate: a
    /// bare crate at retail's ten metres a second, one under a canopy and a gun ever slower.
    #[test]
    fn m85_crates_and_guns_fall_evenly_between_the_ticks() {
        for fps in [30.0f32, 60.0, 144.0] {
            let mut w = flat_world(85);
            w.supply_crates.clear();
            for (id, manpower) in [(1, 0.0), (2, 120.0)] {
                w.supply_crates.push(SupplyCrate {
                    id,
                    owner_team: 0,
                    x: 10.0,
                    z: 10.0,
                    fall_remaining: 3.0,
                    manpower,
                    fuel: 0.0,
                    munitions: 60.0,
                });
            }
            w.paradrop_weapons.push(gun(4.5));
            let mut since = 0.0f32;
            let mut heights: [Vec<f32>; 3] = Default::default();
            for _ in 0..(4.4 * fps) as usize {
                since += 1.0 / fps;
                while since >= SIM_DT {
                    since -= SIM_DT;
                    w.step();
                }
                for (i, look) in [(0, false), (1, true)] {
                    if let Some(c) = w.supply_crates.iter().find(|c| c.id == i as u32 + 1 && c.fall_remaining > since) {
                        assert_eq!(look_of(&w, c).1, look);
                        heights[i].push(crate_now(c, look, since).height);
                    }
                }
                if let Some(pw) = w.paradrop_weapons.first().filter(|p| p.fall_remaining > since) {
                    heights[2].push(gun_now(&w, pw, since).height);
                }
            }
            for (what, h, first, last) in
                [("bare", &heights[0], 10.0, 10.0), ("canopied", &heights[1], 14.5, 5.5), ("gun", &heights[2], 14.1, 5.5)]
            {
                let v: Vec<f32> = h.windows(2).map(|h| (h[0] - h[1]) * fps).collect();
                assert!(v.len() as f32 > 2.8 * fps, "{what} at {fps} fps: {} frames", v.len());
                let jolt = v.windows(2).map(|v| (v[1] - v[0]).abs()).fold(0.0, f32::max);
                assert!(jolt < 4.0 / fps, "{what} at {fps} fps changes by {jolt} m/s in a frame");
                assert!((v[0] - first).abs() < 0.4, "{what} at {fps} fps starts at {} m/s", v[0]);
                assert!((v[v.len() - 1] - last).abs() < 0.4, "{what} at {fps} fps lands at {} m/s", v[v.len() - 1]);
                assert!(h[h.len() - 1] < 0.7, "{what} at {fps} fps is still {} m up", h[h.len() - 1]);
            }
        }
    }

    /// An anti-tank gun out of its plane, `fall` seconds before it lands.
    fn gun(fall: f32) -> ParadropWeapon {
        ParadropWeapon {
            id: 7,
            owner: 0,
            faction: poz2_sim::Faction::UsForces,
            role: SquadRole::AtGun,
            retail_squad: poz2_sim::PARADROP_AT_GUN_SQUAD.to_string(),
            x: -8.0,
            z: 6.0,
            plane_progress: 0.5,
            fall_remaining: fall,
            fall_total: poz2_sim::PARADROP_FALL_SECS,
            plane_yaw: 0.4,
            display_name: "57mm".into(),
            weapon: None,
        }
    }

    /// The simulation's list of a drop moves up when a man is lost, and is gone with the last
    /// man down; a man stays with his own jump all the same.
    #[test]
    fn m85_a_jump_follows_its_man() {
        let mut stage = jumpers(None, &[(12.0, false), (15.0, false), (18.0, false)]);
        let id = stage.id;
        let mut sim = stage.sim();
        let w = &mut sim.world;
        let of = |w: &SimWorld, was, slot, secs| Jump::next(was, w, id, slot, 0.0, secs);
        let second = of(w, None, 1, 0.0).expect("he hangs");
        assert_eq!((second.left, second.height()), (2.5, 15.0));
        let m = &mut w.m57.drops[0];
        m.elapsed_secs = 0.5;
        m.models.remove(0);
        for m in &mut m.models {
            m.model_index -= 1;
        }
        // The first is dead: the second has his place in the list, and hangs where he hung.
        let now = of(w, Some(second), 0, 0.5).unwrap();
        assert_eq!((now.spot, now.left), (second.spot, 2.0));
        w.m57.drops[0].elapsed_secs = 2.9;
        let down = of(w, Some(now), 0, 0.1).unwrap();
        assert!(!down.hangs() && (down.left + 0.4).abs() < 1e-5 && down.height() == 0.0, "{down:?}");
        assert_eq!(of(w, None, 0, 0.0), None, "nobody goes up again who is down");
        w.m57.drops.clear();
        let later = of(w, Some(down), 0, 0.25).unwrap();
        assert!((later.left + 0.65).abs() < 1e-5, "he goes on by himself: {later:?}");
        assert_eq!(of(w, None, 1, 0.0), None);
    }

    /// Orders and fire get a man out of his harness, though not before he has come to his senses;
    /// left alone he gets up in his own time.
    #[test]
    fn m85_a_landing_is_broken_off_when_the_squad_needs_the_man() {
        let (_, bank) = paper_canopy();
        let jump = |left| Jump { spot: Vec2::ZERO, heading: 0.0, left, speed: 6.0, doomed: false };
        assert!(jump(0.5).goes_on(&bank, || true), "nobody leaves his canopy in the air");
        assert!(jump(-0.5).goes_on(&bank, || true));
        assert!(!jump(-1.5).goes_on(&bank, || true));
        assert!(jump(-1.5).goes_on(&bank, || false));
        assert!(!jump(-3.5).goes_on(&bank, || false), "he is up");
        assert!(!jump(-0.1).goes_on(&SoldierAnimBank::default(), || false), "nothing to play");

        let mut stage = jumpers(None, &[(6.0, false), (6.0, false)]);
        let id = stage.id;
        let asks = |stage: &mut Stage| {
            let sim = stage.sim();
            needed(&sim.world, &sim.world.squads[&id], 0)
        };
        assert!(!asks(&mut stage));
        stage.sim().world.squads.get_mut(&id).unwrap().suppression = 0.6;
        assert!(asks(&mut stage), "he takes cover");
        stage.sim().world.squads.get_mut(&id).unwrap().suppression = 0.0;
        assert!(!asks(&mut stage));
        stage.sim().world.m57.drops.clear();
        stage.walk_to(40.0, 0.0);
        stage.sim().world.step();
        assert!(asks(&mut stage), "he is sent off");
    }

    /// Nobody sees what the other side drops where he has no eyes: not on the map, not on the
    /// minimap, and no canopies over nothing.
    #[test]
    fn m85_an_enemys_drop_stays_in_the_fog() {
        let mut w = flat_world(85);
        w.squads.clear();
        w.supply_crates.clear();
        w.supply_crates.push(SupplyCrate {
            id: 3,
            owner_team: 0,
            x: 0.0,
            z: 0.0,
            fall_remaining: 1.0,
            manpower: 120.0,
            fuel: 0.0,
            munitions: 0.0,
        });
        w.paradrop_weapons.push(gun(2.0));
        assert!(!w.is_point_revealed_to_team(1, 0.0, 0.0) && !w.is_point_revealed_to_team(1, -8.0, 6.0));
        for (pov, seen) in [(FogPov::Team0Blue, true), (FogPov::Team1Red, false), (FogPov::ObserverAll, true)] {
            assert_eq!(crates_seen(&w, pov_team(pov)).count(), usize::from(seen));
            let (lib, bank) = paper_canopy();
            let mut world = World::new();
            world.insert_resource(sim_with(w.clone(), pov));
            world.insert_resource(Time::<()>::default());
            world.insert_resource(SharedAssets::default());
            world.insert_resource(RetailSetPieceAssets::default());
            world.insert_resource(lib);
            world.insert_resource(bank);
            let mut draw = Schedule::default();
            draw.add_systems((sync_crates, crate::sync_paradrop_weapons, hang_canopies).chain());
            draw.run(&mut world);
            draw.run(&mut world);
            let want = if seen { Visibility::Visible } else { Visibility::Hidden };
            let canopies: Vec<Visibility> = world.query_filtered::<&Visibility, With<Canopy>>().iter(&world).copied().collect();
            assert_eq!(canopies, [want; 2], "{pov:?}");
            let crates: Vec<Visibility> = world.query_filtered::<&Visibility, With<CrateVisual>>().iter(&world).copied().collect();
            assert_eq!(crates, [want], "{pov:?}");
            let guns = world.query_filtered::<&Visibility, With<crate::ParadropCargoVisual>>();
            assert_eq!({ guns }.iter(&world).copied().collect::<Vec<_>>(), [want], "{pov:?}");
        }
    }

    #[test]
    fn m85_a_crate_is_what_is_in_it() {
        use UnitArtKind::*;
        let mut w = flat_world(85);
        let c = |id, manpower, fuel, munitions| SupplyCrate {
            id,
            owner_team: 0,
            x: 0.0,
            z: 0.0,
            fall_remaining: 3.0,
            manpower,
            fuel,
            munitions,
        };
        w.m72.cards.crates.insert(8, CrateKind::Medical);
        w.m72.cards.crates.insert(9, CrateKind::SvtRifles);
        for (crate_, look) in [
            (c(1, 0.0, 0.0, 60.0), (SupplyMunitions, false)),
            (c(2, 0.0, 35.0, 0.0), (SupplyFuel, false)),
            (c(3, 120.0, 0.0, 0.0), (ParadropCrate, true)),
            (c(4, 0.0, 35.0, 60.0), (ParadropCrate, true)),
            (c(8, 0.0, 0.0, 0.0), (SupplyMedical, false)),
            (c(9, 0.0, 0.0, 60.0), (ParadropCrate, true)),
        ] {
            assert_eq!(look_of(&w, &crate_), look, "{crate_:?}");
        }
    }

    /// The crates and their speeds are those of retail's blueprints, and every model is there and
    /// stands on the ground.
    #[test]
    fn m85_crates_fall_as_retails_do() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        for (blueprint, model, canopy) in [
            ("supply_drop_munitions", CRATES[0].1, false),
            ("supply_drop_fuel", CRATES[1].1, false),
            ("supply_drop_medical_supplies", CRATES[2].1, false),
            ("soviet_supply_crate", CRATES[3].1, true),
            ("paradrop_crate_ostruppen_supplies_mp", CRATES[3].1, true),
        ] {
            let bytes = vfs.read(&format!("attrib/ebps/props/{blueprint}.rgd")).expect(blueprint);
            let root = poz2_rgd::RgdFile::parse(&bytes).expect(blueprint).root;
            let speed = root.get_path(&["paradrop_ext", "drop_speed"]).and_then(|v| v.as_f32()).expect(blueprint);
            assert_eq!(speed, if canopy { CANOPY_MPS } else { BARE_MPS }, "{blueprint}");
            let model = crate::props::parse_intact(&vfs, model, &vfs.read(model).expect(model)).expect(model);
            let ys = || model.submeshes.iter().flat_map(|s| s.positions.iter().map(|p| p[1]));
            let (low, high) = (ys().fold(f32::MAX, f32::min), ys().fold(f32::MIN, f32::max));
            assert!((-0.1..0.1).contains(&low) && (0.7..3.0).contains(&high), "{blueprint}: {low} to {high}");
        }
    }

    /// A load swings on the lines without a jerk, hangs still in the end and stands at its foot
    /// once it is down; it never dips into the ground on the way.
    #[test]
    fn m85_a_load_swings_and_lands_level() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let stage = jumpers(Some(&vfs), &[(6.0, false)]);
        let rig = Rig::of(stage.world.resource(), stage.world.resource()).expect("retail's canopy");
        assert_eq!(rig.hook(0.0), Transform::IDENTITY);
        let corners = [(-0.93, -0.93), (-0.93, 0.93), (0.93, -0.93), (0.93, 0.93)].map(|(x, z)| Vec3::new(x, 0.0, z));
        let (mut widest, mut fastest, mut lowest) = (0.0f32, 0.0f32, f32::MAX);
        let step = 1.0 / 240.0;
        let mut was: Option<Transform> = None;
        for k in 0..=1100 {
            let left = 4.5 - k as f32 * step;
            let at = rig.hook(left);
            widest = widest.max(at.translation.xz().length());
            if let Some(was) = was {
                fastest = fastest.max(corners.iter().map(|c| at.transform_point(*c).distance(was.transform_point(*c))).fold(0.0, f32::max) / step);
            }
            was = Some(at);
            let height = crate_height(left, true);
            lowest = corners.iter().map(|c| at.transform_point(*c).y + height).fold(lowest, f32::min);
        }
        println!("a load swings {widest:.2} m wide, at most {fastest:.2} m/s, lowest corner {lowest:.2} m");
        assert!(widest > 0.5, "it hangs there like a stone: {widest} m");
        // Retail's canopy swings its load as fast as that; a hop between two frames is far faster.
        assert!(fastest < 5.0, "it jerks at {fastest} m/s");
        assert!(lowest > -0.05, "a corner is {lowest} m underground");
    }

    /// The box every part of a canopy is culled by holds all of it in every clip, scaled up as it
    /// opens and seen from the foot of its load.
    #[test]
    fn m85_a_canopy_stays_inside_its_box() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let bank = SoldierAnimBank::load_from_vfs(&vfs);
        let path = crate::units::retail_rgm_of(SILK).expect("a canopy");
        let model = poz2_art::RgmModel::parse(&vfs.read(path).expect(path)).expect(path);
        let keys: Vec<String> = model.bones.iter().map(|b| b.name.to_ascii_lowercase()).collect();
        let skel = UnitSkeleton { bones: model.bones.clone(), bone_keys: keys.clone(), rifle_bone_index: None };
        let rig = Rig { skel: &skel, bank: &bank, load: 0 };
        let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
        for (_, name, id) in CLIPS {
            assert!(bank.clips.contains_key(&id), "{name} is not there");
            for k in 0..=60 {
                let mut posed: Vec<Mat4> = Vec::new();
                for (bone, local) in model.bones.iter().zip(rig.at(id, k as f32 / 60.0)) {
                    let up = usize::try_from(bone.parent).ok().map_or(Mat4::IDENTITY, |p| posed[p]);
                    posed.push(up * local.compute_matrix());
                }
                for sub in &model.submeshes {
                    let skin = |b: &poz2_art::RgmPaletteBone| {
                        let bone = keys.iter().position(|k| *k == b.name.to_ascii_lowercase());
                        // Nothing may hang on the palette's "identity".
                        bone.map_or(Mat4::NAN, |i| posed[i] * Mat4::from_cols_array_2d(&b.inv_bind_cols))
                    };
                    let skin: Vec<Mat4> = sub.bone_palette.iter().map(skin).collect();
                    let b_names = |sub: &poz2_art::RgmSubmesh, v: usize| {
                        format!("{:?}", sub.joint_indices[v].map(|j| sub.bone_palette[j as usize].name.clone()))
                    };
                    for (v, p) in sub.positions.iter().enumerate() {
                        let m = crate::units::blended_skin_matrix(&skin, sub.joint_indices[v], sub.joint_weights.get(v));
                        let at = m.transform_point3(Vec3::from_array(*p));
                        assert!(at.is_finite(), "{}: a point that hangs on nothing", b_names(sub, v));
                        (low, high) = (low.min(at), high.max(at));
                    }
                }
            }
        }
        println!("a canopy covers {low:.2} to {high:.2}");
        assert!(low.cmpge(REACH.0).all() && high.cmple(REACH.1).all(), "{low} to {high} is not inside {REACH:?}");
        assert!((low - REACH.0).max_element() < 1.5 && (REACH.1 - high).max_element() < 1.5, "the box is too big");
    }

    /// A gun without a crew stands on the floor of the crater it was lost in.
    #[test]
    fn m85_lost_weapons_lie_in_the_craters_they_were_lost_in() {
        let grid = crate::terrain::TerrainMeshGrid { x0: -10.0, z0: -10.0, dx: 1.0, dz: 1.0, verts_x: 21, verts_z: 21 };
        let hole = |i: usize| {
            let (x, z) = ((i % 21) as f32 - 10.0, (i / 21) as f32 - 10.0);
            (Vec2::new(x, z).length() - 3.0).clamp(-1.5, 0.0)
        };
        let craters =
            TerrainCraterDeform { crater_grid: Some(grid), crater_drop: (0..21 * 21).map(hole).collect(), ..default() };
        let w = flat_world(85);
        let level = w.height_at(0.0, 0.0);
        let mut world = World::new();
        world.insert_resource(sim_with(w, FogPov::ObserverAll));
        let lies = |world: &mut World, x: f32| world.spawn((Transform::from_xyz(x, level, 0.0), DroppedWeaponVisual { drop_id: 1 })).id();
        let (inside, outside) = (lies(&mut world, 0.0), lies(&mut world, 8.0));
        let mut draw = Schedule::default();
        draw.add_systems(seat_lost_weapons);
        draw.run(&mut world);
        let height = |world: &World, e| world.get::<Transform>(e).unwrap().translation.y - level;
        assert_eq!((height(&world, inside), height(&world, outside)), (0.0, 0.0), "no crater yet");
        world.insert_resource(craters);
        draw.run(&mut world);
        assert!((height(&world, inside) + 1.5).abs() < 1e-4, "it floats {} m over the floor", height(&world, inside) + 1.5);
        assert_eq!(height(&world, outside), 0.0);
    }

    #[test]
    #[ignore = "prints a jump, frame by frame"]
    fn m85_print_a_jump() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let mut stage = jumpers(Some(&vfs), &[(12.0, false), (15.0, true), (18.0, false), (12.6, false), (13.2, false), (13.8, false)]);
        let lib = stage.world.resource::<UnitRenderLibrary>();
        let own = &lib.skeletons[&UnitArtKind::SovietInfantry].bone_keys;
        let silk = &lib.skeletons[&UnitArtKind::UsfParachute].bone_keys;
        let joint = |keys: &[String], name: &str| keys.iter().position(|k| k == name).unwrap_or_else(|| panic!("no {name}"));
        let (hips, ribs, toe) = (joint(own, "metarig_pelvis"), joint(own, "metarig_ribcage"), joint(own, "metarig_llegtoe1"));
        let (connector, top) = (joint(silk, "parachute_connector"), joint(silk, "parachute_top"));
        let shot = std::env::var("POZ2_M85_SHOT").ok().and_then(|s| s.parse::<f32>().ok());
        let mut t = 0.0;
        for k in 0..60 * 9 {
            stage.frame(1.0 / 60.0);
            t += 1.0 / 60.0;
            if shot.is_some_and(|s| t >= s && t - 1.0 / 60.0 < s) {
                stage.kill(2);
            }
            if k % 6 != 0 {
                continue;
            }
            let silk = canopies(&mut stage);
            let film = stage.film.last().unwrap();
            let mut men: Vec<_> = film.limbs.iter().map(|(e, l)| (*e, l.clone(), film.men.get(e).copied())).collect();
            men.sort_by(|a, b| a.1[hips].x.total_cmp(&b.1[hips].x));
            let line: Vec<String> = men
                .iter()
                .map(|(_, l, man)| {
                    let near = silk.iter().min_by(|a, b| {
                        let d = |c: &Vec<Vec3>| c[connector].distance(l[ribs]);
                        d(&a.1).total_cmp(&d(&b.1))
                    });
                    let c = near.map_or((f32::NAN, f32::NAN), |c| (c.1[connector].distance(l[ribs]), c.1[top].y));
                    let clip = man.and_then(|m| m.doing.base).map_or("dead".into(), |b| format!("{b:?}"));
                    format!("{:5.2} {:5.2} {:4.2} {:5.2} {clip:<9}", l[hips].y, l[toe].y, c.0, c.1)
                })
                .collect();
            println!("{t:5.2} {} | {}", silk.len(), line.join(" | "));
        }
    }

    fn drop_at(plane: f32, fall: f32) -> poz2_sim::ParadropWeapon {
        poz2_sim::ParadropWeapon {
            id: 1,
            owner: 0,
            faction: poz2_sim::Faction::UsForces,
            role: poz2_sim::SquadRole::MachineGun,
            retail_squad: String::new(),
            x: 0.0,
            z: 0.0,
            plane_progress: plane,
            fall_remaining: fall,
            fall_total: poz2_sim::PARADROP_FALL_SECS,
            plane_yaw: 0.0,
            display_name: String::new(),
            weapon: None,
        }
    }

    #[test]
    fn bug257_paradrop_descends_smoothly_between_ticks() {
        let dt = poz2_sim::SIM_DT;
        let release = poz2_sim::PARADROP_RELEASE_PROGRESS + 0.01;
        // Two consecutive sim ticks, drawn at 8 frames each.
        let mut heights = Vec::new();
        for tick in 0..3 {
            let pw = drop_at(release, poz2_sim::PARADROP_FALL_SECS - 1.0 - dt * tick as f32);
            for f in 0..8 {
                let (_, fall) = paradrop_render_progress(&pw, f as f32 / 8.0);
                heights.push(paradrop_fall_fraction(&pw, fall));
            }
        }
        let steps: Vec<f32> = heights.windows(2).map(|w| w[0] - w[1]).collect();
        let expect = dt / 8.0 / poz2_sim::PARADROP_FALL_SECS;
        for s in &steps {
            assert!((s - expect).abs() < 1e-4, "uniform frame steps, got {s} vs {expect}");
        }
        // The last tick before landing reaches the ground, never below it.
        let pw = drop_at(release, dt * 0.5);
        let (_, fall) = paradrop_render_progress(&pw, 1.0);
        assert!(fall > 0.0 && fall <= 1.0e-3, "lands flush without crossing the sim: {fall}");
        let landed = drop_at(1.0, 0.0);
        assert_eq!(paradrop_render_progress(&landed, 0.7), (1.0, 0.0));
        // Still in the plane: no fall yet, plane glides.
        let pw = drop_at(0.1, poz2_sim::PARADROP_FALL_SECS);
        let (p0, f0) = paradrop_render_progress(&pw, 0.0);
        let (p1, f1) = paradrop_render_progress(&pw, 0.5);
        assert!(p1 > p0 && f0 == f1);
    }
}
