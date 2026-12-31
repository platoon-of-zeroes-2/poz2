//! The battlefield after its world jumped to another moment of the match, by a replay seek,
//! Resume Live or a resync, and the clock its effects run on while a replay plays at another
//! speed.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use super::*;
use crate::building_wear::Unworn;
use crate::house_walls::HouseWallMaterial;

pub(crate) struct BattlefieldJumpPlugin;

impl Plugin for BattlefieldJumpPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldJump>()
            .init_resource::<BattlePace>()
            .init_resource::<RazedProps>()
            .add_systems(PreUpdate, keep_battle_time)
            .add_systems(
                Update,
                keep_razed_props
                    .after(update_fog_shroud)
                    .before(sync_buildings_and_destruction)
                    .run_if(menu_scene::battlefield_is_shown),
            )
            .add_systems(PostUpdate, clear_effects_after_jump.before(bevy::transform::TransformSystems::Propagate));
    }
}

/// How often the world jumped. Between two ticks that follow each other what is new on the
/// battlefield has just happened, with its burst of debris; after a jump it was there already.
#[derive(Resource, Default)]
pub(crate) struct WorldJump(u32);

/// The world has just jumped: the systems of this frame put up what stands and lies there now,
/// without the bursts, and take away the rest.
pub(crate) fn world_jumped(commands: &mut Commands) {
    commands.queue(|world: &mut World| world.get_resource_or_init::<WorldJump>().0 += 1);
}

/// Another match begins: nothing of the last one is owed to it.
pub(crate) fn new_battlefield(commands: &mut Commands) {
    commands.insert_resource(RazedProps::default());
    world_jumped(commands);
}

/// Whether the world jumped since this system last asked.
#[derive(SystemParam)]
pub(crate) struct Jumped<'w, 's> {
    jump: Option<Res<'w, WorldJump>>,
    seen: Local<'s, u32>,
}

impl Jumped<'_, '_> {
    pub(crate) fn take(&mut self) -> bool {
        let now = self.jump.as_deref().map_or(0, |j| j.0);
        std::mem::replace(&mut *self.seen, now) != now
    }
}

// ---------------------------------------------------------------------------------------
// The clock.
// ---------------------------------------------------------------------------------------

/// The longest step an effect takes in one frame (s): at 8x a slow frame would throw the
/// springs and the drag of its particles off.
const LONGEST_STEP_SECS: f32 = 0.25;

/// How fast the battle on screen runs, and how long it has run.
#[derive(Resource)]
pub(crate) struct BattlePace {
    speed: f32,
    now: f64,
}

impl Default for BattlePace {
    fn default() -> Self {
        Self { speed: 1.0, now: 0.0 }
    }
}

/// How fast a replay runs: its speed, and not at all while it is paused. A live match's
/// effects run on the wall clock.
fn replay_speed(replay: Option<&lobby::ReplayPlaybackState>, held: bool) -> f32 {
    match replay.filter(|r| r.active) {
        Some(r) if r.paused || held => 0.0,
        Some(r) => r.speed_multiplier(),
        None => 1.0,
    }
}

fn keep_battle_time(
    time: Res<Time>,
    sim: Option<Res<SimResource>>,
    replay: Option<Res<lobby::ReplayPlaybackState>>,
    mut pace: ResMut<BattlePace>,
) {
    pace.speed = replay_speed(replay.as_deref(), sim.is_some_and(|sim| sim.paused));
    pace.now += f64::from(time.delta_secs() * pace.speed);
}

/// The time of what moves on the battlefield: the wall clock, sped up, slowed down and stopped
/// with the replay.
#[derive(SystemParam)]
pub(crate) struct BattleTime<'w> {
    time: Res<'w, Time>,
    pace: Option<Res<'w, BattlePace>>,
}

impl BattleTime<'_> {
    /// Seconds this frame moves the battle on; a frame longer than `longest` counts as that.
    pub(crate) fn frame_secs(&self, longest: f32) -> f32 {
        let speed = self.pace.as_deref().map_or(1.0, |p| p.speed);
        let secs = self.wall_secs(longest) * speed;
        if speed > 1.0 { secs.min(LONGEST_STEP_SECS.max(longest)) } else { secs }
    }

    /// The same for what already follows the pace of the match by itself.
    pub(crate) fn wall_secs(&self, longest: f32) -> f32 {
        self.time.delta_secs().clamp(0.0, longest)
    }

    pub(crate) fn elapsed_secs(&self) -> f32 {
        self.pace.as_deref().map_or_else(|| self.time.elapsed_secs(), |p| p.now as f32)
    }
}

// ---------------------------------------------------------------------------------------
// What a jump leaves behind.
// ---------------------------------------------------------------------------------------

/// Everything that is over a moment after it began: what is in the air, burning out, tipping
/// over or sinking away.
type PassingEffects = Or<(
    Or<(
        With<DebrisChunk>,
        With<CombatVfxParticle>,
        With<VolumetricPuff>,
        With<RubbleDustPuff>,
        With<armor_strike_fx::ArmorFx>,
        With<TracerRound>,
        With<ShellCasing>,
        With<GlassShard>,
    )>,
    Or<(
        With<battle_fx::ExplosionFxSprite>,
        With<battle_fx::BuildingFireSprite>,
        With<battle_fx::TankFireLight>,
        With<battle_fx::StrikeOrdnanceFlight>,
        With<handheld_at::AtRoundInFlight>,
        With<leaflets::Leaflet>,
        With<fallen_soldiers::BloodPool>,
    )>,
    Or<(With<CrushingProp>, With<falling_trees::FallingTree>, With<wreck_break_up::BrokenWreck>)>,
)>;

/// At the end of a frame the world jumped in: what the old moment left in the air goes, and so
/// does whatever this frame's systems threw up over the difference.
fn clear_effects_after_jump(
    mut commands: Commands,
    mut jumped: Jumped,
    passing: Query<Entity, PassingEffects>,
    mut vfx: Option<ResMut<CombatVfxState>>,
    mut shake: Option<ResMut<battle_fx::CameraShake>>,
    mut hulls: Option<ResMut<wreck_run_out::LastHulls>>,
) {
    if !jumped.take() {
        return;
    }
    for ent in &passing {
        commands.entity(ent).try_despawn();
    }
    if let Some(vfx) = vfx.as_deref_mut() {
        for mark in vfx.burn_marks.drain(..) {
            commands.entity(mark).try_despawn();
        }
    }
    if let Some(shake) = shake.as_deref_mut() {
        shake.trauma = 0.0;
        shake.pending.clear();
    }
    // A hull drawn before the jump is none that a wreck after it rolled out of.
    if let Some(hulls) = hulls.as_deref_mut() {
        *hulls = wreck_run_out::LastHulls::default();
    }
}

/// One part of a map prop, as it was put down.
struct PropPart {
    mesh: Mesh3d,
    at: Transform,
    plain: Option<Handle<StandardMaterial>>,
    wall: Option<Handle<HouseWallMaterial>>,
    shadowless: bool,
}

/// The map props that fell while a replay plays, to put them up again when it is wound back.
#[derive(Resource, Default)]
pub(crate) struct RazedProps(HashMap<u32, Vec<PropPart>>);

/// Note the props that have just fallen, before anything takes them down, and put up those
/// that a jump back found standing.
#[allow(clippy::type_complexity)]
pub(crate) fn keep_razed_props(
    mut commands: Commands,
    sim: Res<SimResource>,
    replay: Option<Res<lobby::ReplayPlaybackState>>,
    mut razed: ResMut<RazedProps>,
    mut jumped: Jumped,
    mut looked: Local<Option<(u64, usize)>>,
    parts: Query<(
        Entity,
        &MapPropVisual,
        &Mesh3d,
        &Transform,
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&Unworn<StandardMaterial>>,
        Option<&MeshMaterial3d<HouseWallMaterial>>,
        Option<&Unworn<HouseWallMaterial>>,
        Has<NotShadowCaster>,
    )>,
) {
    let down = &sim.world.destroyed_props;
    let jumped = jumped.take();
    if jumped && !razed.0.is_empty() {
        let standing: HashMap<u32, Vec<PropPart>> = razed.0.extract_if(|id, _| !down.contains(id)).collect();
        // Trunk and crown may still be on their way down.
        for (ent, prop, ..) in &parts {
            if standing.contains_key(&prop.entity_id) {
                commands.entity(ent).despawn();
            }
        }
        for (entity_id, parts) in standing {
            for part in parts {
                let mut up = commands.spawn((part.mesh, part.at, MapPropVisual { entity_id }));
                if let Some(plain) = part.plain {
                    up.insert(MeshMaterial3d(plain));
                }
                if let Some(wall) = part.wall {
                    up.insert(MeshMaterial3d(wall));
                }
                if part.shadowless {
                    up.insert(NotShadowCaster);
                }
            }
        }
    }
    if replay.is_none_or(|r| !r.active) {
        razed.0.clear();
        *looked = None;
        return;
    }
    // Props fall only when the world steps.
    if !jumped && *looked == Some((sim.world.tick, down.len())) {
        return;
    }
    *looked = Some((sim.world.tick, down.len()));
    let mut fallen: HashMap<u32, Vec<PropPart>> = HashMap::new();
    for (_, prop, mesh, at, plain, whole_plain, wall, whole_wall, shadowless) in &parts {
        if !down.contains(&prop.entity_id) || razed.0.contains_key(&prop.entity_id) {
            continue;
        }
        fallen.entry(prop.entity_id).or_default().push(PropPart {
            mesh: mesh.clone(),
            at: *at,
            plain: plain.map(|on| whole_plain.map_or(&on.0, Unworn::whole).clone()),
            wall: wall.map(|on| whole_wall.map_or(&on.0, Unworn::whole).clone()),
            shadowless,
        });
    }
    razed.0.extend(fallen);
}

#[cfg(test)]
#[path = "battlefield_jump_tests.rs"]
mod tests;
