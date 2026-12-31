//! Anti-tank weapons fired and thrown by infantry: Panzerfaust, Panzerschreck, Bazooka, PIAT,
//! anti-tank rifle grenades and thrown anti-tank grenades.
//!
//! JD: infantry did not appear to throw or fire them. The sim settles a snare the moment its
//! wind-up ends and says nothing of it, and a rocket launcher's shot was drawn as a rifle
//! bullet. Here each one is a round: it leaves the man who fires it with a flash (and, out of
//! an open tube, a blast behind him), flies to the vehicle with fire and smoke behind it, and
//! goes off against the plate.
//!
//! A snare's release is read from [`Squad::pending_snare`]: it is gone the tick its wind-up
//! runs out, and paid for when it was let fly ([`SnareWatch`]).

use std::collections::BTreeMap;

use super::*;
use crate::anim::{self, SoldierAnimBank, SoldierClipId, SoldierSkeletonRoot};
use crate::battle_fx::{self, ExplosionFxAssets};
use crate::ordnance_models::{OrdnanceArt, OrdnanceModel};
use poz2_sim::abilities::squad_kit_card::AbilityLockReason;
use poz2_sim::{ShotEvent, Squad, TickerKind};

/// What a man fires or throws at a vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AtRound {
    Panzerfaust,
    Panzerschreck,
    Bazooka,
    Piat,
    /// Fired off the muzzle of a rifle.
    RifleGrenade,
    /// Thrown: the Conscripts' RPG, the engineers' HEAT grenade.
    HandGrenade,
}

impl AtRound {
    /// The round of retail weapon `stem`, `None` for a weapon that is none of these.
    pub(crate) fn of_weapon(stem: &str) -> Option<Self> {
        let has = |keys: &[&str]| keys.iter().any(|k| stem.contains(k));
        Some(if has(&["panzerfaust"]) {
            Self::Panzerfaust
        } else if has(&["schreck"]) {
            Self::Panzerschreck
        } else if has(&["bazooka"]) {
            Self::Bazooka
        } else if has(&["piat"]) {
            Self::Piat
        } else if has(&["rifle_grenade"]) {
            Self::RifleGrenade
        } else if has(&["anti_tank_grenade", "heat_grenade", "rpg_4"]) {
            Self::HandGrenade
        } else {
            return None;
        })
    }

    fn body(self) -> OrdnanceModel {
        match self {
            Self::Panzerfaust => OrdnanceModel::PanzerfaustWarhead,
            Self::Panzerschreck => OrdnanceModel::PanzerschreckRocket,
            Self::Bazooka => OrdnanceModel::BazookaRocket,
            Self::Piat => OrdnanceModel::PiatBomb,
            Self::RifleGrenade => OrdnanceModel::RifleGrenade,
            Self::HandGrenade => OrdnanceModel::Rpg43,
        }
    }

    /// Drawn speed (m/s): slower than the real thing, so the eye can follow it.
    fn speed_mps(self) -> f32 {
        match self {
            Self::Panzerschreck | Self::Bazooka => 50.0,
            Self::Panzerfaust => 40.0,
            Self::Piat | Self::RifleGrenade => 42.0,
            Self::HandGrenade => 17.0,
        }
    }

    /// Top of its arc over the straight line, for each metre it flies.
    fn loft(self) -> f32 {
        match self {
            Self::Panzerschreck | Self::Bazooka => 0.004,
            Self::Panzerfaust => 0.03,
            Self::Piat | Self::RifleGrenade => 0.05,
            Self::HandGrenade => 0.17,
        }
    }

    /// Seconds it takes over `dist` metres.
    pub(crate) fn flight_secs(self, dist: f32) -> f32 {
        (dist / self.speed_mps()).clamp(0.12, 1.3)
    }

    /// Whether it leaves an open tube, with a blast out of the back of it.
    fn recoilless(self) -> bool {
        matches!(self, Self::Panzerfaust | Self::Panzerschreck | Self::Bazooka)
    }

    /// Whether its motor burns on the way.
    fn rocket(self) -> bool {
        matches!(self, Self::Panzerschreck | Self::Bazooka)
    }

    /// Where it leaves the man, from his feet (left, up, ahead).
    fn leaves_from(self) -> Vec3 {
        match self {
            // The end of the tube in retail's `panzerfaust_100/kneel/fire`.
            Self::Panzerfaust => Vec3::new(-0.12, 1.02, 0.61),
            Self::HandGrenade => Vec3::new(-0.35, 1.75, 0.35),
            _ => Vec3::new(-0.15, 1.05, 0.75),
        }
    }
}

/// The round of `shot`, if a man's rocket launcher or PIAT fired it.
pub(crate) fn launcher_round(shot: &ShotEvent) -> Option<AtRound> {
    if shot.is_cannon {
        return None;
    }
    AtRound::of_weapon(shot.weapon_stem.as_str())
        .filter(|r| !matches!(r, AtRound::RifleGrenade | AtRound::HandGrenade))
}

/// The snare `sq` is winding up.
pub(crate) fn snare_round(world: &SimWorld, sq: &Squad) -> Option<AtRound> {
    let pending = sq.pending_snare.as_ref()?;
    let faction = world.players.get(sq.owner as usize).map_or(sq.origin_faction, |p| p.faction);
    let snare = pending
        .kit_spec
        .as_ref()
        .and_then(|kit| poz2_sim::stats::retail_at_snare(&kit.stem))
        .unwrap_or_else(|| poz2_sim::stats::retail_at_snare_for_squad(faction, &sq.retail_squad));
    Some(AtRound::of_weapon(snare.weapon).unwrap_or(AtRound::HandGrenade))
}

/// Metres from a hull's middle to the plate a round strikes, and how high up that is.
const HULL_REACH_M: f32 = 1.7;
const HULL_HIT_UP_M: f32 = 1.25;
/// How much larger than life the round is drawn (its art is already
/// [`ordnance_models::ORDNANCE_DRAWN_SCALE`] times true size).
const BODY_SCALE: f32 = 1.6;
/// Metres between its puffs of smoke: less than one is wide a moment after it is laid, so they
/// run into each other and the trail has no links.
const SMOKE_GAP_M: f32 = 0.5;
const TRAIL_POINTS_PER_FRAME: usize = 10;

/// Which part of a round's fireworks a drawn thing is.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtFx {
    Muzzle,
    Backblast,
    Trail,
    Impact,
}

/// A round on its way.
#[derive(Component, Debug, Clone)]
pub(crate) struct AtRoundInFlight {
    pub round: AtRound,
    pub team: u8,
    pub from: Vec3,
    pub to: Vec3,
    /// The vehicle it will strike, followed as it drives.
    pub target: Option<SquadId>,
    /// It hits the ground instead.
    pub miss: bool,
    /// Whether the hull is to be rocked by this (a [`ShotEvent`] rocks it already).
    rocks: bool,
    pub age: f32,
    pub secs: f32,
    last: Vec3,
    carry_m: f32,
}

impl AtRoundInFlight {
    /// Where it is `u` of the way there.
    pub(crate) fn at(&self, u: f32) -> Vec3 {
        let u = u.clamp(0.0, 1.0);
        let lift = 4.0 * u * (1.0 - u) * self.round.loft() * self.from.distance(self.to);
        self.from.lerp(self.to, u) + Vec3::Y * lift
    }

    fn heading(&self, u: f32) -> Vec3 {
        let u = u.clamp(0.0, 0.98);
        (self.at(u + 0.02) - self.at(u)).normalize_or(Vec3::Z)
    }
}

/// A snare as it was wound up when last looked at.
#[derive(Debug, Clone)]
struct Winding {
    round: AtRound,
    remaining: f32,
    target: Option<SquadId>,
    aim: (f32, f32),
    kit: Option<Box<poz2_sim::squad_kits::RetailAbilitySpec>>,
}

/// Every snare being wound up, to see each one go.
#[derive(Default)]
pub(crate) struct SnareWatch {
    tick: Option<u64>,
    last_ticker: u32,
    winding: BTreeMap<SquadId, Winding>,
}

/// A snare that has just left a man's hands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SnareLaunch {
    pub squad: SquadId,
    pub round: AtRound,
    pub target: Option<SquadId>,
    pub aim: (f32, f32),
}

impl SnareWatch {
    /// The snares let fly since the last look. One called off (an order, a retreat, a death,
    /// a target out of its reach, no munitions left) is not among them.
    pub(crate) fn launched(&mut self, world: &SimWorld) -> Vec<SnareLaunch> {
        let ticks = self.tick.replace(world.tick).and_then(|t| world.tick.checked_sub(t));
        if ticks == Some(0) {
            return Vec::new();
        }
        // A seek in a replay is not a moment that passed.
        let passed = ticks.filter(|t| *t <= 40).map(|t| t as f32 * poz2_sim::SIM_DT);
        let mut out = Vec::new();
        for (id, was) in std::mem::take(&mut self.winding) {
            let (Some(passed), Some(sq)) = (passed, world.squads.get(&id)) else { continue };
            if sq.pending_snare.is_some() || was.remaining > passed + 1.0e-3 || sq.models == 0 || sq.retreating {
                continue;
            }
            let out_of_reach = world.tickers.iter().any(|t| {
                t.id > self.last_ticker
                    && t.kind == TickerKind::Bounce
                    && t.text == "TARGET OUT OF RANGE"
                    && Vec2::new(t.x - sq.x, t.z - sq.z).length() < 0.5
            });
            // It recharges once it has flown; one that could not be paid for never left.
            let paid = match &was.kit {
                Some(kit) => matches!(world.ability_lock(sq, kit), None | Some(AbilityLockReason::Cooldown)),
                None => sq.at_grenade_cooldown_ticks > 0,
            };
            if paid && !out_of_reach {
                out.push(SnareLaunch { squad: id, round: was.round, target: was.target, aim: was.aim });
            }
        }
        self.last_ticker = world.tickers.iter().map(|t| t.id).max().unwrap_or(0).max(self.last_ticker);
        for sq in world.squads.values() {
            if let Some((p, round)) = sq.pending_snare.as_ref().zip(snare_round(world, sq)) {
                let kit = p.kit_spec.clone();
                let aim = (p.x, p.z);
                self.winding.insert(
                    sq.id,
                    Winding { round, remaining: p.windup_remaining, target: p.target_squad, aim, kit },
                );
            }
        }
        out
    }
}

/// The vehicle a launcher's shot struck.
fn struck_vehicle(world: &SimWorld, shot: &ShotEvent) -> Option<SquadId> {
    let off = |s: &Squad| Vec2::new(s.x - shot.to.0, s.z - shot.to.1).length();
    world
        .squads
        .values()
        .filter(|s| shot.hit && s.role.is_vehicle() && s.models > 0 && s.team != shot.team && off(s) < 3.0)
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .map(|s| s.id)
}

/// The spot on a hull standing at `hull` that a round from `from` strikes.
fn plate(hull: Vec3, from: Vec3) -> Vec3 {
    let back = Vec3::new(from.x - hull.x, 0.0, from.z - hull.z);
    let reach = HULL_REACH_M.min(back.length() * 0.5);
    hull + back.normalize_or_zero() * reach + Vec3::Y * HULL_HIT_UP_M
}

fn squad_ground(world: &SimWorld, id: SquadId) -> Option<Vec3> {
    let s = world.squads.get(&id).filter(|s| s.models > 0)?;
    Some(Vec3::new(s.x, world.surface_at(s.x, s.z), s.z))
}

/// Sends off a round for every snare let fly and every launcher fired this tick.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_at_rounds(
    mut commands: Commands,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut vfx: ResMut<CombatVfxState>,
    drawn: Option<Res<DrawnSoldierSpots>>,
    house_mesh: Option<Res<props::PropMeshBounds>>,
    (ordnance, fx): (Option<Res<OrdnanceArt>>, Option<Res<ExplosionFxAssets>>),
    mut lights: Option<ResMut<MuzzleLightPool>>,
    mut watch: Local<SnareWatch>,
    mut shots_tick: Local<Option<u64>>,
) {
    let world = &sim.world;
    let mut rounds: Vec<AtRoundInFlight> = Vec::new();
    let mut send = |round: AtRound, team: u8, from: Vec3, to: Vec3, target: Option<SquadId>, miss: bool, rocks: bool| {
        let secs = round.flight_secs(from.distance(to));
        rounds.push(AtRoundInFlight {
            round,
            team,
            from,
            to,
            target,
            miss,
            rocks,
            age: 0.0,
            secs,
            last: from,
            carry_m: 0.0,
        });
    };
    for snare in watch.launched(world) {
        let Some(sq) = world.squads.get(&snare.squad) else { continue };
        let slot = anim::windup_thrower_slot(sq).unwrap_or(0);
        let feet = drawn
            .as_deref()
            .and_then(|d| d.0.get(&(sq.id, slot)))
            .map(|(p, _)| *p)
            .unwrap_or_else(|| Vec3::new(sq.x, world.surface_at(sq.x, sq.z), sq.z));
        let hull = snare.target.and_then(|t| squad_ground(world, t));
        let (ax, az) = snare.aim;
        let at = hull.unwrap_or_else(|| Vec3::new(ax, world.surface_at(ax, az), az));
        let facing = Quat::from_rotation_y((at.x - feet.x).atan2(at.z - feet.z));
        let from = feet + facing * snare.round.leaves_from();
        send(snare.round, sq.team, from, plate(at, from), snare.target, false, true);
    }
    if shots_tick.replace(world.tick) != Some(world.tick) {
        for (i, shot) in world.last_shots.iter().enumerate() {
            let Some(round) = launcher_round(shot) else { continue };
            let who = world.last_shot_shooters.iter().find(|w| w.shot_index == i);
            let from = garrison_shot_muzzle(world, shot, house_mesh.as_deref())
                .or_else(|| who.map(|who| soldier_shot_muzzle(drawn.as_deref(), world, shot, who)))
                .unwrap_or_else(|| {
                    let (x, z) = shot.from;
                    Vec3::new(x, world.surface_at(x, z) + SOLDIER_MUZZLE_UP_M, z)
                });
            let target = struck_vehicle(world, shot);
            let to = match target.and_then(|t| squad_ground(world, t)) {
                Some(hull) => plate(hull, from),
                None => {
                    // Wide of the mark: it goes by and hits the ground behind.
                    let past = Vec2::new(shot.to.0 - from.x, shot.to.1 - from.z).normalize_or_zero();
                    let wide = if shot.hit { 0.0 } else { 1.0 };
                    let side = past.perp() * (vfx.next_f32() - 0.5) * 5.0;
                    let at = Vec2::new(shot.to.0, shot.to.1) + (past * 3.0 + side) * wide;
                    Vec3::new(at.x, world.surface_at(at.x, at.y) + 0.1, at.y)
                }
            };
            send(round, shot.team, from, to, target, target.is_none(), false);
        }
    }
    let viewer = pov_team(sim.fog_pov);
    for r in rounds {
        let dir = r.heading(0.0);
        let seen = projectile_seen(world, viewer, r.team, r.from.x, r.from.z);
        if seen {
            let ground = world.surface_at(r.from.x, r.from.z);
            launch_fx(&mut commands, &shared, &mut vfx, lights.as_deref_mut(), r.round, (r.from, dir), ground);
        }
        spawn_round(&mut commands, &shared, (ordnance.as_deref(), fx.as_deref()), r, dir, seen);
    }
}

/// The body of a round, nose first, with the fire of its motor behind it.
fn spawn_round(
    commands: &mut Commands,
    shared: &SharedAssets,
    (ordnance, fx): (Option<&OrdnanceArt>, Option<&ExplosionFxAssets>),
    r: AtRoundInFlight,
    dir: Vec3,
    seen: bool,
) {
    let (mesh, mat, len) = match ordnance.and_then(|o| o.part(r.round.body())) {
        Some(p) => (p.mesh.clone(), p.material.clone(), p.len_m),
        None => (
            shared.munition_mortar_mesh.clone(),
            shared.mat_munition_steel.clone(),
            munition_meshes::DRAWN_MORTAR_SHELL_LEN_M,
        ),
    };
    let round = r.round;
    let mut tf = Transform::from_translation(r.from).with_scale(Vec3::splat(BODY_SCALE));
    tf.look_to(dir, if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y });
    let vis = if seen { Visibility::Inherited } else { Visibility::Hidden };
    let root = commands.spawn((tf, vis, r, MapScopedEntity)).id();
    let body = commands.spawn((Mesh3d(mesh), MeshMaterial3d(mat), bevy::light::NotShadowCaster)).id();
    commands.entity(root).add_child(body);
    // The white-hot spot at its tail that the eye follows; a thrown grenade has none.
    let glow = match round {
        AtRound::HandGrenade => 0.0,
        AtRound::RifleGrenade | AtRound::Piat => 0.10,
        _ => 0.20,
    };
    if glow > 0.0 {
        let spot = commands
            .spawn((
                Mesh3d(shared.vfx_sphere_mesh.clone()),
                MeshMaterial3d(shared.mat_muzzle_flash.clone()),
                Transform::from_xyz(0.0, 0.0, len * 0.5 + glow * 0.6).with_scale(Vec3::new(glow, glow, glow * 2.6)),
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        commands.entity(root).add_child(spot);
    }
    if let Some(fx) = fx {
        if round.rocket() {
            let tail = Vec3::Z * (len * 0.5 + 0.15);
            battle_fx::attach_rocket_flame(commands, fx, root, tail, Vec3::splat(BODY_SCALE), 1.1);
            // The smoke it leaves is its own ([`lay_trail`]).
            commands.entity(root).remove::<battle_fx::RocketTrailEmitter>();
        } else {
            let streak = if round == AtRound::HandGrenade { Vec2::new(0.08, 0.8) } else { Vec2::new(0.14, 1.7) };
            battle_fx::attach_round_glow(commands, fx, root, streak / BODY_SCALE);
        }
    }
}

/// Flash, smoke and dust where a round leaves its man; behind an open tube, its back blast.
fn launch_fx(
    commands: &mut Commands,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    lights: Option<&mut MuzzleLightPool>,
    round: AtRound,
    (muzzle, dir): (Vec3, Vec3),
    ground: f32,
) {
    if round == AtRound::HandGrenade {
        return;
    }
    let size = if round.recoilless() { 1.3 } else { 0.7 };
    commands.spawn((muzzle_flash_bundle(shared, muzzle, dir, size, vfx.next_f32()), AtFx::Muzzle, MapScopedEntity));
    for k in 0..3 {
        let spec = PuffSpec::new(SmokeTone::WarmGray, 0.9 + 0.4 * vfx.next_f32(), 0.3, 1.3 * size)
            .vel(dir * (3.5 - k as f32) + Vec3::Y * 0.4)
            .drag(2.2)
            .buoyancy(0.2)
            .opacity(0.5)
            .fade_in(0.05);
        let puff = spawn_volumetric_puff(commands, shared, muzzle + dir * 0.25 * k as f32, spec, vfx.next_f32());
        commands.entity(puff).insert(AtFx::Muzzle);
    }
    if let Some(pool) = lights {
        pool.flash(muzzle, 300_000.0 * size, 11.0, 0.12);
    }
    if !round.recoilless() {
        return;
    }
    // Out of the back: a tongue of fire, sparks, and a cloud that rolls away and stirs the dust.
    let back = -dir;
    let tail = muzzle + back * if round == AtRound::Panzerfaust { 1.15 } else { 1.6 };
    commands.spawn((muzzle_flash_bundle(shared, tail, back, 2.1, vfx.next_f32()), AtFx::Backblast, MapScopedEntity));
    for _ in 0..7 {
        let off = Vec3::new(vfx.next_f32() - 0.5, vfx.next_f32() - 0.4, vfx.next_f32() - 0.5) * 5.0;
        let vel = back * (9.0 + 8.0 * vfx.next_f32()) + off;
        commands.spawn((
            streak_particle_bundle(
                &shared.spark_streak_mesh,
                &shared.mat_impact_spark,
                tail,
                vel,
                (0.7, 0.1),
                0.22 + 0.15 * vfx.next_f32(),
                6.0,
            ),
            AtFx::Backblast,
            MapScopedEntity,
        ));
    }
    for k in 0..6 {
        let out = 7.5 - k as f32 * 0.9;
        let off = Vec3::new(vfx.next_f32() - 0.5, 0.25 * vfx.next_f32(), vfx.next_f32() - 0.5) * 1.6;
        let spec = PuffSpec::new(SmokeTone::WarmGray, 1.5 + 0.8 * vfx.next_f32(), 0.45, 2.3 + 0.8 * vfx.next_f32())
            .vel(back * out + off)
            .drag(2.4)
            .buoyancy(0.22)
            .opacity(0.8)
            .fade_in(0.04);
        let puff = spawn_volumetric_puff(commands, shared, tail + back * 0.3 * k as f32, spec, vfx.next_f32());
        commands.entity(puff).insert(AtFx::Backblast);
    }
    let behind = tail + back * 1.4;
    spawn_ground_dust(commands, shared, vfx, Vec3::new(behind.x, ground, behind.z), 0.6);
}

/// Flies every round, lays its trail, and sets it off where it strikes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn fly_at_rounds(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut vfx: ResMut<CombatVfxState>,
    fx: Option<Res<ExplosionFxAssets>>,
    mut lights: Option<ResMut<MuzzleLightPool>>,
    mut rounds: Query<(Entity, &mut AtRoundInFlight, &mut Transform, &mut Visibility)>,
    mut hulls: Query<(&mut SquadVisual, &Transform), Without<AtRoundInFlight>>,
) {
    let world = &sim.world;
    let viewer = pov_team(sim.fog_pov);
    let dt = time.frame_secs(0.1);
    for (ent, mut r, mut tf, mut vis) in &mut rounds {
        // It goes for the hull as it is drawn. One knocked out meanwhile is hit where it stood.
        if let Some(id) = r.target.filter(|id| world.squads.get(id).is_some_and(|s| s.models > 0)) {
            let shown = hulls.iter().find(|(h, _)| h.squad_id == id).map(|(_, tf)| tf.translation);
            if let Some(hull) = shown.or_else(|| squad_ground(world, id)) {
                r.to = plate(hull, r.from);
            }
        }
        r.age += dt;
        let u = r.age / r.secs;
        let (at, dir) = (r.at(u), r.heading(u));
        let seen = projectile_seen(world, viewer, r.team, at.x, at.z);
        if seen {
            let (from, mut carry) = (r.last, r.carry_m);
            for p in ordnance_flight::trail_points(from, at, SMOKE_GAP_M, &mut carry, TRAIL_POINTS_PER_FRAME) {
                lay_trail(&mut commands, &shared, &mut vfx, r.round, p, dir);
            }
            r.carry_m = carry;
        }
        r.last = at;
        if u < 1.0 {
            tf.translation = at;
            tf.look_to(dir, if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y });
            if r.round == AtRound::HandGrenade {
                // It turns over in the air.
                tf.rotate_local_x(-r.age * 11.0);
            }
            vis.set_if_neq(if seen { Visibility::Inherited } else { Visibility::Hidden });
            continue;
        }
        commands.entity(ent).despawn();
        let flat = Vec2::new(r.to.x - r.from.x, r.to.z - r.from.z).normalize_or_zero();
        if let Some(id) = r.target.filter(|_| r.rocks) {
            for (mut hull, _) in hulls.iter_mut().filter(|(h, _)| h.squad_id == id) {
                if let Some(sq) = world.squads.get(&id) {
                    hull.rock.kick(sq.facing_yaw, flat, tank_recoil::snare_kick(sq));
                }
            }
        }
        if seen {
            let ground = Vec3::new(r.to.x, world.surface_at(r.to.x, r.to.z), r.to.z);
            impact_fx(&mut commands, &shared, &mut vfx, fx.as_deref(), &r, flat, ground);
            if let Some(pool) = lights.as_deref_mut() {
                pool.flash(r.to, 900_000.0, 16.0, 0.16);
            }
        }
    }
}

/// One wisp of the smoke a round leaves at `at`: where, how it moves and grows. No two are
/// alike: thin ones that are gone at once and fat ones that hang, pushed a little off the
/// line, drawn long or squat and turning either way.
fn trail_wisp(round: AtRound, at: Vec3, dir: Vec3, mut r: impl FnMut() -> f32) -> (Vec3, PuffSpec) {
    let (life, grown, opacity) = match round {
        AtRound::Panzerfaust | AtRound::Panzerschreck | AtRound::Bazooka => (1.5, 1.35, 0.40),
        AtRound::Piat | AtRound::RifleGrenade => (0.9, 0.70, 0.27),
        AtRound::HandGrenade => (0.5, 0.36, 0.17),
    };
    let side = dir.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = side.cross(dir);
    let turn = r() * std::f32::consts::TAU;
    let off = side * turn.cos() + up * turn.sin();
    // Squared: most are small, some are big.
    let fat = 0.55 + 1.0 * r().powi(2);
    let size = grown * fat;
    let spec = PuffSpec::new(SmokeTone::CoolGray, life * (0.55 + 0.45 * fat) * (0.8 + 0.4 * r()), size * 0.34, size)
        .vel(-dir * (0.4 + 0.9 * r()) + off * (0.15 + 0.45 * r()) + Vec3::Y * 0.15)
        .drag(1.5)
        .buoyancy(0.08 + 0.16 * r())
        .opacity(opacity * (0.65 + 0.6 * r()))
        .fade_in(0.10)
        .turbulence(0.25 + 0.35 * r())
        .spin((r() - 0.5) * 2.2)
        .stretch(0.65 + 0.75 * r());
    (at - dir * (0.35 + 0.3 * r()) + off * (grown * 0.13 * r()), spec)
}

/// A puff of the smoke a round leaves at `at`, and the sparks of its charge.
fn lay_trail(
    commands: &mut Commands,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    round: AtRound,
    at: Vec3,
    dir: Vec3,
) {
    let (from, spec) = trail_wisp(round, at, dir, || vfx.next_f32());
    let puff = spawn_volumetric_puff(commands, shared, from, spec, vfx.next_f32());
    commands.entity(puff).insert(AtFx::Trail);
    if round == AtRound::HandGrenade || vfx.next_f32() < 0.55 {
        return;
    }
    let off = Vec3::new(vfx.next_f32() - 0.5, vfx.next_f32() - 0.5, vfx.next_f32() - 0.5) * 3.0;
    commands.spawn((
        streak_particle_bundle(
            &shared.spark_streak_mesh,
            &shared.mat_impact_spark,
            at - dir * 0.3,
            -dir * 4.0 + off,
            (0.4, 0.05),
            0.16 + 0.12 * vfx.next_f32(),
            5.0,
        ),
        AtFx::Trail,
        MapScopedEntity,
    ));
}

/// A shaped charge going off: against a hull a flash, a gout of fire, sparks off the plate and
/// a dark cloud that hangs over it; in the ground a small burst of dirt.
fn impact_fx(
    commands: &mut Commands,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    fx: Option<&ExplosionFxAssets>,
    r: &AtRoundInFlight,
    flat: Vec2,
    ground: Vec3,
) {
    use poz2_sim::combat::ordnance_classes::OrdnanceClass;
    use units::ExplosionFxLayer as L;
    let at = r.to;
    let back = Vec3::new(-flat.x, 0.0, -flat.y);
    if let Some(fx) = fx {
        let mut recipe = battle_fx::explosion_fx_recipe(OrdnanceClass::MortarOrGrenade, 3.0, false);
        if !r.miss {
            // On steel there is no soil to throw up.
            recipe.layers.retain(|l| matches!(l.layer, L::Flash | L::Fireball | L::SmokeCloud | L::Sparks));
            recipe.debris = 0;
        }
        let base = if r.miss { ground } else { at - Vec3::Y * 0.7 };
        battle_fx::spawn_explosion_fx(commands, fx, shared, vfx, base, &recipe);
    }
    let mut ball = |mat: &Handle<StandardMaterial>, vel: Vec3, secs: f32, (start, end): (f32, f32)| {
        commands.spawn((
            Mesh3d(shared.vfx_sphere_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(start)),
            bevy::light::NotShadowCaster,
            bevy::light::NotShadowReceiver,
            CombatVfxParticle {
                vel,
                age: 0.0,
                max_age: secs,
                start_scale: start,
                end_scale: end,
                gravity: 0.0,
                spin: 1.5,
            },
            AtFx::Impact,
            MapScopedEntity,
        ));
    };
    // Bare spheres read as flat discs of paint, so they only stand in for the sprites.
    if fx.is_none() {
        ball(&shared.mat_muzzle_flash, Vec3::ZERO, 0.09, (1.5, 0.5));
    }
    for _ in 0..if fx.is_none() { 4 } else { 0 } {
        let off = Vec3::new(vfx.next_f32() - 0.5, 0.3 + vfx.next_f32(), vfx.next_f32() - 0.5) * 2.2;
        ball(&shared.mat_impact_fire, back * 1.4 + off, 0.24 + 0.16 * vfx.next_f32(), (0.75, 0.2));
    }
    // Hot metal thrown back off the plate, up and to the sides.
    for _ in 0..if r.miss { 6 } else { 16 } {
        let off = Vec3::new(vfx.next_f32() - 0.5, 0.15 + vfx.next_f32() * 0.8, vfx.next_f32() - 0.5) * 13.0;
        commands.spawn((
            streak_particle_bundle(
                &shared.spark_streak_mesh,
                &shared.mat_impact_spark,
                at,
                back * (3.0 + 5.0 * vfx.next_f32()) + off,
                (1.0, 0.12),
                0.35 + 0.35 * vfx.next_f32(),
                13.0,
            ),
            AtFx::Impact,
            MapScopedEntity,
        ));
    }
    for k in 0..5 {
        let off = Vec3::new(vfx.next_f32() - 0.5, 0.0, vfx.next_f32() - 0.5) * 1.6;
        let spec = PuffSpec::new(SmokeTone::DarkSoot, 1.9 + 1.1 * vfx.next_f32(), 0.6, 2.4 + 0.9 * vfx.next_f32())
            .vel(back * 0.8 + off + Vec3::Y * (1.1 + 0.35 * k as f32))
            .buoyancy(0.4)
            .drag(0.8)
            .opacity(0.8)
            .fade_in(0.08)
            .turbulence(0.5);
        let puff = spawn_volumetric_puff(commands, shared, at + Vec3::Y * 0.15 * k as f32, spec, vfx.next_f32());
        commands.entity(puff).insert(AtFx::Impact);
    }
    if r.miss {
        spawn_ground_dust(commands, shared, vfx, ground, 0.9);
    }
}

// ---- The Panzerfaust in his hands ------------------------------------------------------------

/// The bone retail's clip moves the Panzerfaust by, a child of the ribcage.
const FAUST_BONE: &str = "ax_panzerfaust_bone";
/// Along the tube (m), where its warhead begins; its open end is at -0.11, its tip at 1.01.
const WARHEAD_FROM_M: f32 = 0.76;

pub(crate) const PANZERFAUST_RGM: &str = "data/art/armies/german/weapons/panzerfaust_100/panzerfaust_100.rgm";

/// The Panzerfaust as its bone has it (`+X` toward the warhead), whole and without its warhead.
pub(crate) fn panzerfaust_meshes(rgm: &poz2_art::RgmModel) -> Option<[Mesh; 2]> {
    use bevy::mesh::{Indices, PrimitiveTopology};
    use bevy::asset::RenderAssetUsages;
    let mut bone = rgm.bones.iter().position(|b| b.name.eq_ignore_ascii_case(FAUST_BONE))?;
    let mut stands = Mat4::IDENTITY;
    loop {
        let b = &rgm.bones[bone];
        let q = Quat::from_array(b.local_rot).normalize();
        stands = Mat4::from_rotation_translation(q, Vec3::from_array(b.local_pos)) * stands;
        match usize::try_from(b.parent) {
            Ok(p) if p < rgm.bones.len() && p != bone => bone = p,
            _ => break,
        }
    }
    let into = stands.inverse();
    let (mut pos, mut nrm, mut uvs, mut idx) = (Vec::<Vec3>::new(), Vec::new(), Vec::new(), Vec::<u32>::new());
    for sub in &rgm.submeshes {
        let base = pos.len() as u32;
        let pivot = Vec3::from_array(sub.pivot);
        for (i, p) in sub.positions.iter().enumerate() {
            pos.push(into.transform_point3(Vec3::from_array(*p) + pivot));
            let n = sub.normals.get(i).map_or(Vec3::Y, |n| Vec3::from_array(*n));
            nrm.push(into.transform_vector3(n).normalize_or(Vec3::Y).to_array());
            uvs.push(sub.uvs.get(i).copied().unwrap_or_default());
        }
        idx.extend(sub.indices.iter().filter(|&&i| (i as usize) < sub.positions.len()).map(|i| i + base));
    }
    let spent: Vec<u32> = idx
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|t| t.iter().all(|&i| pos[i as usize].x < WARHEAD_FROM_M))
        .flatten()
        .copied()
        .collect();
    if spent.is_empty() || spent.len() == idx.len() {
        return None;
    }
    let build = |idx: Vec<u32>| {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos.iter().map(|p| p.to_array()).collect::<Vec<_>>());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
        mesh.insert_indices(Indices::U32(idx));
        let _ = mesh.generate_tangents();
        mesh
    };
    Some([build(idx), build(spent)])
}

/// The Panzerfaust a man is firing.
#[derive(Component, Debug)]
pub(crate) struct HeldFaust {
    man: Entity,
    spent: bool,
}

/// Puts a Panzerfaust in the hands of every man who fires one, for as long as his clip has it:
/// raised, held on the target, and thrown away empty. After his joints are posed.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_held_fausts(
    mut commands: Commands,
    lib: Option<Res<UnitRenderLibrary>>,
    bank: Option<Res<SoldierAnimBank>>,
    art: Option<Res<OrdnanceArt>>,
    mut held: Query<(Entity, &mut HeldFaust, &mut Transform, &mut Mesh3d, &mut Visibility), Without<SkeletonJoint>>,
    men: Query<
        (Entity, &SoldierSkeletonRoot, &Transform, &Visibility),
        (Without<HeldFaust>, Without<SkeletonJoint>),
    >,
    joints: Query<&Transform, With<SkeletonJoint>>,
) {
    let (Some(lib), Some(bank), Some(art)) = (lib, bank, art) else { return };
    let Some((meshes, mat)) = art.panzerfaust.as_ref() else { return };
    let clip = bank.resolve(SoldierClipId::PanzerfaustFire).filter(|(id, _)| *id == SoldierClipId::PanzerfaustFire);
    let Some(chan) = clip.and_then(|(_, c)| c.channels.get(FAUST_BONE)) else { return };
    let mut firing: HashMap<Entity, (Transform, bool, Visibility)> = HashMap::new();
    for (ent, root, stands, vis) in &men {
        if root.grenade_timer <= 0.0 || root.grenade_clip != SoldierClipId::PanzerfaustFire || root.dying {
            continue;
        }
        let Some(ribs) = lib.skeletons.get(&root.art_kind).and_then(|skel| {
            anim::joint_in_body(skel, &root.joint_entities, |j| joints.get(j).ok(), "metarig_ribcage")
        }) else {
            continue;
        };
        let u = anim::one_shot_u(root.grenade_timer, root.grenade_total);
        let (q, t) = chan.sample(u.min(0.999));
        let on_ribs = Transform::from_translation(t.map_or(Vec3::ZERO, Vec3::from_array))
            .with_rotation(Quat::from_array(q).normalize());
        firing.insert(ent, (*stands * ribs * on_ribs, u >= anim::PANZERFAUST_SHOT_U, *vis));
    }
    for (ent, mut faust, mut tf, mut mesh, mut vis) in &mut held {
        let Some((at, spent, seen)) = firing.remove(&faust.man) else {
            commands.entity(ent).despawn();
            continue;
        };
        *tf = at;
        vis.set_if_neq(seen);
        if faust.spent != spent {
            faust.spent = spent;
            mesh.0 = meshes[usize::from(spent)].clone();
        }
    }
    for (man, (at, spent, seen)) in firing {
        commands.spawn((
            Mesh3d(meshes[usize::from(spent)].clone()),
            MeshMaterial3d(mat.clone()),
            at,
            seen,
            HeldFaust { man, spent },
            MapScopedEntity,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battlefield_damage_tests::{ecs, field, wired};
    use poz2_sim::SimCommand;
    use poz2_sim::combat::weapon_stem::WeaponStem;

    const TANK_Z: f32 = 14.0;

    /// A squad `sbps` of army `a` facing an enemy tank fourteen metres off, both holding fire.
    fn duel(a: Faction, sbps: &str) -> (SimWorld, SquadId, SquadId) {
        let foe = if a == Faction::Soviet { Faction::Wehrmacht } else { Faction::Soviet };
        let mut w = wired(a, foe);
        let men = field(&mut w, 0, sbps, 0.0, 0.0, 0.0);
        let tank = w.spawn_squad(1, SquadRole::LightTank).expect("a tank");
        let t = w.squads.get_mut(&tank).unwrap();
        (t.x, t.z, t.facing_yaw) = (0.0, TANK_Z, 0.0);
        for id in [men, tank] {
            w.squads.get_mut(&id).unwrap().weapon.damage = 0.0;
        }
        (w, men, tank)
    }

    /// The client's own frames over the sim: `(seconds, what is drawn)` a frame.
    struct Film {
        ecs: World,
        draw: Schedule,
        clock: f32,
    }

    #[derive(Debug, Default, Clone, PartialEq)]
    struct Shown {
        rounds: Vec<(AtRound, Vec3, Visibility)>,
        muzzle: usize,
        backblast: usize,
        trail: usize,
        impact: usize,
    }

    impl Film {
        fn new(w: SimWorld, pov: FogPov) -> Self {
            let mut draw = Schedule::default();
            draw.add_systems((launch_at_rounds, fly_at_rounds).chain());
            let mut film = Self { ecs: ecs(w, pov), draw, clock: 0.0 };
            film.frame(false);
            film
        }

        fn sim(&mut self) -> Mut<'_, SimResource> {
            self.ecs.resource_mut::<SimResource>()
        }

        fn frame(&mut self, stepped: bool) -> Shown {
            if stepped {
                self.clock += 1.0 / 32.0;
                if self.clock >= poz2_sim::SIM_DT - 1.0e-4 {
                    self.clock = 0.0;
                    self.sim().world.step();
                }
            }
            self.ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / 32.0));
            self.draw.run(&mut self.ecs);
            let mut out = Shown::default();
            for (r, tf, vis) in self.ecs.query::<(&AtRoundInFlight, &Transform, &Visibility)>().iter(&self.ecs) {
                out.rounds.push((r.round, tf.translation, *vis));
            }
            for fx in self.ecs.query::<&AtFx>().iter(&self.ecs) {
                match fx {
                    AtFx::Muzzle => out.muzzle += 1,
                    AtFx::Backblast => out.backblast += 1,
                    AtFx::Trail => out.trail += 1,
                    AtFx::Impact => out.impact += 1,
                }
            }
            out
        }

        /// Frames until a round goes off, at most `secs`.
        fn until_impact(&mut self, secs: f32, stepped: bool) -> Vec<Shown> {
            let mut film = Vec::new();
            while film.len() < (secs * 32.0) as usize {
                film.push(self.frame(stepped));
                if film.last().unwrap().impact > 0 {
                    break;
                }
            }
            film
        }
    }

    /// Checks one round's whole way: off the man, to the hull, and off against it.
    fn assert_flown(film: &[Shown], round: AtRound) {
        let first = film.iter().position(|f| !f.rounds.is_empty()).expect("a round in the air");
        let flight: Vec<Vec3> = film[first..].iter().filter_map(|f| f.rounds.first()).map(|r| r.1).collect();
        assert!(film[first..].iter().flat_map(|f| &f.rounds).all(|r| r.0 == round && r.2 != Visibility::Hidden));
        assert!(flight.len() >= 6, "{round:?} can be followed: {} frames", flight.len());
        assert!(flight[0].z < 4.0 && flight[0].y > 0.8, "{round:?} leaves the man: {}", flight[0]);
        assert!(flight.windows(2).all(|w| w[1].z > w[0].z), "{round:?} flies at the tank");
        let last = *flight.last().unwrap();
        assert!((TANK_Z - last.z) < 5.0 && last.y > 0.6, "{round:?} reaches the hull: {last}");
        let hit = film.last().unwrap();
        assert!(hit.rounds.is_empty() && hit.impact >= 20, "{round:?} goes off: {hit:?}");
        assert!(film.iter().any(|f| f.trail >= 3), "{round:?} leaves a trail");
        let fired = &film[first];
        assert_eq!(fired.backblast > 0, round.recoilless(), "{round:?}: {fired:?}");
        assert_eq!(fired.muzzle > 0, round != AtRound::HandGrenade, "{round:?}: {fired:?}");
    }

    fn snare(a: Faction, sbps: &str, round: AtRound) {
        let (mut w, men, tank) = duel(a, sbps);
        w.players[0].unlocked_at_grenade = true;
        w.apply_commands(0, &[SimCommand::ThrowAtGrenade { squad_id: men, x: 0.0, z: TANK_Z }]);
        let wound = w.squads[&men].pending_snare.clone().expect("he winds up");
        assert_eq!(wound.target_squad, Some(tank));
        assert_eq!(snare_round(&w, &w.squads[&men]), Some(round));
        let mut film = Film::new(w, FogPov::Team0Blue);
        let shots = film.until_impact(6.0, true);
        let wait = shots.iter().position(|f| !f.rounds.is_empty()).expect("it flies") as f32 / 32.0;
        assert!((wait - wound.windup_total).abs() < 0.3, "after the wind-up of {}: {wait}", wound.windup_total);
        assert_flown(&shots, round);
        // One order, one round.
        assert!((0..64).all(|_| film.frame(true).rounds.is_empty()));
    }

    #[test]
    fn a_rocket_leaves_wisps_that_run_together_and_are_never_alike() {
        let mut vfx = CombatVfxState::default();
        let dir = Vec3::X;
        let wisps: Vec<(Vec3, PuffSpec)> =
            (0..200).map(|k| trail_wisp(AtRound::Bazooka, Vec3::X * (k as f32 * SMOKE_GAP_M), dir, || vfx.next_f32())).collect();
        let span = |of: &dyn Fn(&(Vec3, PuffSpec)) -> f32| {
            wisps.iter().map(of).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)))
        };
        let (small, big) = span(&|w| w.1.end_size);
        assert!(big > small * 2.0, "sizes from {small} to {big}");
        assert!(small > SMOKE_GAP_M, "the smallest of them reaches the next one");
        let (low, high) = span(&|w| w.0.y);
        assert!(high - low > 0.15 && high < 0.3 && low > -0.3, "off the line, but near it: {low} to {high}");
        let (left, right) = span(&|w| w.1.spin);
        assert!(left < -0.3 && right > 0.3, "they turn both ways");
        let (squat, long) = span(&|w| w.1.stretch);
        assert!(squat < 0.8 && long > 1.2);
        assert!(wisps.iter().all(|w| w.1.end_size > w.1.start_size * 2.0 && w.1.opacity < 0.55), "thin, and spreading");
    }

    #[test]
    fn a_panzerfaust_blasts_off_flies_and_bursts_on_the_hull() {
        snare(Faction::Wehrmacht, "grenadier_squad_mp", AtRound::Panzerfaust);
    }

    #[test]
    fn an_at_grenade_is_thrown_in_an_arc_and_bursts_on_the_hull() {
        snare(Faction::Soviet, "conscript_squad_mp", AtRound::HandGrenade);
    }

    fn shot(stem: &str, hit: bool) -> ShotEvent {
        ShotEvent {
            from: (0.0, 0.0),
            to: (0.0, TANK_Z),
            team: 0,
            is_cannon: false,
            hit,
            penetrated: hit,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: WeaponStem::new(stem),
            ..Default::default()
        }
    }

    #[test]
    fn launcher_shots_fly_as_rockets_and_not_as_bullets() {
        for (stem, round) in [
            ("m9_bazooka_mp", AtRound::Bazooka),
            ("panzerschreck_mp", AtRound::Panzerschreck),
            ("piat_mp", AtRound::Piat),
        ] {
            let (mut w, _, tank) = duel(Faction::UsForces, "riflemen_squad_mp");
            w.last_shots = vec![shot(stem, true)];
            w.tick += 1;
            let mut film = Film::new(w.clone(), FogPov::Team0Blue);
            let (first, seen) = (film.frame(false), film.until_impact(3.0, false));
            let shots: Vec<Shown> = std::iter::once(first).chain(seen).collect();
            // The first frame, on which it is fired, is `Film::new`'s own.
            assert_flown(&shots, round);
            assert_eq!(struck_vehicle(&w, &w.last_shots[0]), Some(tank));
            // The hull rocks when the round is there.
            let blow = tank_recoil::hull_blow(&w, &w.last_shots[0]).expect("a blow");
            assert!((blow.after - round.flight_secs(TANK_Z)).abs() < 0.05, "{}", blow.after);
            let mut bullets = ecs(w, FogPov::Team0Blue);
            bevy::ecs::system::RunSystemOnce::run_system_once(&mut bullets, sync_combat_vfx).unwrap();
            assert_eq!(bullets.query::<&TracerRound>().iter(&bullets).count(), 0, "{stem} fires no bullet");
        }
    }

    #[test]
    fn a_rocket_that_misses_goes_by_and_hits_the_ground() {
        let (mut w, ..) = duel(Faction::UsForces, "riflemen_squad_mp");
        w.last_shots = vec![shot("m9_bazooka_mp", false)];
        w.tick += 1;
        let mut film = Film::new(w, FogPov::Team0Blue);
        let r = film.ecs.query::<&AtRoundInFlight>().single(&film.ecs).unwrap().clone();
        assert!(r.miss && r.target.is_none());
        assert!(r.to.z > TANK_Z + 1.0 && r.to.y < 0.3, "{}", r.to);
        assert!(film.until_impact(3.0, false).last().unwrap().impact > 0);
    }

    /// A snare that is called off never flies, and one out of sight is not shown.
    #[test]
    fn a_snare_called_off_does_not_fly_and_the_fog_hides_one() {
        let wind = || {
            let (mut w, men, _) = duel(Faction::Wehrmacht, "grenadier_squad_mp");
            w.apply_commands(0, &[SimCommand::ThrowAtGrenade { squad_id: men, x: 0.0, z: TANK_Z }]);
            assert!(w.squads[&men].pending_snare.is_some());
            (w, men)
        };
        let (w, men) = wind();
        let mut film = Film::new(w, FogPov::Team0Blue);
        for _ in 0..16 {
            film.frame(true);
        }
        film.sim().world.apply_commands(0, &[SimCommand::Move { squad_id: men, x: -20.0, z: 0.0, facing: None }]);
        assert!((0..96).all(|_| film.frame(true) == Shown::default()), "he was ordered away");
        // No munitions left when it is ready: it stays in his hands.
        let (mut w, _) = wind();
        w.players[0].resources.munitions = 0.0;
        let mut film = Film::new(w, FogPov::Team0Blue);
        assert!((0..96).all(|_| film.frame(true).rounds.is_empty()), "he could not pay for it");
        // An enemy's, with nobody of ours near to see it.
        let (mut w, men) = wind();
        w.squads.retain(|id, _| *id == men);
        w.squads.get_mut(&men).unwrap().team = 1;
        w.tick += 8;
        w.step();
        assert!(!projectile_seen(&w, Some(0), 1, 0.0, 2.0), "nobody looks");
        let r = AtRoundInFlight {
            round: AtRound::Panzerfaust,
            team: 1,
            from: Vec3::Y,
            to: Vec3::new(0.0, 1.0, 5.0),
            target: None,
            miss: false,
            rocks: false,
            age: 0.0,
            secs: 1.0,
            last: Vec3::Y,
            carry_m: 0.0,
        };
        for (pov, shows) in [(FogPov::Team0Blue, false), (FogPov::Team1Red, true)] {
            let mut film = Film::new(w.clone(), pov);
            film.ecs.spawn((r.clone(), Transform::default(), Visibility::Inherited));
            let shown: Vec<Shown> = (0..12).map(|_| film.frame(false)).collect();
            assert!(shown.iter().all(|f| (f.rounds[0].2 != Visibility::Hidden) == shows), "{pov:?}");
            assert_eq!(shown.last().unwrap().trail > 0, shows, "{pov:?}");
        }
    }

    /// Every snare the sim can throw has its round, and no other weapon is taken for one.
    #[test]
    fn every_retail_snare_has_its_round() {
        for s in poz2_sim::stats::RETAIL_AT_SNARES {
            assert!(AtRound::of_weapon(s.weapon).is_some(), "{}", s.weapon);
        }
        for other in ["kar_98k_rifle_mp", "mg42_hmg_mp", "m1_garand_rifle_mp", "76mm_zis3_mp", ""] {
            assert_eq!(AtRound::of_weapon(other), None, "{other}");
        }
        assert_eq!(launcher_round(&ShotEvent { is_cannon: true, ..shot("panzerschreck_mp", true) }), None);
    }

    /// The whole order as the client draws it: a Grenadier raises a Panzerfaust, holds it on
    /// the tank until the round flies, and throws the empty tube away.
    #[test]
    fn live_a_grenadier_aims_his_panzerfaust_until_it_fires() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let (mut w, men, _) = duel(Faction::Wehrmacht, "grenadier_squad_mp");
        w.apply_commands(0, &[SimCommand::ThrowAtGrenade { squad_id: men, x: 0.0, z: TANK_Z }]);
        let mut stage = crate::soldier_film_tests::Stage::live(&vfs, w, men);
        let art = stage.world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut mats: Mut<Assets<StandardMaterial>>| {
                let mut images = Assets::<Image>::default();
                let _ = world;
                OrdnanceArt::load(&vfs, &mut meshes, &mut mats, &mut images)
            })
        });
        assert!(art.panzerfaust.is_some(), "the retail Panzerfaust");
        stage.world.insert_resource(art);
        stage.world.init_resource::<CombatVfxState>();
        stage.world.init_resource::<DrawnSoldierSpots>();
        stage.draw.add_systems(
            (launch_at_rounds, fly_at_rounds, sync_held_fausts).chain().after(animate_soldier_skeletons),
        );
        let (mut aimed, mut fired_at, mut spent) = (0, None, false);
        for k in 0..150 {
            stage.frame(1.0 / 30.0);
            let tube = stage.world.query::<(&HeldFaust, &Transform)>().iter(&stage.world).next();
            let tube = tube.map(|(f, t)| (f.spent, *t));
            let flying = stage.world.query::<&AtRoundInFlight>().iter(&stage.world).next().cloned();
            if let Some(r) = flying.filter(|_| fired_at.is_none()) {
                fired_at = Some(k);
                let (_, tube) = tube.expect("he holds it as he fires");
                let end = tube.transform_point(Vec3::X * 0.9);
                assert!(end.distance(r.from) < 0.5, "the round leaves the tube: {end} {}", r.from);
            }
            if let Some((empty, tube)) = tube {
                let along = tube.rotation * Vec3::X;
                if fired_at.is_none() && along.z > 0.85 && along.y.abs() < 0.35 {
                    aimed += 1;
                }
                spent |= empty;
            }
        }
        assert!(aimed >= 12, "he holds it on the tank before it fires: {aimed} frames");
        assert!(fired_at.is_some_and(|k| (40..65).contains(&k)), "{fired_at:?}");
        assert!(spent, "the tube is empty after");
        assert_eq!(stage.world.query::<&HeldFaust>().iter(&stage.world).count(), 0, "and gone at the end");
    }
}
