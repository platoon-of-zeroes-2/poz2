//! The signal smoke of every call-in.
//!
//! Retail marks the ground the moment a commander's strike is called: three red flares and
//! red smoke for anything that will hurt (`UI\Airstrike_Warning_Smoke`), green smoke for a
//! smoke screen, a supply drop or paratroopers (`UI\paradrop_warning_smoke`). Before, only
//! off-map shells and the British base guns were marked; a strafe, a bombing run, a circling
//! ground-attack plane, propaganda shells and everything dropped by parachute came with no
//! warning at all, and a second barrage on the same spot within half a minute got none
//! either.
//!
//! [`CallSignals`] reads the live calls out of the world, one [`CallSignal`] each, and keeps
//! it from the order until its last round, plane or parachute is down. [`sync_call_signals`]
//! burns three canisters for each.

use std::collections::HashSet;
use std::f32::consts::TAU;

use crate::battlefield_jump::BattleTime;
use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::commanders::offmap_screens::OffmapScreen;
use poz2_sim::abilities::ability_orders::Act;
use poz2_sim::{AbilityArchetype, ActiveGrenade, SIM_DT, SimWorld, SquadId};

use crate::audio::GameSfx;
use crate::ordnance_flight::{calls_from_offmap, falls_from_offmap};
use crate::{
    CombatVfxState, MapScopedEntity, PuffSpec, SharedAssets, SimResource, SmokeTone, battle_fx, munition_meshes, pov_team,
    projectile_seen, spawn_volumetric_puff,
};

/// Colour of a call's smoke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SignalTone {
    /// Shells, bombs, rockets, strafes and leaflets.
    Red,
    /// Smoke screens, paratroopers and supplies.
    Green,
}

/// Loose events the sim keeps one by one: a call is those of one kind near one spot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loose {
    Propaganda,
    /// A smoke round of an off-map screen.
    Smoke,
    /// A white phosphorus round of one.
    Phosphorus,
    /// A crate, weapon or medical bundle on its way down.
    Drop,
}

/// What keeps a signal burning.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    /// The sim's own signal on a base-gun target.
    Base(u32),
    /// Rounds queued by one order.
    Rounds(Vec<u32>),
    /// A squad's call, fired a round at a time from beyond the map.
    Barrage(SquadId),
    /// A plane's run along a corridor.
    Strike(u32),
    /// Planes circling a spot.
    Loiter(u32),
    /// Off-map guns watching an area (Anti-Tank Overwatch, Zeroing Artillery, etc.).
    Overwatch { player: u8, name: String, x_dm: i32, z_dm: i32 },
    Loose(Loose),
    Paratroopers(SquadId),
}

/// One marked call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CallSignal {
    pub id: u32,
    pub tone: SignalTone,
    pub team: u8,
    pub x: f32,
    pub z: f32,
    /// Seconds until the call is over.
    pub secs_left: f32,
    source: Source,
}

/// Every call marked on the ground now.
#[derive(Resource, Debug, Default)]
pub(crate) struct CallSignals {
    last_tick: u64,
    next_id: u32,
    /// Rounds already looked at (reading what a round is costs a name search).
    known_rounds: HashSet<u32>,
    pub burning: Vec<CallSignal>,
}

/// Loose events this near a signal of the same side belong to its call (m).
const SAME_CALL_M: f32 = 45.0;
/// Rounds with a shorter fuse than this come off a plane already overhead (s).
const QUEUED_ROUND_MIN_SECS: f32 = 0.6;
/// A round's flight from beyond the map, for a barrage still to be fired (s).
const OFFMAP_FLIGHT_SECS: f32 = 4.0;

struct LooseEvent {
    kind: Loose,
    team: u8,
    x: f32,
    z: f32,
    secs: f32,
}

fn loose_events(world: &SimWorld) -> Vec<LooseEvent> {
    let mut out = Vec::new();
    for a in &world.m72.acts {
        let kind = match a.act {
            Act::Propaganda { .. } => Loose::Propaganda,
            // Only what falls from a plane: a squad on the spot needs no marker.
            Act::Supplies | Act::Crate { .. } | Act::CardCrate(_) | Act::Gun(_) if a.by.is_none() => Loose::Drop,
            _ => continue,
        };
        out.push(LooseEvent { kind, team: a.team, x: a.x, z: a.z, secs: a.secs });
    }
    for s in &world.m50.pending_screens {
        let kind = match s.kind {
            OffmapScreen::Smoke => Loose::Smoke,
            OffmapScreen::WhitePhosphorus => Loose::Phosphorus,
        };
        out.push(LooseEvent { kind, team: s.team, x: s.x, z: s.z, secs: s.secs });
    }
    for c in world.supply_crates.iter().filter(|c| c.fall_remaining > 0.0) {
        out.push(LooseEvent { kind: Loose::Drop, team: c.owner_team, x: c.x, z: c.z, secs: c.fall_remaining });
    }
    out
}

impl Loose {
    fn tone(self) -> SignalTone {
        match self {
            Loose::Propaganda | Loose::Phosphorus => SignalTone::Red,
            Loose::Smoke | Loose::Drop => SignalTone::Green,
        }
    }
}

/// Seconds until the last shell of `squad`'s off-map barrage lands, `0` when it has none.
fn barrage_secs(world: &SimWorld, squad: SquadId) -> f32 {
    let queued = world
        .m23
        .barrages
        .iter()
        .filter(|b| b.squad_id == squad && b.shells_remaining > 0)
        .map(|b| b.next_shell_secs.max(0.0) + (b.shells_remaining - 1) as f32 * b.interval_secs + OFFMAP_FLIGHT_SECS);
    let flying = world.grenades.iter().filter(|g| g.source_squad == Some(squad)).map(|g| g.fuse_remaining);
    let smoke = world.m23.impacts.iter().filter(|i| i.squad_id == squad).map(|i| i.secs);
    queued.chain(flying).chain(smoke).fold(0.0, f32::max)
}

/// The rounds of each call among those queued in one tick, with the centre they are aimed
/// round. One card's shells may scatter over 90 m (Assault Artillery), so a round belongs to
/// a call when it is near any other of its rounds, not near its centre.
fn group_rounds<'a>(rounds: &[&'a ActiveGrenade]) -> Vec<(Vec<&'a ActiveGrenade>, (f32, f32))> {
    let mut groups: Vec<Vec<&ActiveGrenade>> = Vec::new();
    for g in rounds {
        let mine = |have: &Vec<&ActiveGrenade>| {
            have[0].source_player == g.source_player
                && have[0].source_name == g.source_name
                && have.iter().any(|o| (o.target_x - g.target_x).hypot(o.target_z - g.target_z) < SAME_CALL_M)
        };
        let (near, mut rest): (Vec<_>, Vec<_>) = groups.into_iter().partition(mine);
        let mut call: Vec<&ActiveGrenade> = near.into_iter().flatten().collect();
        call.push(g);
        rest.push(call);
        groups = rest;
    }
    groups
        .into_iter()
        .map(|call| {
            let n = call.len() as f32;
            let sum = call.iter().fold((0.0, 0.0), |s, g| (s.0 + g.target_x, s.1 + g.target_z));
            (call, (sum.0 / n, sum.1 / n))
        })
        .collect()
}

impl CallSignals {
    /// Bring the list up to date with the world. Returns the calls made since the last look.
    pub(crate) fn update(&mut self, world: &SimWorld) -> Vec<CallSignal> {
        if world.tick < self.last_tick {
            // A new match or a replay rewound: whatever burned is gone.
            *self = Self { next_id: self.next_id, ..Self::default() };
        }
        self.last_tick = world.tick;
        let loose = loose_events(world);
        for s in &mut self.burning {
            s.secs_left = s.secs_from(world, &loose);
        }
        self.burning.retain(|s| s.secs_left > 0.0);

        let mut fresh: Vec<CallSignal> = Vec::new();
        let mut call = |tone, team, (x, z), secs_left, source| {
            fresh.push(CallSignal { id: 0, tone, team, x, z, secs_left, source });
        };
        let burning = &self.burning;
        let has = |want: &Source| burning.iter().any(|s| s.source == *want);

        for s in world.signal_smokes() {
            if !has(&Source::Base(s.id)) {
                let team = world.players.get(s.owner as usize).map_or(0, |p| p.team);
                call(SignalTone::Red, team, (s.x, s.z), s.secs_left, Source::Base(s.id));
            }
        }
        for s in world.active_directional_strikes() {
            let left = s.last_impact_secs - s.elapsed_secs;
            if left > 0.0 && !has(&Source::Strike(s.id)) {
                call(SignalTone::Red, s.team, (s.x, s.z), left, Source::Strike(s.id));
            }
        }
        for l in world.active_loiter_strikes() {
            if l.remaining_secs > 0.0 && !has(&Source::Loiter(l.id)) {
                call(SignalTone::Red, l.team, (l.center_x, l.center_z), l.remaining_secs, Source::Loiter(l.id));
            }
        }
        for d in world.active_paratrooper_drops() {
            let left = d.models.iter().map(|m| m.fall_secs).fold(0.0, f32::max) - d.elapsed_secs;
            if left > 0.0 && !has(&Source::Paratroopers(d.squad_id)) {
                call(SignalTone::Green, d.team, (d.centre_x, d.centre_z), left, Source::Paratroopers(d.squad_id));
            }
        }
        // A squad's own call (the Major's guns, an officer's smoke) is marked from the order.
        for b in &world.m23.barrages {
            if b.shells_remaining == 0
                || b.archetype == AbilityArchetype::BarrageFlare
                || !calls_from_offmap(b.role, b.is_mortar, &b.name)
                || has(&Source::Barrage(b.squad_id))
            {
                continue;
            }
            let tone = if b.archetype == AbilityArchetype::BarrageSmoke { SignalTone::Green } else { SignalTone::Red };
            call(tone, b.team, b.target, barrage_secs(world, b.squad_id), Source::Barrage(b.squad_id));
        }
        for z in &world.overwatch_zones {
            let left = (z.ready_in.max(0.0) + z.left.max(0.0)).max(0.0);
            if left <= 0.0 {
                continue;
            }
            let src = Source::Overwatch {
                player: z.player,
                name: z.name.clone(),
                x_dm: (z.x * 10.0).round() as i32,
                z_dm: (z.z * 10.0).round() as i32,
            };
            if !self.burning.iter().any(|s| s.source == src) && !fresh.iter().any(|s| s.source == src) {
                fresh.push(CallSignal { id: 0, tone: SignalTone::Red, team: z.team, x: z.x, z: z.z, secs_left: left, source: src });
            }
        }
        // Rounds queued whole by one order. A second order on the same spot is a new call.
        self.known_rounds.retain(|id| world.grenades.iter().any(|g| g.id == *id));
        let mut rounds: Vec<&ActiveGrenade> = Vec::new();
        for g in &world.grenades {
            let covered_by_overwatch = self.burning.iter().chain(fresh.iter()).any(|s| match &s.source {
                Source::Overwatch { player, name, .. } => {
                    *player == g.source_player
                        && *name == g.source_name
                        && (s.x - g.target_x).hypot(s.z - g.target_z) <= 60.0
                }
                _ => false,
            });
            if self.known_rounds.insert(g.id)
                && !covered_by_overwatch
                && g.source_squad.is_none()
                && g.fuse_total >= QUEUED_ROUND_MIN_SECS
                && falls_from_offmap(g)
                && !battle_fx::is_air_strike_round(world, g)
            {
                rounds.push(g);
            }
        }
        for (group, centre) in group_rounds(&rounds) {
            let secs = group.iter().map(|g| g.fuse_remaining).fold(0.0, f32::max);
            let ids = group.iter().map(|g| g.id).collect();
            fresh.push(CallSignal {
                id: 0,
                tone: SignalTone::Red,
                team: group[0].owner_team,
                x: centre.0,
                z: centre.1,
                secs_left: secs,
                source: Source::Rounds(ids),
            });
        }
        // Loose events that belong to no call marked already.
        for e in &loose {
            let near = |s: &CallSignal| s.team == e.team && (s.x - e.x).hypot(s.z - e.z) < SAME_CALL_M;
            if self.burning.iter().any(near) || fresh.iter().any(near) {
                continue;
            }
            let mine = loose.iter().filter(|o| {
                o.kind == e.kind && o.team == e.team && (o.x - e.x).hypot(o.z - e.z) < SAME_CALL_M
            });
            let (mut n, mut at, mut secs) = (0.0f32, (0.0f32, 0.0f32), 0.0f32);
            for o in mine {
                n += 1.0;
                at = (at.0 + o.x, at.1 + o.z);
                secs = secs.max(o.secs);
            }
            fresh.push(CallSignal {
                id: 0,
                tone: e.kind.tone(),
                team: e.team,
                x: at.0 / n,
                z: at.1 / n,
                secs_left: secs.max(SIM_DT),
                source: Source::Loose(e.kind),
            });
        }
        for s in &mut fresh {
            self.next_id = self.next_id.wrapping_add(1);
            s.id = self.next_id;
        }
        self.burning.extend(fresh.iter().cloned());
        fresh
    }
}

impl CallSignal {
    /// Seconds until this call is over; `0` once it is.
    fn secs_from(&self, world: &SimWorld, loose: &[LooseEvent]) -> f32 {
        // Smoke and leaflets of the same call may still be on their way after its shells.
        let trailing = || {
            loose
                .iter()
                .filter(|e| e.team == self.team && (e.x - self.x).hypot(e.z - self.z) < SAME_CALL_M)
                .map(|e| e.secs.max(SIM_DT * 0.5))
                .fold(0.0, f32::max)
        };
        match &self.source {
            Source::Base(id) => world.signal_smokes().iter().find(|s| s.id == *id).map_or(0.0, |s| s.secs_left),
            Source::Rounds(ids) => world
                .grenades
                .iter()
                .filter(|g| ids.contains(&g.id))
                .map(|g| g.fuse_remaining)
                .fold(0.0, f32::max)
                .max(trailing()),
            Source::Barrage(squad) => barrage_secs(world, *squad),
            Source::Strike(id) => world
                .active_directional_strikes()
                .iter()
                .find(|s| s.id == *id)
                .map_or(0.0, |s| s.last_impact_secs - s.elapsed_secs),
            Source::Loiter(id) => {
                world.active_loiter_strikes().iter().find(|l| l.id == *id).map_or(0.0, |l| l.remaining_secs)
            }
            Source::Overwatch { player, name, x_dm, z_dm } => {
                let zone_left = world
                    .overwatch_zones
                    .iter()
                    .filter(|z| {
                        z.player == *player
                            && z.name == *name
                            && (z.x * 10.0).round() as i32 == *x_dm
                            && (z.z * 10.0).round() as i32 == *z_dm
                    })
                    .map(|z| z.ready_in.max(0.0) + z.left.max(0.0))
                    .fold(0.0, f32::max);
                let flying_left = world
                    .grenades
                    .iter()
                    .filter(|g| {
                        g.source_squad.is_none()
                            && g.source_player == *player
                            && g.source_name == *name
                            && (g.target_x - self.x).hypot(g.target_z - self.z) <= 60.0
                    })
                    .map(|g| g.fuse_remaining)
                    .fold(0.0, f32::max);
                zone_left.max(flying_left)
            }
            Source::Loose(_) => trailing(),
            Source::Paratroopers(squad) => world
                .active_paratrooper_drops()
                .iter()
                .find(|d| d.squad_id == *squad)
                .map_or(0.0, |d| d.models.iter().map(|m| m.fall_secs).fold(0.0, f32::max) - d.elapsed_secs),
        }
    }
}

// ---------------------------------------------------------------------------------------
// The canisters
// ---------------------------------------------------------------------------------------

/// Radius (m) of the triangle of three canisters that marks a call.
pub(crate) const SIGNAL_TRIANGLE_M: f32 = 2.4;
/// Seconds between one canister of a call catching and the next (retail 0.2, 0.7, 1.2 s).
const SIGNAL_STAGGER_SECS: f32 = 0.5;
/// Seconds a canister takes to burn out once its call is over.
const SIGNAL_BURN_OUT_SECS: f32 = 2.5;
/// Size (m) of the canister, drawn about twice life size like every small prop.
const CANISTER_LEN_M: f32 = 0.34;
const CANISTER_RADIUS_M: f32 = 0.075;

/// Ground spots of the three canisters round `(cx, cz)`, turned by `turn` (0 to 1 of a full
/// circle) so no two calls look stamped.
pub(crate) fn signal_triangle(cx: f32, cz: f32, turn: f32) -> [(f32, f32); 3] {
    std::array::from_fn(|k| {
        let a = turn * TAU + k as f32 * TAU / 3.0;
        (cx + a.cos() * SIGNAL_TRIANGLE_M, cz + a.sin() * SIGNAL_TRIANGLE_M)
    })
}

/// One smoke canister on the ground.
#[derive(Component, Debug)]
pub(crate) struct SignalCanister {
    pub signal: u32,
    pub tone: SignalTone,
    pub team: u8,
    /// Seconds it has burned; negative while it waits its turn to catch.
    pub age: f32,
    /// Seconds since its call was over.
    pub out: f32,
    /// Where the smoke leaves it, from its root.
    vent: Vec3,
    emit_timer: f32,
    puffs: u32,
}

/// The burning tip of a red flare (child of a [`SignalCanister`]).
#[derive(Component, Debug)]
pub(crate) struct SignalFlare {
    seed: f32,
}

/// A smoke canister: a rolled steel body with a coloured band, a domed top with its vent
/// ring, and a fuze head. Axis on Z, top on `-Z`. Its finishes are vertex colours.
pub(crate) fn signal_canister_mesh(tone: SignalTone) -> Mesh {
    const STEEL: [f32; 3] = [0.36, 0.38, 0.33];
    const BARE: [f32; 3] = [0.62, 0.60, 0.55];
    let band = match tone {
        SignalTone::Red => [0.72, 0.09, 0.07],
        SignalTone::Green => [0.16, 0.46, 0.15],
    };
    let (l, r) = (CANISTER_LEN_M, CANISTER_RADIUS_M);
    let z = |t: f32| (t - 0.5) * l;
    let profile: Vec<(f32, f32, [f32; 3])> = vec![
        (z(0.0), 0.0, BARE),
        (z(0.004), r * 0.2, BARE),
        (z(0.09), r * 0.22, BARE),
        (z(0.092), r * 0.42, band),
        (z(0.12), r * 0.8, band),
        (z(0.15), r * 0.94, band),
        (z(0.17), r, band),
        (z(0.33), r, band),
        (z(0.332), r * 1.035, STEEL),
        (z(0.35), r * 1.035, STEEL),
        (z(0.352), r, STEEL),
        (z(0.6), r, STEEL),
        (z(0.602), r * 1.02, band),
        (z(0.66), r * 1.02, band),
        (z(0.662), r, STEEL),
        (z(0.96), r, STEEL),
        (z(0.965), r * 1.04, STEEL),
        (z(1.0), r * 1.04, STEEL),
    ];
    const SEGMENTS: u32 = 40;
    let outline: Vec<(f32, f32)> = profile.iter().map(|p| (p.0, p.1)).collect();
    let mut mesh = munition_meshes::lathe_mesh(&outline, SEGMENTS);
    let linear = |c: [f32; 3]| Color::srgb(c[0], c[1], c[2]).to_linear().to_f32_array();
    let mut colors: Vec<[f32; 4]> =
        profile.iter().flat_map(|p| std::iter::repeat_n(linear(p.2), SEGMENTS as usize + 1)).collect();
    colors.resize(mesh.count_vertices(), linear(STEEL));
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh
}

fn light_canister(commands: &mut Commands, shared: &SharedAssets, signal: &CallSignal, at: Vec3, k: usize, seed: f32) {
    // It lies where it was thrown, top a little up out of the grass.
    let turn = Quat::from_rotation_y(seed * TAU) * Quat::from_rotation_x(0.22);
    let top = turn * Vec3::new(0.0, 0.0, -CANISTER_LEN_M * 0.5);
    let lift = Vec3::Y * (CANISTER_RADIUS_M + 0.02);
    let root = commands
        .spawn((
            Transform::from_translation(at),
            Visibility::Inherited,
            SignalCanister {
                signal: signal.id,
                tone: signal.tone,
                team: signal.team,
                age: -(k as f32) * SIGNAL_STAGGER_SECS,
                out: 0.0,
                vent: top + lift,
                emit_timer: 0.0,
                puffs: 0,
            },
            MapScopedEntity,
        ))
        .id();
    let mesh = match signal.tone {
        SignalTone::Red => &shared.signal_canister_meshes[0],
        SignalTone::Green => &shared.signal_canister_meshes[1],
    };
    let body = commands
        .spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(shared.mat_artillery_shell.clone()),
            Transform::from_translation(lift).with_rotation(turn),
        ))
        .id();
    commands.entity(root).add_child(body);
    if signal.tone == SignalTone::Red {
        let flare = commands
            .spawn((
                Mesh3d(shared.vfx_sphere_mesh.clone()),
                MeshMaterial3d(shared.mat_flare_core.clone()),
                Transform::from_translation(top + lift).with_scale(Vec3::ZERO),
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
                PointLight {
                    color: Color::srgb(1.0, 0.2, 0.12),
                    intensity: 0.0,
                    range: 13.0,
                    shadow_maps_enabled: false,
                    ..default()
                },
                SignalFlare { seed },
            ))
            .id();
        commands.entity(root).add_child(flare);
    }
}

/// Luminous power (lm) of a red flare.
const FLARE_LUMENS: f32 = 70_000.0;

/// How hard a canister smokes `age` seconds after it caught, `out` seconds after its call
/// ended: a pop, then steady, then guttering out.
pub(crate) fn canister_strength(age: f32, out: f32) -> f32 {
    if age < 0.0 {
        return 0.0;
    }
    let catch = 0.55 + 0.45 * (age / 0.8).min(1.0);
    catch * (1.0 - out / SIGNAL_BURN_OUT_SECS).clamp(0.0, 1.0)
}

/// One puff of a canister's plume: every fourth a pale wisp that climbs highest, every fifth
/// a dark one low at the canister, the rest the body of the smoke. Retail layers the same
/// three.
fn plume_puff(tone: SignalTone, k: u32, strength: f32, r: [f32; 4]) -> PuffSpec {
    let wind = Vec3::new(0.75, 0.0, 0.42);
    let jitter = Vec3::new(r[0] - 0.5, 0.0, r[1] - 0.5) * 0.7;
    let (body, dark, pale) = match tone {
        SignalTone::Red => (SmokeTone::RedFlare, SmokeTone::RedFlareDark, SmokeTone::RedFlarePale),
        SignalTone::Green => (SmokeTone::GreenFlare, SmokeTone::GreenFlare, SmokeTone::GreenFlare),
    };
    let spec = if k % 5 == 4 {
        PuffSpec::new(dark, 2.2 + 0.8 * r[2], 0.4, 1.9 + 0.5 * r[3]).vel(wind * 0.6 + jitter + Vec3::Y * 1.7)
    } else if k % 4 == 3 {
        PuffSpec::new(pale, 5.0 + 1.5 * r[2], 0.45, 4.4 + 1.2 * r[3]).vel(wind * 1.2 + jitter + Vec3::Y * (3.2 + r[2]))
    } else {
        PuffSpec::new(body, 4.2 + 1.4 * r[2], 0.5, 3.6 + 1.2 * r[3]).vel(wind + jitter + Vec3::Y * (2.5 + r[2]))
    };
    spec.buoyancy(0.35)
        .drag(0.18)
        .opacity(strength.clamp(0.0, 1.0))
        .fade_in(0.1)
        .turbulence(0.5)
        .spin((r[1] - 0.5) * 0.9)
}

/// Lights three canisters for every fresh call and burns them until it is over.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_call_signals(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut vfx: ResMut<CombatVfxState>,
    mut signals: ResMut<CallSignals>,
    mut canisters: Query<(Entity, &mut SignalCanister, &Transform, &mut Visibility), Without<SignalFlare>>,
    mut flares: Query<(&ChildOf, &SignalFlare, &mut Transform, &mut PointLight), Without<SignalCanister>>,
    mut sfx: Option<ResMut<Messages<GameSfx>>>,
) {
    let world = &sim.world;
    let viewer = pov_team(sim.fog_pov);
    // A paused match holds its smoke; it does not burn on.
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.06) };
    for call in signals.update(world) {
        let turn = vfx.next_f32();
        for (k, (x, z)) in signal_triangle(call.x, call.z, turn).into_iter().enumerate() {
            let at = Vec3::new(x, world.surface_at(x, z), z);
            light_canister(&mut commands, &shared, &call, at, k, vfx.next_f32());
        }
        if let Some(sfx) = sfx.as_deref_mut()
            && projectile_seen(world, viewer, call.team, call.x, call.z)
        {
            sfx.write(GameSfx::SignalSmoke {
                x: call.x,
                z: call.z,
                flare: call.tone == SignalTone::Red,
                secs: call.secs_left,
            });
        }
    }
    let burning: HashSet<u32> = signals.burning.iter().map(|s| s.id).collect();
    for (ent, mut can, tf, mut vis) in &mut canisters {
        can.age += dt;
        if !burning.contains(&can.signal) {
            can.out += dt;
            // The world it was lit in is gone: so is the canister.
            if can.out >= SIGNAL_BURN_OUT_SECS || world.tick < 2 {
                commands.entity(ent).despawn();
                continue;
            }
        }
        // The enemy's signal in the fog tells nobody anything.
        let seen = projectile_seen(world, viewer, can.team, tf.translation.x, tf.translation.z);
        vis.set_if_neq(if seen { Visibility::Inherited } else { Visibility::Hidden });
        let strength = canister_strength(can.age, can.out);
        if strength <= 0.0 || dt <= 0.0 {
            continue;
        }
        can.emit_timer -= dt;
        if can.emit_timer > 0.0 {
            continue;
        }
        // It pops with a quick cough of smoke, then settles to a steady pour.
        can.emit_timer = if can.age < 0.5 { 0.06 } else { 0.12 + 0.05 * vfx.next_f32() };
        can.puffs += 1;
        if !seen {
            continue;
        }
        let r = [vfx.next_f32(), vfx.next_f32(), vfx.next_f32(), vfx.next_f32()];
        let spec = plume_puff(can.tone, can.puffs, strength, r);
        spawn_volumetric_puff(&mut commands, &shared, tf.translation + can.vent + Vec3::Y * 0.12, spec, vfx.next_f32());
    }
    // The flare itself spits and flickers under its smoke.
    let now = time.elapsed_secs();
    for (parent, flare, mut tf, mut light) in &mut flares {
        let strength = canisters.get(parent.parent()).map_or(0.0, |(_, c, _, _)| canister_strength(c.age, c.out));
        let p = flare.seed * 40.0;
        let flicker = 0.8 + 0.2 * (now * 23.0 + p).sin() * (now * 14.3 + p * 1.7).cos() + 0.08 * (now * 61.0 + p).sin();
        tf.scale = Vec3::splat(0.17 * strength * flicker);
        light.intensity = FLARE_LUMENS * strength * flicker;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FogPov;
    use poz2_sim::{GrenadePayload, SquadRole};

    fn world() -> SimWorld {
        SimWorld::from_map(crate::fog::tests::flat_map(), 7)
    }

    fn round(id: u32, player: u8, name: &str, at: (f32, f32), fuse: f32) -> ActiveGrenade {
        ActiveGrenade {
            id,
            owner_team: player,
            start_x: at.0 - 20.0,
            start_z: at.1,
            target_x: at.0,
            target_z: at.1,
            fuse_total: fuse,
            fuse_remaining: fuse,
            payload: GrenadePayload::Shell { radius_dm: 60, damage: 160 },
            source_player: player,
            source_name: name.to_string(),
            source_role: SquadRole::LineInfantry,
            source_mortar: true,
            source_squad: None,
        }
    }

    #[test]
    fn a_barrage_is_one_red_signal_until_its_last_shell_lands() {
        let mut w = world();
        w.tick = 10;
        for k in 0..5 {
            w.grenades.push(round(k, 0, "Sector Artillery", (30.0 + k as f32 * 3.0, 8.0), 5.0 + k as f32));
        }
        let mut s = CallSignals::default();
        let fresh = s.update(&w);
        assert_eq!(fresh.len(), 1, "{fresh:?}");
        assert_eq!((fresh[0].tone, fresh[0].team), (SignalTone::Red, 0));
        assert!((fresh[0].x - 36.0).abs() < 0.01 && (fresh[0].z - 8.0).abs() < 0.01);
        assert_eq!(fresh[0].secs_left, 9.0, "until the last shell");
        assert!(s.update(&w).is_empty(), "lit once");
        // Four are down, one still flies: the same signal burns on where it was lit.
        w.grenades.retain(|g| g.id == 4);
        w.grenades[0].fuse_remaining = 1.0;
        assert!(s.update(&w).is_empty());
        assert_eq!((s.burning.len(), s.burning[0].x, s.burning[0].secs_left), (1, 36.0, 1.0));
        w.grenades.clear();
        s.update(&w);
        assert!(s.burning.is_empty(), "over");
    }

    /// A second call on the same spot seconds after the first used to get no flare.
    #[test]
    fn every_call_gets_its_own_signal() {
        let mut w = world();
        let mut s = CallSignals::default();
        w.grenades.push(round(1, 0, "Precision Barrage", (0.0, 0.0), 6.0));
        w.grenades.push(round(2, 1, "Precision Barrage", (4.0, 0.0), 6.0));
        w.grenades.push(round(3, 0, "Precision Barrage", (90.0, 0.0), 6.0));
        assert_eq!(s.update(&w).len(), 3, "another player's and a distant one are their own");
        w.tick += 8;
        w.grenades.push(round(4, 0, "Precision Barrage", (1.0, 1.0), 6.0));
        assert_eq!(s.update(&w).len(), 1, "called again on the same spot");
        assert_eq!(s.burning.len(), 4);
        // A plane's rounds appear a moment before they hit: its strike is marked, not they.
        w.grenades.push(round(5, 0, "Strategic Bombing", (200.0, 0.0), 0.12));
        assert!(s.update(&w).is_empty());
        // The world starts over: nothing is left burning.
        w.tick = 0;
        w.grenades.clear();
        s.update(&w);
        assert!(s.burning.is_empty());
    }

    /// Assault Artillery scatters its shells over 90 m and was marked twice, off to both
    /// sides of the point it was called on.
    #[test]
    fn a_wide_barrage_is_marked_once_in_its_middle() {
        let mut w = world();
        for k in 0..24u32 {
            // Two arcs either side of the aim, the far shells first.
            let a = (k * 7 % 24) as f32 / 24.0 * TAU;
            w.grenades.push(round(k, 0, "Assault Artillery", (10.0 + 44.0 * a.sin(), 12.0 + 44.0 * a.cos()), 6.0));
        }
        let fresh = CallSignals::default().update(&w);
        assert_eq!(fresh.len(), 1, "{fresh:?}");
        assert!((fresh[0].x - 10.0).hypot(fresh[0].z - 12.0) < 0.5, "at {}, {}", fresh[0].x, fresh[0].z);
    }

    /// Smoke that comes with a barrage does not light a green signal over its red one.
    #[test]
    fn a_mixed_call_burns_one_colour() {
        let mut w = world();
        let screen = |x: f32, secs: f32| poz2_sim::commanders::offmap_screens::PendingScreenShell {
            x,
            z: 0.0,
            secs,
            kind: OffmapScreen::Smoke,
            team: 0,
            player: 0,
            source_name: "Assault Artillery".into(),
        };
        w.grenades.push(round(1, 0, "Assault Artillery", (0.0, 0.0), 4.0));
        w.m50.pending_screens = vec![screen(5.0, 9.0)];
        let mut s = CallSignals::default();
        let fresh = s.update(&w);
        assert_eq!(fresh.iter().map(|f| f.tone).collect::<Vec<_>>(), [SignalTone::Red]);
        // The shells are down, the smoke is not: still the one signal.
        w.grenades.clear();
        assert!(s.update(&w).is_empty());
        assert_eq!((s.burning.len(), s.burning[0].secs_left), (1, 9.0));
        // A smoke barrage alone is green, phosphorus red.
        let mut w = world();
        let mut wp = screen(120.0, 5.0);
        wp.kind = OffmapScreen::WhitePhosphorus;
        w.m50.pending_screens = vec![screen(0.0, 5.0), screen(6.0, 7.0), wp];
        let mut s = CallSignals::default();
        let mut tones: Vec<(SignalTone, f32)> = s.update(&w).iter().map(|f| (f.tone, f.secs_left)).collect();
        tones.sort_by(|a, b| b.1.total_cmp(&a.1));
        assert_eq!(tones, [(SignalTone::Green, 7.0), (SignalTone::Red, 5.0)]);
    }

    /// A call pops its smoke once and where it is lit, with a flare for a strike and without
    /// one for a smoke screen. The enemy's in the fog is not heard.
    #[test]
    fn m85_a_call_is_heard_popping_its_smoke() {
        let popped = |w: &SimWorld, pov: FogPov| {
            let mut world = World::new();
            world.insert_resource(crate::m21_render_clarity_tests::sim_with(w.clone(), pov));
            world.insert_resource(SharedAssets::default());
            world.insert_resource(CombatVfxState::default());
            world.insert_resource(CallSignals::default());
            world.insert_resource(Time::<()>::default());
            world.insert_resource(Messages::<GameSfx>::default());
            let mut each = Schedule::default();
            each.add_systems(sync_call_signals);
            for _ in 0..3 {
                each.run(&mut world);
            }
            assert_eq!(world.query::<&SignalCanister>().iter(&world).count(), 3, "three canisters mark the call");
            let mut sounds = world.resource_mut::<Messages<GameSfx>>();
            sounds
                .drain()
                .map(|s| match s {
                    GameSfx::SignalSmoke { x, z, flare, secs } => (x, z, flare, secs),
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let mut strike = world();
        strike.tick = 10;
        strike.grenades = vec![round(1, 0, "Sector Artillery", (6.0, 8.0), 5.0), round(2, 0, "Sector Artillery", (10.0, 8.0), 9.0)];
        assert_eq!(popped(&strike, FogPov::ObserverAll), [(8.0, 8.0, true, 9.0)]);
        assert_eq!(popped(&strike, FogPov::Team0Blue).len(), 1, "its own side hears it");
        assert!(!projectile_seen(&strike, Some(1), 0, 8.0, 8.0), "the enemy does not see that far");
        assert_eq!(popped(&strike, FogPov::Team1Red), [], "nor does it hear it");

        let mut screen = world();
        screen.tick = 10;
        screen.m50.pending_screens = vec![poz2_sim::commanders::offmap_screens::PendingScreenShell {
            x: 20.0,
            z: 0.0,
            secs: 7.0,
            kind: OffmapScreen::Smoke,
            team: 0,
            player: 0,
            source_name: "Smoke Barrage".into(),
        }];
        assert_eq!(popped(&screen, FogPov::ObserverAll), [(20.0, 0.0, false, 7.0)]);
    }

    #[test]
    fn a_call_is_marked_by_a_triangle_of_three_canisters() {
        let pts = signal_triangle(5.0, 7.0, 0.13);
        for (x, z) in pts {
            assert!(((x - 5.0).hypot(z - 7.0) - SIGNAL_TRIANGLE_M).abs() < 1.0e-4);
        }
        let side = |i: usize, j: usize| (pts[i].0 - pts[j].0).hypot(pts[i].1 - pts[j].1);
        assert!((side(0, 1) - side(1, 2)).abs() < 1.0e-3 && (side(1, 2) - side(2, 0)).abs() < 1.0e-3);
    }

    #[test]
    fn a_canister_catches_burns_steadily_and_gutters_out() {
        assert_eq!(canister_strength(-0.4, 0.0), 0.0, "waiting its turn");
        assert!(canister_strength(0.05, 0.0) > 0.5, "smokes from the first frame");
        for age in [1.0, 10.0, 60.0] {
            assert_eq!(canister_strength(age, 0.0), 1.0, "steady at {age} s, however long the call");
        }
        let mut last = 1.0;
        for k in 1..=10 {
            let s = canister_strength(30.0, SIGNAL_BURN_OUT_SECS * k as f32 / 10.0);
            assert!(s < last);
            last = s;
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn the_canister_is_a_smooth_coloured_can() {
        for tone in [SignalTone::Red, SignalTone::Green] {
            let mesh = signal_canister_mesh(tone);
            let n = mesh.count_vertices();
            assert!(n > 700, "{n} vertices");
            let Some(bevy::mesh::VertexAttributeValues::Float32x4(c)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else {
                panic!("vertex colours");
            };
            assert_eq!(c.len(), n);
            let strong = |k: usize, other: usize| c.iter().any(|v| v[k] > 4.0 * v[other]);
            match tone {
                SignalTone::Red => assert!(strong(0, 1), "a red band"),
                SignalTone::Green => assert!(strong(1, 0), "a green band"),
            }
        }
    }
}
