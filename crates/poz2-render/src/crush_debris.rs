//! What flies off a crushed fence, hedge, wreck or wire (BUG-291), and the badge over a squad
//! that is cutting wire (BUG-287).

use crate::ice_surface::SurfaceHeight;
use super::*;
use poz2_sim::vehicles::vehicle_crush::{CrushEvent, CrushKind, WIRE_CUT_SECS};

/// `CUT 45%` over a squad that is cutting barbed wire (BUG-287).
pub(crate) fn wire_cut_badge(world: &SimWorld, squad_id: SquadId) -> Option<String> {
    let job = world.m70.wire_cuts.get(&squad_id).filter(|j| j.cutting)?;
    let pct = (job.progress_secs / WIRE_CUT_SECS * 100.0).clamp(0.0, 100.0);
    Some(format!("CUT {pct:.0}%"))
}

/// What a burst throws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CrushChips {
    /// Planks and splinters.
    Splinters,
    /// Brick and stone.
    Masonry,
    /// Earth and roots, with splinters among them.
    Hedge,
    /// Sacks and spilled earth.
    Earth,
    /// Posts and bits of wire.
    Wire,
    /// Armour plate.
    Plate,
}

/// Debris and dust of one crush.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CrushBurst {
    pub chips: CrushChips,
    pub count: u32,
    /// Outward and upward speed (m/s).
    pub speed: f32,
    pub up: f32,
    /// Chunk size next to the stock debris mesh.
    pub size: f32,
    /// Height (m) the pieces break off at.
    pub height: f32,
    pub puffs: u32,
}

/// The burst of crush event `e`. `None` for a tree: it topples whole, with its own chips
/// and dust where the trunk lands.
pub(crate) fn crush_burst(world: &SimWorld, e: &CrushEvent) -> Option<CrushBurst> {
    use CrushChips as C;
    let b = |chips, count, speed, up, size, height, puffs| CrushBurst { chips, count, speed, up, size, height, puffs };
    Some(match e.kind {
        CrushKind::Hedgerow => b(C::Hedge, 14, 5.5, 4.8, 0.75, 1.0, 5),
        CrushKind::Sandbags => b(C::Earth, 9, 4.0, 2.8, 0.7, 0.5, 4),
        CrushKind::BarbedWire => b(C::Wire, 8, 4.5, 3.2, 0.35, 0.5, 2),
        // Cut strands drop where they hung; nothing rams them.
        CrushKind::WireCut => b(C::Wire, 5, 1.4, 1.6, 0.3, 0.6, 1),
        CrushKind::Wreck => b(C::Plate, 16, 5.4, 5.0, 1.1, 0.9, 7),
        CrushKind::MapProp | CrushKind::SolidProp => {
            let ebp = crushed_prop_name(world, e.source_id).unwrap_or_default();
            if poz2_sim::vehicles::vehicle_crush::is_map_barbed_wire(ebp) {
                return Some(b(C::Wire, 8, 4.5, 3.2, 0.35, 0.5, 2));
            }
            match prop_crush_kind(ebp) {
                PropCrushKind::Tree => return None,
                PropCrushKind::Masonry => b(C::Masonry, 11, 6.0, 4.4, 0.8, 0.8, 5),
                PropCrushKind::Wood => b(C::Splinters, 9, 5.2, 3.8, 0.5, 0.7, 3),
            }
        }
    })
}

fn crushed_prop_name(world: &SimWorld, id: u32) -> Option<&str> {
    world.map().placed_entities.iter().find(|p| p.id == id).map(|p| p.ebp_name.as_str())
}

/// Map props a hull or a wire cutter broke just now that burst and are gone, instead of
/// tipping over: everything but trees.
pub(crate) fn shattered_props(world: &SimWorld) -> HashSet<u32> {
    world
        .m70
        .crush_events
        .iter()
        .filter(|e| !matches!(e.kind, CrushKind::Wreck | CrushKind::Sandbags | CrushKind::BarbedWire))
        .filter(|e| crush_burst(world, e).is_some())
        .map(|e| e.source_id)
        .collect()
}

/// Whether wreck `id` went under a hull (its burst comes from the crush event) and was not
/// blown up or salvaged.
pub(crate) fn wreck_was_crushed(world: &SimWorld, id: u32) -> bool {
    world.m70.crush_events.iter().any(|e| e.kind == CrushKind::Wreck && e.source_id == id)
}

/// Whether the viewer sees the crush: his team did it, or looks at the spot.
fn crush_seen(world: &SimWorld, pov: FogPov, e: &CrushEvent) -> bool {
    pov_team(pov).is_none_or(|team| {
        world.squads.get(&e.by).is_some_and(|s| s.team == team) || world.is_point_revealed_to_team(team, e.x, e.z)
    })
}

/// How far the crush events have been drawn.
#[derive(Debug, Default)]
pub(crate) struct CrushCursor {
    started: bool,
    last_id: u64,
    last_tick: u64,
}

impl CrushCursor {
    /// The events that happened since the last call. A world that just appeared (a fresh
    /// map, a replay seek, a resync) only catches up.
    fn take_new<'a>(&mut self, world: &'a SimWorld) -> &'a [CrushEvent] {
        let events = world.m70.crush_events.as_slice();
        let next = world.m70.next_crush_id;
        let jumped = next < self.last_id || world.tick < self.last_tick;
        let fresh = if !self.started || jumped {
            &[]
        } else {
            &events[events.partition_point(|e| e.id <= self.last_id)..]
        };
        (self.started, self.last_id, self.last_tick) = (true, next, world.tick);
        fresh
    }
}

/// Throw one burst of chips and dust for each thing a hull crushed or an engineer cut
/// (BUG-291), along the way the hull drove.
pub(crate) fn sync_crush_bursts(
    mut commands: Commands,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    (pieces, hot, options): (
        Option<Res<tank_wrecks::WreckPieces>>,
        Option<Res<armor_strike_fx::HotFxAssets>>,
        Option<Res<GameOptions>>,
    ),
    mut cursor: Local<CrushCursor>,
) {
    let world = &sim.world;
    for e in cursor.take_new(world) {
        if !crush_seen(world, sim.fog_pov, e) {
            continue;
        }
        // M87: a stone wall crumbles by itself (`wall_rubble::crumble_walls`).
        let map_prop = matches!(e.kind, CrushKind::MapProp | CrushKind::SolidProp);
        if map_prop && wall_rubble::wall_of(world, None, e.source_id).is_some() {
            continue;
        }
        if let Some(burst) = crush_burst(world, e) {
            spawn_crush_burst(&mut commands, &shared, pieces.as_deref(), world, e, burst);
            if let Some(hot) = hot.as_deref().filter(|_| burst.chips == CrushChips::Plate) {
                let sparks = match battle_fx::quality_of(options.as_deref()) {
                    graphics_presets::GraphicsQuality::UltraLow => 4,
                    graphics_presets::GraphicsQuality::Low => 8,
                    graphics_presets::GraphicsQuality::Medium => 16,
                    graphics_presets::GraphicsQuality::High => 28,
                };
                let at = Vec3::new(e.x, world.surface_at(e.x, e.z), e.z);
                let along = Vec3::new(e.yaw.sin(), 0.0, e.yaw.cos());
                armor_strike_fx::scrape_sparks(&mut commands, &shared, hot, at, along, sparks, e.source_id ^ e.id as u32);
            }
        }
    }
}

/// The part of a tank that flies as chip `k` of a crushed wreck; `None`: a shard of plate.
fn scrap_piece(k: u32) -> Option<tank_wrecks::WreckPiece> {
    use tank_wrecks::WreckPiece as P;
    [Some(P::Plate), None, Some(P::RoadWheel), None, Some(P::HatchLid), None, Some(P::Plate), Some(P::Can)][k as usize % 8]
}

/// The army whose hull `e` broke, for the paint on its scrap.
fn wreck_faction(world: &SimWorld, e: &CrushEvent) -> Faction {
    world.last_crushed_wrecks.iter().find(|w| w.id == e.source_id).map_or(Faction::Wehrmacht, |w| w.faction)
}

fn spawn_crush_burst(
    commands: &mut Commands,
    shared: &SharedAssets,
    pieces: Option<&tank_wrecks::WreckPieces>,
    world: &SimWorld,
    e: &CrushEvent,
    b: CrushBurst,
) {
    let at = Vec3::new(e.x, world.surface_at(e.x, e.z), e.z);
    let dir = Vec2::new(e.yaw.sin(), e.yaw.cos());
    let h = (e.id as u32).wrapping_mul(2654435761) ^ e.source_id;
    for (k, vel) in debris_fan_velocities(dir, b.count, h, b.speed, b.up).into_iter().enumerate() {
        let k = k as u32;
        let third = k.is_multiple_of(3);
        let mat = match b.chips {
            CrushChips::Splinters => &shared.mat_debris_wood,
            CrushChips::Masonry if third => &shared.mat_dirt_clod,
            CrushChips::Masonry => &shared.mat_neutral,
            CrushChips::Hedge if third => &shared.mat_debris_wood,
            CrushChips::Hedge | CrushChips::Earth => &shared.mat_dirt_clod,
            CrushChips::Wire if third => &shared.mat_debris_wood,
            CrushChips::Wire | CrushChips::Plate => &shared.mat_tank_wreck,
        };
        // Chips start spread across the width of what broke, not from one point.
        let across = (k as f32 / b.count.max(1) as f32 - 0.5) * 2.4;
        let from = at + Vec3::new(dir.y * across, b.height, -dir.x * across);
        let long = matches!(b.chips, CrushChips::Splinters | CrushChips::Wire);
        let size = b.size * (0.7 + (k % 4) as f32 * 0.2);
        let scale = if long { Vec3::new(size * 0.45, size * 0.45, size * 2.2) } else { Vec3::splat(size) };
        let scrap = (b.chips == CrushChips::Plate)
            .then(|| pieces?.look_of(scrap_piece(k)?, wreck_faction(world, e)))
            .flatten();
        // Scrap is heavy: it lies a while before it is gone, a shard does not.
        let (mesh, mat, scale, rest) = match scrap {
            Some((mesh, paint)) => (mesh, paint, Vec3::splat(1.0 + (k % 3) as f32 * 0.12), 1.6),
            None => (shared.debris_mesh.clone(), mat.clone(), scale, 0.0),
        };
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            Transform::from_translation(from).with_scale(scale),
            DebrisChunk { vel, spin: Vec3::new(4.2 + k as f32, 3.1, 2.7), ttl: 1.5 + (k % 3) as f32 * 0.2 + rest },
            MapScopedEntity,
        ));
    }
    for k in 0..b.puffs {
        let a = k as f32 * TAU / b.puffs as f32 + (h & 7) as f32 * 0.3;
        commands.spawn((
            Mesh3d(shared.puff_mesh.clone()),
            MeshMaterial3d(shared.mat_shell_dust.clone()),
            Transform::from_translation(at + Vec3::Y * 0.4).with_scale(Vec3::splat(0.7)),
            bevy::light::NotShadowCaster,
            BillboardParticle::new(k as f32 * 0.29 + a, 0.6),
            CombatVfxParticle {
                vel: Vec3::new(a.cos() * 1.3 + dir.x * 0.8, 0.8 + (k % 3) as f32 * 0.2, a.sin() * 1.3 + dir.y * 0.8),
                age: 0.0,
                max_age: 1.2,
                start_scale: 0.8,
                end_scale: 3.0,
                gravity: 0.3,
                spin: 0.6,
            },
            MapScopedEntity,
        ));
    }
}
