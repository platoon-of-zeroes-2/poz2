//! Every mortar bomb, howitzer shell and falling bomb as it is seen in flight: its
//! body, the smoke it leaves behind it, and the report of the tube that fired it.
//!
//! Before, every towed howitzer threw the mortar's finned bomb, no mortar or howitzer had
//! any muzzle flash or smoke, and a shell's smoke was laid by the clock, so a fast shell on
//! a slow frame left blots metres apart. Bodies now follow [`RoundPlan::body`], smoke is
//! laid by distance ([`trail_points`]), and each tube fires its report once, at the moment
//! its round leaves ([`RoundPlan::launch_after_secs`]).

use std::collections::HashSet;

use crate::battlefield_jump::BattleTime;
use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::mesh::{Indices, VertexAttributeValues};
use poz2_sim::{ActiveGrenade, GrenadePayload, KitImpact, SIM_DT, SimWorld, SquadRole};

use crate::battle_fx::{self, ExplosionFxAssets, ExplosionFxSprite};
use crate::ordnance_flight::{RoundBody, RoundPlan, trail_points};
use crate::munitions::Munition;
use crate::units::ExplosionFxLayer;
use crate::{
    AtRoundSlug, CombatVfxParticle, CombatVfxState, MapScopedEntity, MuzzleLightPool, PuffSpec, SharedAssets,
    SimPoseInterpolation,
    SimResource, SmokeTone, TracerRound, TANK_LOB_MUZZLE_HEIGHT_M, TANK_LOB_MUZZLE_REACH_M, flight_height, gun_shell_pose_at,
    gun_shells, munition_meshes, ordnance_models, pov_team, projectile_seen, spawn_ground_dust, spawn_volumetric_puff, tank_lob_shell_timing,
};

/// The kinds of flying round that wear a drawn shell and a smoke trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellTrailKind {
    /// A finned mortar bomb.
    Mortar,
    /// A 75 or 76 mm shell, from a field gun, a pack howitzer or a tank's howitzer.
    FieldGun,
    /// A shell or bomb from beyond the map.
    Offmap,
    /// A howitzer on the map.
    Howitzer,
}

/// The trail of a planned round; `None` for a rocket (its exhaust draws one).
pub(crate) fn trail_kind_of(plan: &RoundPlan) -> Option<ShellTrailKind> {
    match plan.body {
        RoundBody::Rocket => None,
        _ if plan.flight.offmap => Some(ShellTrailKind::Offmap),
        RoundBody::MortarBomb => Some(ShellTrailKind::Mortar),
        RoundBody::LightShell => Some(ShellTrailKind::FieldGun),
        RoundBody::HeavyShell | RoundBody::SuperHeavyShell | RoundBody::Bomb => Some(ShellTrailKind::Howitzer),
    }
}

/// The trail kind of `g`, or `None` for rockets, grenades, satchels and Molotovs.
pub(crate) fn shell_trail_kind(g: &ActiveGrenade) -> Option<ShellTrailKind> {
    RoundPlan::of(g).as_ref().and_then(trail_kind_of)
}

/// The smoke a round leaves along its path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TrailSmoke {
    pub gap_m: f32,
    pub life_secs: f32,
    pub start_m: f32,
    pub end_m: f32,
    pub opacity: f32,
}

/// Most smoke puffs one round leaves in a frame.
const TRAIL_PUFFS_PER_FRAME: usize = 8;

/// A mortar bomb has no motor: it stirs a pale wisp of air here and there, and a thread of smoke
/// made a small rocket of it. A howitzer shell leaves a ribbon, a super-heavy a rope. A
/// 75 mm shell is a small, quick, clean round and leaves next to nothing (issue #81).
pub(crate) fn trail_smoke(plan: &RoundPlan) -> TrailSmoke {
    let s = |gap_m, life_secs, start_m, end_m, opacity| TrailSmoke { gap_m, life_secs, start_m, end_m, opacity };
    let mut t = match plan.body {
        RoundBody::HeavyShell if plan.from_gun => s(1.6, 0.8, 0.1, 0.5, 0.26),
        RoundBody::MortarBomb => s(1.8, 0.7, 0.08, 0.30, 0.18),
        RoundBody::LightShell => s(2.4, 0.5, 0.06, 0.26, 0.2),
        RoundBody::HeavyShell | RoundBody::Rocket => s(1.5, 1.2, 0.24, 1.15, 0.42),
        RoundBody::SuperHeavyShell => s(1.9, 1.7, 0.42, 2.1, 0.5),
        RoundBody::Bomb => s(2.6, 0.7, 0.16, 0.6, 0.2),
    };
    if plan.flight.offmap {
        // Three times as fast as a round lobbed across the map.
        t.gap_m *= 1.5;
    }
    t
}

/// Length (m) of the thin retail shell-trail streak behind a round.
fn streak_len_m(plan: &RoundPlan) -> f32 {
    let len = match plan.body {
        RoundBody::HeavyShell if plan.from_gun => GUN_SHELL_WISP_M,
        RoundBody::MortarBomb => 0.75,
        RoundBody::LightShell => 1.3,
        RoundBody::HeavyShell | RoundBody::Rocket => 4.5,
        RoundBody::SuperHeavyShell => 6.0,
        RoundBody::Bomb => 1.4,
    };
    if plan.flight.offmap { len * 1.4 } else { len }
}

/// Size of the glowing base behind a round; a bomb and a finned mortar bomb barely glow, and
/// a light shell shows only the spot of its tracer.
fn base_glow(plan: &RoundPlan) -> Option<Vec3> {
    match plan.body {
        RoundBody::HeavyShell if plan.from_gun => Some(GUN_SHELL_TRACER),
        RoundBody::MortarBomb => Some(Vec3::new(0.05, 0.05, 0.34)),
        RoundBody::LightShell => Some(Vec3::new(0.03, 0.03, 0.2)),
        RoundBody::HeavyShell | RoundBody::Rocket => Some(Vec3::new(0.06, 0.06, 1.0)),
        RoundBody::SuperHeavyShell => Some(Vec3::new(0.09, 0.09, 1.3)),
        RoundBody::Bomb => None,
    }
}

/// Width and length (m) of the glowing streak that marks a lobbed round's arc from the
/// tactical camera; a mortar's and an aircraft's bomb fly dark, a rocket has its flame, and a light
/// shell only its tracer: the streak read as a fireball crossing the map (issue #81).
fn arc_glow_m(plan: &RoundPlan) -> Option<Vec2> {
    match plan.body {
        // #132: with the streak and a metre of fire at its base it read as a rocket.
        RoundBody::HeavyShell if plan.from_gun => None,
        RoundBody::HeavyShell => Some(Vec2::new(0.24, 3.2)),
        RoundBody::SuperHeavyShell => Some(Vec2::new(0.36, 4.6)),
        RoundBody::MortarBomb | RoundBody::LightShell | RoundBody::Bomb | RoundBody::Rocket => None,
    }
}

/// Mesh, material and length (m, before [`RoundPlan::body_scale`]) of a round's body.
fn round_mesh(
    shared: &SharedAssets,
    ordnance: Option<&ordnance_models::OrdnanceArt>,
    plan: &RoundPlan,
) -> (Handle<Mesh>, Handle<StandardMaterial>, f32) {
    let steel = || shared.mat_munition_steel.clone();
    match plan.body {
        RoundBody::MortarBomb => (
            shared.munition_mortar_mesh.clone(),
            ordnance.and_then(|o| o.mortar_shell_material.clone()).unwrap_or_else(steel),
            munition_meshes::DRAWN_MORTAR_SHELL_LEN_M,
        ),
        RoundBody::LightShell => (
            shared.munition_gun_shell_mesh.clone(),
            ordnance.and_then(|o| o.gun_shell_material.clone()).unwrap_or_else(steel),
            munition_meshes::DRAWN_GUN_SHELL_LEN_M,
        ),
        RoundBody::HeavyShell if plan.from_gun => (
            shared.munition_blunt_shell_mesh.clone(),
            shared.mat_artillery_shell.clone(),
            munition_meshes::DRAWN_HEAVY_SHELL_LEN_M,
        ),
        RoundBody::HeavyShell | RoundBody::SuperHeavyShell | RoundBody::Rocket => (
            shared.munition_heavy_shell_mesh.clone(),
            shared.mat_artillery_shell.clone(),
            munition_meshes::DRAWN_HEAVY_SHELL_LEN_M,
        ),
        RoundBody::Bomb => (shared.munition_bomb_mesh.clone(), shared.mat_artillery_shell.clone(), DRAWN_BOMB_LEN_M),
    }
}

/// Where a flying round was last frame, for the smoke it leaves.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TrailState {
    pub last_pos: Option<Vec3>,
    /// Metres flown since the last smoke puff.
    pub carry_m: f32,
}

/// A round in flight: a shell body with its glowing base and thin trail (children).
#[derive(Component, Debug)]
pub(crate) struct ShellTrailVisual {
    pub grenade_id: u32,
    pub plan: RoundPlan,
    pub trail: TrailState,
}

/// The retail meshes and sprites a round is dressed in, when they are loaded.
pub(crate) type RoundArt<'a> = (Option<&'a ordnance_models::OrdnanceArt>, Option<&'a ExplosionFxAssets>);

/// Spawn a round's body, nose on `-Z` along `dir`: the smooth heavy shell with its brass fuze
/// and copper band, the retail finned bomb and 76 mm round, or the finned aircraft bomb, with
/// its glowing base and thin retail trail.
fn spawn_round_body(
    commands: &mut Commands,
    shared: &SharedAssets,
    (ordnance, fx): RoundArt<'_>,
    plan: &RoundPlan,
    pos: Vec3,
    dir: Vec3,
    visible: bool,
) -> Entity {
    let scale = plan.body_scale();
    let mut tf = Transform::from_translation(pos).with_scale(Vec3::splat(scale));
    point_nose(&mut tf, dir);
    let root = commands.spawn((tf, if visible { Visibility::Inherited } else { Visibility::Hidden })).id();
    let (mesh, mat, len) = round_mesh(shared, ordnance, plan);
    let head =
        commands.spawn((Mesh3d(mesh), MeshMaterial3d(mat), Transform::IDENTITY, bevy::light::NotShadowCaster)).id();
    commands.entity(root).add_child(head);
    if let Some(size) = base_glow(plan) {
        spawn_base_glow(commands, shared, root, size, len);
    }
    if let Some(fx) = fx {
        battle_fx::attach_shell_trail(commands, fx, root, streak_len_m(plan) / scale);
        if let Some(size) = arc_glow_m(plan) {
            battle_fx::attach_round_glow(commands, fx, root, size / scale);
        }
    }
    root
}

/// The hot base of a round `len` m long, a child of its body.
fn spawn_base_glow(commands: &mut Commands, shared: &SharedAssets, root: Entity, size: Vec3, len: f32) {
    let glow = commands
        .spawn((
            Mesh3d(shared.vfx_sphere_mesh.clone()),
            MeshMaterial3d(shared.mat_round_glow.clone()),
            // `vfx_sphere_mesh` is a metre across: half of it hides in the base.
            Transform::from_xyz(0.0, 0.0, len * 0.5 + size.z * 0.25).with_scale(size),
            bevy::light::NotShadowCaster,
            bevy::light::NotShadowReceiver,
        ))
        .id();
    commands.entity(root).add_child(glow);
}

fn point_nose(tf: &mut Transform, dir: Vec3) {
    tf.look_to(dir, if dir.y.abs() > 0.999 { Vec3::Z } else { Vec3::Y });
}

/// Put a round's body at `pos` this frame, nose along `dir`, and lay its smoke behind it.
#[allow(clippy::too_many_arguments)]
fn fly_body(
    commands: &mut Commands,
    shared: &SharedAssets,
    plan: &RoundPlan,
    trail: &mut TrailState,
    (pos, dir): (Vec3, Vec3),
    visible: bool,
    (now, seed): (f32, f32),
    tf: &mut Transform,
    vis: &mut Mut<Visibility>,
) {
    vis.set_if_neq(if visible { Visibility::Inherited } else { Visibility::Hidden });
    if !visible {
        // Unseen: its smoke starts afresh where it next comes into view.
        *trail = TrailState::default();
        return;
    }
    tf.translation = pos;
    point_nose(tf, dir);
    if !matches!(plan.body, RoundBody::MortarBomb | RoundBody::Bomb) {
        // A rifled shell spins about its flight; fins hold a bomb still.
        tf.rotate_local_z(now * 17.0 + seed);
    }
    // A replay seek is no flight path.
    let Some(from) = trail.last_pos.replace(pos).filter(|p| p.distance(pos) < 25.0) else {
        return;
    };
    let smoke = trail_smoke(plan);
    for (k, at) in trail_points(from, pos, smoke.gap_m, &mut trail.carry_m, TRAIL_PUFFS_PER_FRAME).into_iter().enumerate() {
        let spec = PuffSpec::new(SmokeTone::CoolGray, smoke.life_secs, smoke.start_m, smoke.end_m)
            .vel(-dir * 0.5 + Vec3::Y * 0.12)
            .buoyancy(0.16)
            .drag(1.6)
            .opacity(smoke.opacity)
            .fade_in(0.05)
            .turbulence(0.3);
        spawn_volumetric_puff(commands, shared, at - dir * 0.45, spec, seed * 0.37 + now + k as f32 * 0.21);
    }
}

/// Where a round is with `fuse_left` on its fuse, and whether it is to be seen there: in the
/// air, or lying on the ground with a delayed fuse running.
pub(crate) fn round_world_pos(world: &SimWorld, g: &ActiveGrenade, plan: &RoundPlan, fuse_left: f32) -> (Vec3, bool) {
    let (pose, prog) = match world.shell_arc(g.id) {
        Some(arc) => gun_shell_pose_at(g.fuse_total - fuse_left, arc),
        None => plan.pose(fuse_left),
    };
    let ground = if plan.flight.offmap { (g.target_x, g.target_z) } else { (g.start_x, g.start_z) };
    let y = flight_height(world, ground, (g.target_x, g.target_z), prog, &pose);
    (Vec3::new(pose.x, y, pose.z), pose.visible)
}

/// Unit tangent of a flight path `at(fuse left)`: the step it takes over the next 20 ms, or
/// the last 20 ms on the final frame.
pub(crate) fn path_dir(at: impl Fn(f32) -> Vec3, fuse_left: f32, fuse_total: f32) -> Option<Vec3> {
    let at = |f: f32| at(f.clamp(1.0e-3, fuse_total.max(1.0e-3)));
    let here = at(fuse_left);
    let ahead = at(fuse_left - 0.02) - here;
    let d = if ahead.length_squared() > 1.0e-8 { ahead } else { here - at(fuse_left + 0.02) };
    (d.length_squared() > 1.0e-8).then(|| d.normalize())
}

/// Flies every mortar bomb, shell and falling bomb nose first along its path, and leaves its
/// smoke behind it.
pub(crate) fn sync_shell_trails(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut trails: Query<(Entity, &mut ShellTrailVisual, &mut Transform, &mut Visibility, Option<&Children>)>,
    m55fx: Option<Res<ExplosionFxAssets>>,
    (interp, ordnance): (Option<Res<SimPoseInterpolation>>, Option<Res<ordnance_models::OrdnanceArt>>),
) {
    let world = &sim.world;
    if world.grenades.is_empty() && trails.is_empty() {
        return;
    }
    // M75 (BUG-415): shells fly where they are this frame, not where the last tick left them.
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);
    let viewer = pov_team(sim.fog_pov);
    let now = time.elapsed_secs();
    let mut seen = HashSet::new();
    for (ent, mut trail, mut tf, mut vis, parts) in &mut trails {
        let Some(g) = world.grenades.iter().find(|g| g.id == trail.grenade_id) else {
            commands.entity(ent).despawn();
            continue;
        };
        seen.insert(g.id);
        let plan = trail.plan;
        let fuse_left = ordnance_models::lead_fuse(g, lead);
        if fuse_left < plan.flight.buried_secs {
            // Down, with a delayed fuse still running: the steel stays (the first of its parts),
            // its glow and its streak were the flight's.
            for part in parts.iter().flat_map(|c| c.iter().skip(1)) {
                commands.entity(part).despawn();
            }
        }
        let (at, visible) = round_in_view(world, viewer, g, &plan, fuse_left);
        fly_body(&mut commands, &shared, &plan, &mut trail.trail, at, visible, (now, g.id as f32), &mut tf, &mut vis);
    }
    for g in &world.grenades {
        // BUG-096: a directional strike's rounds are drawn as its guns, rockets or bombs.
        if seen.contains(&g.id) || battle_fx::is_air_strike_round(world, g) {
            continue;
        }
        let Some(plan) = RoundPlan::in_world(world, g).filter(|p| p.body != RoundBody::Rocket) else {
            continue;
        };
        let ((pos, dir), visible) = round_in_view(world, viewer, g, &plan, ordnance_models::lead_fuse(g, lead));
        let art = (ordnance.as_deref(), m55fx.as_deref());
        let root = spawn_round_body(&mut commands, &shared, art, &plan, pos, dir, visible);
        commands.entity(root).insert((
            ShellTrailVisual {
                grenade_id: g.id,
                plan,
                trail: TrailState { last_pos: visible.then_some(pos), carry_m: 0.0 },
            },
            MapScopedEntity,
        ));
    }
}

/// `((position, unit tangent), in the viewer's sight)` of a round with `fuse_left` to go.
/// BUG-100: a shell over fogged ground is not drawn.
fn round_in_view(
    world: &SimWorld,
    viewer: Option<u8>,
    g: &ActiveGrenade,
    plan: &RoundPlan,
    fuse_left: f32,
) -> ((Vec3, Vec3), bool) {
    let (pos, shown) = round_world_pos(world, g, plan, fuse_left);
    // A round lying on the ground keeps the heading it came down on.
    let flying = fuse_left.max(plan.flight.buried_secs);
    let dir = path_dir(|f| round_world_pos(world, g, plan, f).0, flying, g.fuse_total).unwrap_or(Vec3::NEG_Y);
    ((pos, dir), shown && round_seen(world, viewer, g, plan, pos, fuse_left))
}

/// Share of a fogged tube's arc that stays out of the viewer's sight.
const FOGGED_CLIMB: f32 = 0.35;

/// Whether the viewer sees a lobbed round at `pos`. PT-30: one coming down on ground they can
/// see is in the sky over it, fog or no fog: it is seen from near the top of its arc on, not
/// only over the last metres of clear ground, where it seemed to pop up over its target. The
/// climb out of a tube in the fog stays hidden, so it gives no gun away (BUG-100).
fn round_seen(
    world: &SimWorld,
    viewer: Option<u8>,
    g: &ActiveGrenade,
    plan: &RoundPlan,
    pos: Vec3,
    fuse_left: f32,
) -> bool {
    projectile_seen(world, viewer, g.owner_team, pos.x, pos.z)
        || (plan.pose(fuse_left).1 >= FOGGED_CLIMB
            && projectile_seen(world, viewer, g.owner_team, g.target_x, g.target_z))
}

// ---------------------------------------------------------------------------------------
// Smoke and illumination shells
// ---------------------------------------------------------------------------------------

/// A smoke or illumination shell of a squad's barrage. The sim keeps only where and when it
/// lands (`KitImpact`), so it flies as a stand-in round of the tube that fired it: the same
/// body, arc, trail and report as that tube's high explosive. It used to be a hand grenade
/// that stepped eight times a second and hid for most of its flight.
#[derive(Debug, Clone)]
pub(crate) struct KitShell {
    pub entity: Entity,
    round: ActiveGrenade,
    plan: RoundPlan,
    trail: TrailState,
}

/// The id of a stand-in round: no round of the sim has it, so none of its arcs apply.
pub(crate) const STAND_IN_ROUND: u32 = u32::MAX;
/// Height (m) of a Sherman's turret roof.
const SMOKE_MORTAR_HEIGHT_M: f32 = 2.7;
/// The name of a Sherman's turret-roof smoke mortar.
const SMOKE_MORTAR_NAME: &str = "2-inch smoke mortar";
/// Metres short of its target that a round called in from beyond the map is aimed from.
const CALLED_FROM_M: f32 = 20.0;

/// The side a round called in by `owner` comes from: its own headquarters'.
fn called_from(world: &SimWorld, owner: u8, (x, z): (f32, f32)) -> (f32, f32) {
    let hq = world.players.get(owner as usize).map_or(Vec2::NEG_X, |p| Vec2::new(p.hq_x - x, p.hq_z - z));
    let d = hq.normalize_or(Vec2::NEG_X) * CALLED_FROM_M;
    (x + d.x, z + d.y)
}

/// The stand-in round of a smoke or flare impact, and how it flies.
pub(crate) fn kit_round(world: &SimWorld, imp: &KitImpact) -> (ActiveGrenade, RoundPlan) {
    let squad = world.squads.get(&imp.squad_id);
    let role = squad.map_or(SquadRole::Mortar, |s| s.role);
    let flare = imp.archetype == poz2_sim::AbilityArchetype::BarrageFlare;
    let tube = squad.is_none_or(|s| s.weapon.is_mortar || role == SquadRole::Mortar);
    // The Panther's and the half-track's observation flares are the guns' beyond the map
    // (`artillery_flare_offmap_fire`): neither has a tube for one.
    let called = flare && !tube && role.is_vehicle();
    let target = (imp.x, imp.z);
    let start = match squad {
        _ if called => called_from(world, imp.owner, target),
        Some(s) => (s.x, s.z),
        None => target,
    };
    let secs = imp.secs.max(SIM_DT);
    let name = match squad {
        Some(s) if !flare && role.is_vehicle() && s.retail_squad.contains("sherman") => SMOKE_MORTAR_NAME.to_string(),
        Some(s) => s.display_name.clone(),
        None => String::new(),
    };
    let round = ActiveGrenade {
        id: STAND_IN_ROUND,
        owner_team: imp.team,
        start_x: start.0,
        start_z: start.1,
        target_x: imp.x,
        target_z: imp.z,
        fuse_total: secs,
        fuse_remaining: secs,
        payload: GrenadePayload::Shell { radius_dm: 40, damage: 80 },
        source_player: imp.owner,
        source_name: name,
        source_role: role,
        // A tank lobs its smoke shells from its own gun.
        source_mortar: tube || (!flare && role.is_vehicle()),
        source_squad: Some(imp.squad_id),
    };
    let plan = if called {
        RoundPlan::called(start, target, secs, Munition::Artillery, crate::parachute_flare::KIT_FLARE_POP_M)
    } else if flare {
        RoundPlan::flare(start, target, secs, crate::parachute_flare::KIT_FLARE_POP_M)
    } else {
        RoundPlan::of(&round).unwrap_or_else(|| RoundPlan::flare(start, target, secs, 0.0))
    };
    let plan = plan.out_of_the_tube(world, &round);
    (round, plan)
}

/// A shell from beyond the map that the sim keeps only as a place and a time: a propaganda
/// shell, or one of a called-in smoke or phosphorus screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LooseShell {
    pub x: f32,
    pub z: f32,
    pub secs: f32,
    pub team: u8,
    pub owner: u8,
    pub munition: Munition,
}

impl LooseShell {
    /// What tells one from another: where it lands.
    pub(crate) fn key(&self) -> (u32, u32) {
        (self.x.to_bits(), self.z.to_bits())
    }
}

pub(crate) fn loose_shells(world: &SimWorld) -> Vec<LooseShell> {
    let leaflets = world.m72.acts.iter().filter(|a| matches!(a.act, poz2_sim::abilities::ability_orders::Act::Propaganda { .. })).map(|a| {
        LooseShell { x: a.x, z: a.z, secs: a.secs, team: a.team, owner: a.owner, munition: Munition::Propaganda }
    });
    let screens = world.m50.pending_screens.iter().map(|s| LooseShell {
        x: s.x,
        z: s.z,
        secs: s.secs,
        team: s.team,
        owner: s.player,
        munition: match s.kind {
            poz2_sim::commanders::offmap_screens::OffmapScreen::Smoke => Munition::Artillery,
            poz2_sim::commanders::offmap_screens::OffmapScreen::WhitePhosphorus => Munition::WhitePhosphorus,
        },
    });
    leaflets.chain(screens).collect()
}

impl KitShell {
    pub(crate) fn fire(
        commands: &mut Commands,
        world: &SimWorld,
        shared: &SharedAssets,
        art: RoundArt<'_>,
        imp: &KitImpact,
    ) -> Self {
        Self::launch(commands, world, shared, art, kit_round(world, imp))
    }

    /// The body of a [`LooseShell`], falling from beyond the map.
    pub(crate) fn call_in(
        commands: &mut Commands,
        world: &SimWorld,
        shared: &SharedAssets,
        art: RoundArt<'_>,
        s: &LooseShell,
    ) -> Self {
        let start = called_from(world, s.owner, (s.x, s.z));
        let secs = s.secs.max(0.05);
        let plan = RoundPlan::called(start, (s.x, s.z), secs, s.munition, s.munition.spec().burst_m);
        let round = ActiveGrenade {
            id: STAND_IN_ROUND,
            owner_team: s.team,
            start_x: start.0,
            start_z: start.1,
            target_x: s.x,
            target_z: s.z,
            fuse_total: secs,
            fuse_remaining: secs,
            payload: GrenadePayload::Shell { radius_dm: 40, damage: 80 },
            source_player: s.owner,
            source_name: String::new(),
            source_role: SquadRole::LineInfantry,
            source_mortar: true,
            source_squad: None,
        };
        Self::launch(commands, world, shared, art, (round, plan))
    }

    fn launch(
        commands: &mut Commands,
        world: &SimWorld,
        shared: &SharedAssets,
        art: RoundArt<'_>,
        (round, plan): (ActiveGrenade, RoundPlan),
    ) -> Self {
        let ((pos, dir), _) = round_in_view(world, None, &round, &plan, round.fuse_total);
        let entity = spawn_round_body(commands, shared, art, &plan, pos, dir, false);
        Self { entity, round, plan, trail: TrailState::default() }
    }

    /// The tube's flash and smoke; none for a flare an infantryman fires from the hip or a
    /// shell called in from beyond the map.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn report(
        &self,
        commands: &mut Commands,
        world: &SimWorld,
        viewer: Option<u8>,
        shared: &SharedAssets,
        vfx: &mut CombatVfxState,
        fx: Option<&ExplosionFxAssets>,
        pool: Option<&mut MuzzleLightPool>,
    ) {
        if self.round.source_mortar && !self.plan.flight.offmap {
            fire_report(commands, world, viewer, shared, vfx, fx, pool, &self.round, &self.plan, 0.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fly(
        &mut self,
        commands: &mut Commands,
        world: &SimWorld,
        viewer: Option<u8>,
        shared: &SharedAssets,
        fuse_left: f32,
        now: f32,
        tf: &mut Transform,
        vis: &mut Mut<Visibility>,
    ) {
        let (at, visible) = round_in_view(world, viewer, &self.round, &self.plan, fuse_left.max(1.0e-3));
        let seed = (self.round.target_x + self.round.target_z).abs();
        fly_body(commands, shared, &self.plan, &mut self.trail, at, visible, (now, seed), tf, vis);
    }
}

// ---------------------------------------------------------------------------------------
// The tube's report
// ---------------------------------------------------------------------------------------

/// The flash, smoke and dust of a tube firing one round.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TubeReport {
    pub flash_m: f32,
    /// From the round's start point to the muzzle, along its launch (m).
    pub reach_m: f32,
    pub puffs: usize,
    pub puff_m: f32,
    /// Strength of the dust kicked up under the gun; 0 for none.
    pub dust: f32,
    pub lumens: f32,
    pub light_m: f32,
}

/// A mortar coughs a small flash and a wisp out of its tube; a howitzer throws a bank of
/// smoke and shakes the dust off the ground.
pub(crate) fn tube_report(body: RoundBody) -> TubeReport {
    match body {
        RoundBody::MortarBomb | RoundBody::Bomb => {
            TubeReport { flash_m: 0.9, reach_m: 0.5, puffs: 3, puff_m: 1.3, dust: 0.0, lumens: 120_000.0, light_m: 7.0 }
        }
        RoundBody::LightShell | RoundBody::Rocket => {
            TubeReport { flash_m: 1.7, reach_m: 2.3, puffs: 4, puff_m: 2.6, dust: 0.0, lumens: 260_000.0, light_m: 11.0 }
        }
        RoundBody::HeavyShell => {
            TubeReport { flash_m: 2.8, reach_m: 3.4, puffs: 5, puff_m: 4.2, dust: 0.8, lumens: 520_000.0, light_m: 17.0 }
        }
        RoundBody::SuperHeavyShell => {
            TubeReport { flash_m: 4.2, reach_m: 5.0, puffs: 7, puff_m: 6.2, dust: 1.4, lumens: 900_000.0, light_m: 24.0 }
        }
    }
}

/// Draw one report at `muzzle`, aimed along `dir`.
#[allow(clippy::too_many_arguments)]
fn spawn_tube_report(
    commands: &mut Commands,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    fx: Option<&ExplosionFxAssets>,
    pool: Option<&mut MuzzleLightPool>,
    muzzle: Vec3,
    dir: Vec3,
    ground: Vec3,
    report: &TubeReport,
) {
    if let Some(fx) = fx {
        // A bright core and a longer lick of flame along the barrel.
        for (size, life, speed) in [(report.flash_m, 0.09, 2.0), (report.flash_m * 0.65, 0.13, 9.0)] {
            let mut flash = ExplosionFxSprite::puff(ExplosionFxLayer::MuzzleFlash, life, size, 1.5);
            flash.vel = dir * speed;
            let seed = vfx.next_f32();
            battle_fx::spawn_fx_sprite(commands, fx, muzzle, flash, seed);
        }
    } else {
        // No sprite assets (headless tests): a brief core flash.
        commands.spawn((
            Mesh3d(shared.vfx_sphere_mesh.clone()),
            MeshMaterial3d(shared.mat_muzzle_flash.clone()),
            Transform::from_translation(muzzle).with_scale(Vec3::splat(report.flash_m * 0.6)),
            bevy::light::NotShadowCaster,
            CombatVfxParticle {
                vel: dir * 7.0,
                age: 0.0,
                max_age: 0.13,
                start_scale: report.flash_m * 0.6,
                end_scale: 0.2,
                gravity: 0.0,
                spin: 4.0,
            },
            MapScopedEntity,
        ));
    }
    if let Some(pool) = pool {
        pool.flash(muzzle, report.lumens, report.light_m, 0.09);
    }
    for p in 0..report.puffs {
        let k = p as f32;
        let spread = Vec3::new(vfx.next_f32() - 0.5, (vfx.next_f32() - 0.5) * 0.5, vfx.next_f32() - 0.5);
        let spec = PuffSpec::new(SmokeTone::WarmGray, 1.1 + 0.3 * report.puff_m + 0.25 * k, report.puff_m * 0.28, report.puff_m)
            .vel(dir * (report.puff_m * (1.3 + 0.55 * k)) + spread * report.puff_m * 0.4)
            .buoyancy(0.4)
            .drag(1.7)
            .fade_in(0.05)
            .opacity(0.72)
            .turbulence(0.3)
            .spin((vfx.next_f32() - 0.5) * 0.9);
        spawn_volumetric_puff(commands, shared, muzzle, spec, vfx.next_f32());
    }
    if report.dust > 0.0 {
        spawn_ground_dust(commands, shared, vfx, ground, report.dust);
    }
}

/// Fire each tube's report once, as its round leaves: at once for most, when its turn comes
/// for a barrage the sim queued whole. Nobody on the map fires an off-map round, and a
/// rocket's flare is drawn with the rocket.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_round_launches(
    commands: &mut Commands,
    world: &SimWorld,
    viewer: Option<u8>,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    fx: Option<&ExplosionFxAssets>,
    mut pool: Option<&mut MuzzleLightPool>,
    lead: f32,
) {
    if world.grenades.is_empty() {
        vfx.round_launches.clear();
        return;
    }
    vfx.round_launches.retain(|id, _| world.grenades.iter().any(|g| g.id == *id));
    for g in &world.grenades {
        let due = *vfx.round_launches.entry(g.id).or_insert_with(|| {
            let plan = RoundPlan::in_world(world, g).filter(|p| p.body != RoundBody::Rocket)?;
            // M58 R5: a howitzer tank's lob leaves its main gun at once.
            if tank_lob_shell_timing(world, g).is_some() {
                return Some(0.0);
            }
            plan.launch_after_secs()
        });
        let Some(due) = due else {
            continue;
        };
        if g.fuse_total - ordnance_models::lead_fuse(g, lead) + 1.0e-4 < due {
            continue;
        }
        vfx.round_launches.insert(g.id, None);
        if let Some(plan) = RoundPlan::in_world(world, g) {
            fire_report(commands, world, viewer, shared, vfx, fx, pool.as_deref_mut(), g, &plan, due);
        }
    }
}

/// Draw the report of the tube that fires `g`, `due` seconds after its order.
#[allow(clippy::too_many_arguments)]
fn fire_report(
    commands: &mut Commands,
    world: &SimWorld,
    viewer: Option<u8>,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    fx: Option<&ExplosionFxAssets>,
    pool: Option<&mut MuzzleLightPool>,
    g: &ActiveGrenade,
    plan: &RoundPlan,
    due: f32,
) {
    // BUG-100: an enemy tube firing in the fog shows nothing.
    if !projectile_seen(world, viewer, g.owner_team, g.start_x, g.start_z) {
        return;
    }
    let at_launch = (g.fuse_total - due).max(0.0);
    let dir = path_dir(|f| round_world_pos(world, g, plan, f).0, at_launch, g.fuse_total).unwrap_or(Vec3::Y);
    let ground = Vec3::new(g.start_x, world.surface_at(g.start_x, g.start_z), g.start_z);
    let mut report = tube_report(plan.body);
    let mut height = plan.flight.muzzle_m;
    if g.source_name == SMOKE_MORTAR_NAME {
        // Up out of the turret roof.
        (report.reach_m, height, report.dust) = (0.4, SMOKE_MORTAR_HEIGHT_M, 0.0);
    } else if tank_lob_shell_timing(world, g).is_some() || (g.id == STAND_IN_ROUND && g.source_role.is_vehicle()) {
        // Out at the end of the tank's barrel, over its hull.
        (report.reach_m, height, report.dust) = (TANK_LOB_MUZZLE_REACH_M, TANK_LOB_MUZZLE_HEIGHT_M, 0.0);
    }
    let mut muzzle = ground + Vec3::Y * height + dir * report.reach_m;
    let mut dir = dir;
    if let Some(((x, z), height)) = plan.tube() {
        // PT-35: out of the drawn muzzle. A field gun's barrel lies flatter than its lob.
        muzzle = Vec3::new(x, ground.y + height, z);
        if plan.body != RoundBody::MortarBomb {
            dir = (dir + Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero()).normalize_or(dir);
        }
    }
    spawn_tube_report(commands, shared, vfx, fx, pool, muzzle, dir, ground, &report);
}

// ---------------------------------------------------------------------------------------
// The falling bomb
// ---------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------
// Tank shells by their bore
// ---------------------------------------------------------------------------------------

/// What a vehicle's shell looks like on its way, so the gun can be told from its fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellClass {
    /// 20 to 40 mm: short, red.
    Autocannon,
    /// 45 to 57 mm: amber.
    LightGun,
    /// 75 to 90 mm armour-piercing: long, white-hot.
    TankGun,
    /// High explosive, and every shell of 105 mm and up of no known kind: a body of steel with
    /// the spot of a tracer, no dart (#132).
    Howitzer,
    /// 100 mm and up, armour-piercing: the thickest dart.
    HeavyShot,
}

impl ShellClass {
    pub(crate) const ALL: [Self; 5] =
        [Self::Autocannon, Self::LightGun, Self::TankGun, Self::Howitzer, Self::HeavyShot];

    pub(crate) fn of_bore(mm: f32) -> Self {
        match mm {
            m if m <= 40.0 => Self::Autocannon,
            m if m <= 62.0 => Self::LightGun,
            m if m < 105.0 => Self::TankGun,
            _ => Self::Howitzer,
        }
    }

    /// Scale of the tracer box: 7 cm thick and 1 m long at 1; a howitzer's is that of its shell.
    pub(crate) fn scale(self) -> Vec3 {
        match self {
            Self::Autocannon => Vec3::new(1.1, 1.1, 1.3),
            Self::LightGun => Vec3::new(1.2, 1.2, 2.4),
            Self::TankGun => Vec3::new(1.5, 1.5, 3.8),
            Self::Howitzer => Vec3::ONE,
            Self::HeavyShot => Vec3::new(2.0, 2.0, 3.4),
        }
    }

    /// The retail tracer ribbon beside it, as a share of a 75 mm shell's.
    fn ribbon(self) -> Vec2 {
        match self {
            Self::Autocannon => Vec2::new(0.45, 0.4),
            Self::LightGun => Vec2::new(0.7, 0.75),
            Self::TankGun => Vec2::ONE,
            // Its own tracer burns in its base.
            Self::Howitzer => Vec2::ZERO,
            Self::HeavyShot => Vec2::new(1.25, 0.9),
        }
    }

    /// Colour, and how many times brighter than it the round burns.
    fn colour(self) -> (Color, f32) {
        match self {
            Self::Autocannon => (Color::srgb(1.0, 0.52, 0.22), 3.0),
            Self::LightGun => (Color::srgb(1.0, 0.74, 0.38), 3.1),
            Self::TankGun => (Color::srgb(1.0, 0.86, 0.58), 3.6),
            Self::Howitzer => (Color::srgb(1.0, 0.58, 0.26), 2.8),
            Self::HeavyShot => (Color::srgb(1.0, 0.80, 0.48), 3.8),
        }
    }
}

/// An AT gun's round: fiery steel-orange, and how bright it burns.
const AT_SLUG_COLOUR: (Color, f32) = (Color::srgb(1.0, 0.70, 0.36), 3.3);

/// A shell in flight, one unit from nose to tail like the box it replaces and its wake
/// behind it: a white-hot dart, a body in the colour of its bore and a glow that tapers away.
pub(crate) fn shell_tracer_geometry() -> battle_fx::FxCardGeometry {
    const HOT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BODY: [f32; 4] = [1.0, 0.82, 0.6, 0.95];
    const WAKE: [f32; 4] = [1.0, 0.6, 0.35, 0.34];
    let at = |z: f32| Vec3::Z * z;
    let mut g = battle_fx::FxCardGeometry::default();
    for side in [Vec3::X, Vec3::Y] {
        // The wake first, so the body is blended over it.
        g.kite(at(-0.1), at(0.35) + side * 0.03, at(TRACER_WAKE_END), at(0.35) - side * 0.03, BODY, WAKE, [1.0, 0.45, 0.2, 0.0]);
        g.kite(at(-0.5), at(-0.28) + side * 0.035, at(0.5), at(-0.28) - side * 0.035, HOT, HOT, BODY);
    }
    g
}

/// Where the wake of a shell ends, in shell lengths behind its middle.
const TRACER_WAKE_END: f32 = 1.7;

/// One tracer material for each [`ShellClass`], and the shape and glow of the rounds.
///
/// The glow is in the base colour: an unlit material draws no emissive.
#[derive(Resource)]
pub(crate) struct ShellTracerMats([Handle<StandardMaterial>; ShellClass::ALL.len()], TracerLook);

/// The mesh every shell in flight wears, and an AT gun's material for it.
struct TracerLook {
    mesh: Option<Handle<Mesh>>,
    at_slug: Handle<StandardMaterial>,
}

impl FromWorld for ShellTracerMats {
    fn from_world(world: &mut World) -> Self {
        let mesh = world.get_resource_mut::<Assets<Mesh>>().map(|mut m| m.add(shell_tracer_geometry().into_mesh()));
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut burning = |(colour, glow): (Color, f32)| {
            materials.add(crate::fx_card_material((colour.to_linear() * glow).with_alpha(1.0), AlphaMode::Blend))
        };
        Self(ShellClass::ALL.map(|class| burning(class.colour())), TracerLook { mesh, at_slug: burning(AT_SLUG_COLOUR) })
    }
}

/// The class of a tank shell in flight, and how large it is drawn.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShellTracer(ShellClass, Vec3);

/// The tracer in the base of a gun's high-explosive shell (m): a spot, no flame.
const GUN_SHELL_TRACER: Vec3 = Vec3::new(0.09, 0.09, 0.3);
/// Length (m) of the thin smoke that shell draws behind it.
const GUN_SHELL_WISP_M: f32 = 1.8;
/// Width of the smoke behind that shell, against a tank gun's.
const GUN_SHELL_SMOKE: f32 = 0.45;

/// Give each tank shell just fired the colour and ribbon of its bore. An AT gun's slug and
/// bullets keep their own look.
pub(crate) fn colour_shell_tracers(
    mut commands: Commands,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    (mats, guns, fx): (Res<ShellTracerMats>, Option<Res<gun_shells::GunShells>>, Option<Res<ExplosionFxAssets>>),
    mut fresh: Query<
        (
            Entity,
            &TracerRound,
            Option<&crate::AutocannonRound>,
            &mut MeshMaterial3d<StandardMaterial>,
            Option<&mut Mesh3d>,
        ),
        (Added<TracerRound>, Without<AtRoundSlug>),
    >,
    mut ribbons: Query<(&mut ExplosionFxSprite, &Transform), Added<ExplosionFxSprite>>,
) {
    for (entity, round, burst, mut mat, mesh) in &mut fresh {
        if mat.0 != shared.mat_tracer {
            continue;
        }
        // Only once it is known for a shell: a stray round keeps the box.
        let wear = |mesh: Option<Mut<Mesh3d>>| {
            if let (Some(mut mesh), Some(shell)) = (mesh, &mats.1.mesh) {
                mesh.0 = shell.clone();
            }
        };
        if let Some(crate::AutocannonRound(class)) = burst {
            wear(mesh);
            mat.0 = mats.0[*class as usize].clone();
            commands.entity(entity).insert(ShellTracer(*class, class.scale()));
            continue;
        }
        let gap = |s: &poz2_sim::ShotEvent| (s.from.0 - round.from.x).hypot(s.from.1 - round.from.z);
        let shot = sim
            .world
            .last_shots
            .iter()
            .filter(|s| s.is_cannon && s.to == (round.to.x, round.to.z))
            .min_by(|a, b| gap(a).total_cmp(&gap(b)));
        let Some(shot) = shot else {
            continue;
        };
        let bore = battle_fx::shot_bore_mm(&sim.world, shot);
        let class = guns.as_deref().map_or_else(|| ShellClass::of_bore(bore), |g| g.class_of(&shot.weapon_stem, bore));
        if class == ShellClass::Howitzer {
            // #132: the shell itself, with a tracer's spot in its base.
            if let Some(mut mesh) = mesh {
                mesh.0 = shared.munition_blunt_shell_mesh.clone();
            }
            mat.0 = shared.mat_artillery_shell.clone();
            commands.entity(entity).insert(ShellTracer(class, Vec3::splat(gun_shells::shell_scale(bore))));
            spawn_base_glow(&mut commands, &shared, entity, GUN_SHELL_TRACER, munition_meshes::DRAWN_HEAVY_SHELL_LEN_M);
            if let Some(fx) = fx.as_deref() {
                battle_fx::attach_shell_trail(&mut commands, fx, entity, GUN_SHELL_WISP_M);
            }
        } else {
            wear(mesh);
            mat.0 = mats.0[class as usize].clone();
            commands.entity(entity).insert(ShellTracer(class, class.scale()));
        }
        for (mut ribbon, tf) in &mut ribbons {
            let Some(axis) = ribbon.axis else {
                continue;
            };
            match ribbon.layer {
                ExplosionFxLayer::Tracer => {
                    let tail = tf.translation - axis * ribbon.start_size.y * 0.5;
                    if tail.distance_squared(round.from) < 0.01 {
                        ribbon.start_size *= class.ribbon();
                        ribbon.end_size *= class.ribbon();
                    }
                }
                // A thread of smoke behind the shell, not a rocket's exhaust.
                ExplosionFxLayer::ShellTrail if class == ShellClass::Howitzer => {
                    let muzzle = tf.translation + axis * ribbon.start_size.y * 0.5;
                    if muzzle.distance_squared(round.from) < 0.01 {
                        ribbon.start_size.x *= GUN_SHELL_SMOKE;
                        ribbon.end_size.x *= GUN_SHELL_SMOKE;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Give an AT gun's round just fired the burning dart of a tank's shell in its own colour.
pub(crate) fn dress_at_slugs(
    mats: Res<ShellTracerMats>,
    mut fresh: Query<(&mut MeshMaterial3d<StandardMaterial>, &mut Mesh3d), Added<AtRoundSlug>>,
) {
    for (mut mat, mut mesh) in &mut fresh {
        mat.0 = mats.1.at_slug.clone();
        if let Some(shell) = &mats.1.mesh {
            mesh.0 = shell.clone();
        }
    }
}

/// Hold a coloured shell at its size while it flies; it is hidden (scale 0) before that.
pub(crate) fn shape_shell_tracers(mut shells: Query<(&ShellTracer, &mut Transform)>) {
    for (shell, mut tf) in &mut shells {
        if tf.scale != Vec3::ZERO {
            tf.scale = shell.1;
        }
    }
}

/// Drawn length (m) of a 500 lb bomb: 1.64 m drawn a quarter larger, like every round.
pub(crate) const DRAWN_BOMB_LEN_M: f32 = 1.64 * ordnance_models::ORDNANCE_DRAWN_SCALE;
/// Facets round the bomb: smooth at any zoom.
const BOMB_SEGMENTS: u32 = 56;

/// An aircraft bomb `len` m long, nose on `-Z`: a blunt ogive with a fuze boss, a straight
/// body, a tail cone with the yellow stripe of a German high-explosive bomb, and four fins
/// in a ring. The retail `aircraft_bomb.rgm` is 44 triangles, a lump once it falls past the
/// camera. Its finishes are vertex colours, like the heavy shell's.
pub(crate) fn aircraft_bomb_mesh(len: f32) -> Mesh {
    const BODY: [f32; 3] = [0.34, 0.37, 0.35];
    const STRIPE: [f32; 3] = [0.86, 0.68, 0.16];
    const BARE: [f32; 3] = [0.55, 0.55, 0.53];
    let r = len * 0.112;
    let z = |t: f32| (t - 0.5) * len;
    let mut profile: Vec<(f32, f32, [f32; 3])> =
        vec![(z(0.0), 0.0, BARE), (z(0.006), r * 0.16, BARE), (z(0.022), r * 0.2, BARE), (z(0.024), r * 0.3, BODY)];
    for i in 0..=14 {
        let u = i as f32 / 14.0;
        // A quarter ellipse from the boss to the full body.
        let k = 0.3 + 0.7 * (1.0 - (1.0 - u) * (1.0 - u)).max(0.0).sqrt();
        profile.push((z(0.024 + 0.2 * u), r * k, BODY));
    }
    profile.push((z(0.6), r, BODY));
    let cone = |t: f32| r * (1.0 - 0.78 * ((t - 0.6) / 0.37).clamp(0.0, 1.0).powf(1.25));
    for t in [0.65, 0.7] {
        profile.push((z(t), cone(t), BODY));
    }
    for t in [0.7, 0.76] {
        profile.push((z(t), cone(t) * 1.004, STRIPE));
    }
    for t in [0.76, 0.82, 0.88, 0.97] {
        profile.push((z(t), cone(t), BODY));
    }
    let outline: Vec<(f32, f32)> = profile.iter().map(|p| (p.0, p.1)).collect();
    let mut mesh = munition_meshes::lathe_mesh(&outline, BOMB_SEGMENTS);
    let linear = |c: [f32; 3]| Color::srgb(c[0], c[1], c[2]).to_linear().to_f32_array();
    let ring = BOMB_SEGMENTS as usize + 1;
    let mut colors: Vec<[f32; 4]> = profile.iter().flat_map(|p| std::iter::repeat_n(linear(p.2), ring)).collect();
    colors.resize(mesh.count_vertices(), linear(BODY));

    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut nrm: Vec<[f32; 3]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let mut quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        let n = (b - a).cross(c - a).normalize_or(Vec3::Y).to_array();
        let base = pos.len() as u32;
        for p in [a, b, c, d] {
            pos.push(p.to_array());
            nrm.push(n);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    // Four sheet fins (both faces and the edges), swept back from the cone.
    let half = len * 0.004;
    let tip = r * 0.96;
    for k in 0..4 {
        let turn = Quat::from_rotation_z(k as f32 * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4);
        let at = |x: f32, t: f32, side: f32| turn * Vec3::new(x, side * half, z(t));
        for side in [1.0f32, -1.0] {
            let c = [at(cone(0.72) * 0.9, 0.72, side), at(tip, 0.82, side), at(tip, 1.0, side), at(cone(0.97) * 0.9, 1.0, side)];
            if side > 0.0 { quad(c[0], c[3], c[2], c[1]) } else { quad(c[0], c[1], c[2], c[3]) }
        }
        let edge = |a: (f32, f32), b: (f32, f32)| [at(a.0, a.1, 1.0), at(b.0, b.1, 1.0), at(b.0, b.1, -1.0), at(a.0, a.1, -1.0)];
        for e in [
            edge((cone(0.72) * 0.9, 0.72), (tip, 0.82)),
            edge((tip, 0.82), (tip, 1.0)),
            edge((tip, 1.0), (cone(0.97) * 0.9, 1.0)),
        ] {
            quad(e[0], e[1], e[2], e[3]);
        }
    }
    // The ring that ties them together, seen from both sides.
    let (za, zb) = (z(0.9), z(1.0));
    for s in 0..BOMB_SEGMENTS {
        let a = |k: u32| k as f32 / BOMB_SEGMENTS as f32 * std::f32::consts::TAU;
        let at = |k: u32, radius: f32, z: f32| Vec3::new(a(k).cos() * radius, a(k).sin() * radius, z);
        let (o, i) = (tip, tip - half * 2.0);
        quad(at(s, o, za), at(s + 1, o, za), at(s + 1, o, zb), at(s, o, zb));
        quad(at(s, i, za), at(s, i, zb), at(s + 1, i, zb), at(s + 1, i, za));
        quad(at(s, i, za), at(s + 1, i, za), at(s + 1, o, za), at(s, o, za));
        quad(at(s, i, zb), at(s, o, zb), at(s + 1, o, zb), at(s + 1, i, zb));
    }
    let base = mesh.count_vertices() as u32;
    colors.resize(colors.len() + pos.len(), linear(BODY));
    if let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION) {
        p.extend_from_slice(&pos);
    }
    if let Some(VertexAttributeValues::Float32x3(n)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL) {
        n.extend_from_slice(&nrm);
    }
    if let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        uv.resize(uv.len() + pos.len(), [0.5, 0.5]);
    }
    if let Some(Indices::U32(i)) = mesh.indices_mut() {
        i.extend(idx.iter().map(|k| k + base));
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bomb_is_smooth_finned_and_its_own_length() {
        let mesh = aircraft_bomb_mesh(DRAWN_BOMB_LEN_M);
        let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("no positions");
        };
        let (lo, hi) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v[2]), b.max(v[2])));
        assert!((hi - lo - DRAWN_BOMB_LEN_M).abs() < 0.03, "{lo}..{hi}");
        let n = mesh.count_vertices();
        for (name, attr) in [("normal", Mesh::ATTRIBUTE_NORMAL), ("uv", Mesh::ATTRIBUTE_UV_0), ("colour", Mesh::ATTRIBUTE_COLOR)] {
            assert_eq!(mesh.attribute(attr).map(VertexAttributeValues::len), Some(n), "{name}");
        }
        let tris = mesh.indices().map_or(0, Indices::len) / 3;
        assert!(tris > 1500, "{tris} triangles against retail's 44");
        assert!(mesh.indices().unwrap().iter().all(|i| i < n));
        // The nose is a point on -Z, the ring of fins sits behind the body.
        let widest = |from: f32, to: f32| {
            p.iter().filter(|v| (from..=to).contains(&(v[2] / DRAWN_BOMB_LEN_M + 0.5))).map(|v| v[0].hypot(v[1])).fold(0.0, f32::max)
        };
        assert!(widest(0.0, 0.02) < 0.3 * widest(0.3, 0.6), "a pointed nose");
        assert!(widest(0.9, 1.0) > 0.9 * widest(0.3, 0.6), "fins as wide as the body");
    }

    #[test]
    fn a_bigger_tube_flashes_and_smokes_more() {
        let ladder = [RoundBody::MortarBomb, RoundBody::LightShell, RoundBody::HeavyShell, RoundBody::SuperHeavyShell];
        for w in ladder.windows(2) {
            let (a, b) = (tube_report(w[0]), tube_report(w[1]));
            assert!(b.flash_m > a.flash_m && b.puff_m > a.puff_m && b.puffs >= a.puffs && b.lumens > a.lumens, "{w:?}");
        }
        for w in [RoundBody::MortarBomb, RoundBody::HeavyShell, RoundBody::SuperHeavyShell].windows(2) {
            let (s, t) = (trail_smoke(&plan_of(w[0], false)), trail_smoke(&plan_of(w[1], false)));
            assert!(t.end_m > s.end_m && t.opacity >= s.opacity, "{w:?}");
        }
        assert!(tube_report(RoundBody::MortarBomb).dust == 0.0 && tube_report(RoundBody::HeavyShell).dust > 0.0);
        assert!(trail_smoke(&plan_of(RoundBody::HeavyShell, true)).gap_m > trail_smoke(&plan_of(RoundBody::HeavyShell, false)).gap_m);
    }

    fn plan_of(body: RoundBody, offmap: bool) -> RoundPlan {
        let mut plan = RoundPlan::called((0.0, 0.0), (60.0, 0.0), 2.0, Munition::Artillery, 0.0);
        plan.body = body;
        plan.flight.offmap = offmap;
        plan
    }

    /// #132: what a tank's gun lobs is a blunt shell with the spot of a tracer and a wisp of
    /// smoke; with the metre of fire and the glowing streak of a barrage it was a rocket.
    #[test]
    fn issue132_a_gun_s_heavy_shell_has_no_exhaust() {
        let barrage = plan_of(RoundBody::HeavyShell, false);
        let mut gun = barrage;
        gun.from_gun = true;
        assert!(arc_glow_m(&barrage).is_some() && arc_glow_m(&gun).is_none());
        let core = base_glow(&gun).expect("a tracer");
        assert!(core.z <= 0.3 && core.z < 0.5 * base_glow(&barrage).unwrap().z, "{core}");
        assert!(streak_len_m(&gun) < 0.5 * streak_len_m(&barrage));
        let (wisp, ribbon) = (trail_smoke(&gun), trail_smoke(&barrage));
        assert!(wisp.opacity > 0.1 && wisp.opacity < ribbon.opacity && wisp.end_m < 0.5 * ribbon.end_m, "{wisp:?}");
    }

    /// Issue #81: an SU-76's shell is a crisp dark round with the spot of a tracer, not a
    /// ball of fire with a tail.
    #[test]
    fn a_light_shell_flies_clean() {
        let (light, heavy) = (&plan_of(RoundBody::LightShell, false), &plan_of(RoundBody::HeavyShell, false));
        assert_eq!(arc_glow_m(light), None, "no glowing arc");
        assert!(base_glow(light).is_some_and(|g| g.z <= 0.3), "a short tracer core");
        let (thin, thick) = (trail_smoke(light), trail_smoke(heavy));
        assert!(thin.end_m * 3.0 < thick.end_m && thin.opacity * 2.0 <= thick.opacity && thin.life_secs < 0.6, "{thin:?}");
        assert!(streak_len_m(light) * 2.0 < streak_len_m(heavy));
    }

    /// A mortar bomb coasts: a short pale wisp and thin, sparse smoke follow it and no streak of
    /// fire, on the map or from beyond it.
    #[test]
    fn a_mortar_bomb_is_no_rocket() {
        for offmap in [false, true] {
            let (bomb, shell) = (&plan_of(RoundBody::MortarBomb, offmap), &plan_of(RoundBody::HeavyShell, offmap));
            assert_eq!(arc_glow_m(bomb), None, "no motor");
            assert!(base_glow(bomb).is_some_and(|g| g.z < 0.4), "a spot at its fins");
            assert!((0.6..=1.1).contains(&streak_len_m(bomb)), "{}", streak_len_m(bomb));
            let (wisp, ribbon) = (trail_smoke(bomb), trail_smoke(shell));
            assert!(wisp.opacity > 0.1 && wisp.opacity < 0.5 * ribbon.opacity, "seen, but faint: {wisp:?}");
            assert!(wisp.end_m < 0.3 * ribbon.end_m && wisp.gap_m > ribbon.gap_m, "{wisp:?}");
            assert!(wisp.gap_m > 4.0 * wisp.end_m, "puffs with air between them, no thread: {wisp:?}");
        }
    }

    #[test]
    fn a_path_has_a_tangent_to_its_last_frame() {
        let at = |fuse: f32| Vec3::new(10.0 - 10.0 * fuse, 0.0, 0.0);
        for fuse in [1.0, 0.5, 0.01, 0.001] {
            let d = path_dir(at, fuse, 1.0).expect("a direction");
            assert!((d - Vec3::X).length() < 1.0e-4, "{fuse}: {d}");
        }
        assert_eq!(path_dir(|_| Vec3::ZERO, 0.5, 1.0), None);
    }

    #[test]
    fn a_shell_wears_the_colour_and_length_of_its_bore() {
        use ShellClass as C;
        for (mm, want) in
            [(20.0, C::Autocannon), (37.0, C::Autocannon), (40.0, C::Autocannon), (45.0, C::LightGun), (57.0, C::LightGun), (75.0, C::TankGun), (88.0, C::TankGun), (105.0, C::Howitzer), (152.0, C::Howitzer)]
        {
            assert_eq!(C::of_bore(mm), want, "{mm} mm");
        }
        let longest = C::ALL.into_iter().max_by(|a, b| a.scale().z.total_cmp(&b.scale().z));
        assert_eq!(longest, Some(C::TankGun));
        for (i, a) in C::ALL.into_iter().enumerate() {
            assert_eq!(a as usize, i, "the material's index");
            assert!(C::ALL[i + 1..].iter().all(|b| a.colour() != b.colour() && a.scale() != b.scale()));
        }
    }

    #[test]
    fn a_fresh_tank_shell_is_coloured_and_an_at_slug_and_a_stray_are_left() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 3);
        w.last_shots = vec![poz2_sim::ShotEvent {
            from: (0.0, 0.0),
            to: (40.0, 6.0),
            team: 0,
            is_cannon: true,
            hit: false,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: "sdkfz_222_20mm_mp".into(),
            ..Default::default()
        }];
        let mut world = World::new();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, crate::FogPov::ObserverAll));
        world.insert_resource(SharedAssets::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.init_resource::<ShellTracerMats>();
        let round = |to: Vec3| {
            let from = Vec3::new(4.0, 2.0, 0.6);
            let impact = crate::BulletImpact::None;
            (TracerRound { from, to, age: 0.0, max_age: 0.2, impact }, MeshMaterial3d::<StandardMaterial>::default(), Transform::from_scale(Vec3::ONE))
        };
        let shell = world.spawn(round(Vec3::new(40.0, 1.0, 6.0))).id();
        let slug = world.spawn((round(Vec3::new(40.0, 1.0, 6.0)), AtRoundSlug { impact: None })).id();
        let stray = world.spawn(round(Vec3::new(-9.0, 1.0, 6.0))).id();
        world.run_system_once(colour_shell_tracers).unwrap();
        world.run_system_once(shape_shell_tracers).unwrap();
        assert_eq!(world.get::<ShellTracer>(shell), Some(&ShellTracer(ShellClass::Autocannon, ShellClass::Autocannon.scale())));
        assert_eq!(world.get::<Transform>(shell).unwrap().scale, ShellClass::Autocannon.scale());
        let red = &world.resource::<ShellTracerMats>().0[0];
        assert_eq!(&world.get::<MeshMaterial3d<StandardMaterial>>(shell).unwrap().0, red);
        assert!(world.get::<ShellTracer>(slug).is_none() && world.get::<ShellTracer>(stray).is_none());
        // Not yet out of the barrel: it stays hidden.
        world.get_mut::<Transform>(shell).unwrap().scale = Vec3::ZERO;
        world.run_system_once(shape_shell_tracers).unwrap();
        assert_eq!(world.get::<Transform>(shell).unwrap().scale, Vec3::ZERO);
    }
}
