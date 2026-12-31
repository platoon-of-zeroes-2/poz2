//! What becomes of a tank wreck that is driven over: the hull is pressed flat, a turret still on
//! its ring is knocked off, and what is left sinks into the ground over a few seconds. The scrap,
//! dust and sparks that fly are thrown by [`crate::crush_debris`].

use bevy::prelude::*;

use crate::battlefield_jump::BattleTime;
use crate::ice_surface::SurfaceHeight;
use crate::{MapScopedEntity, SimResource, SimTankWreckVisual, ThrownPart, TurretToss, battle_fx, crush_debris, tank_wrecks};

/// Seconds from the crush until nothing is left.
pub(crate) const BREAK_UP_SECS: f32 = 5.4;
/// The flattened wreck lies this long before it starts to go down.
const SINK_FROM_SECS: f32 = 1.2;
/// Seconds the hull takes to give way.
const CRUMPLE_SECS: f32 = 0.45;
/// How much of its height is left then.
const CRUMPLED: f32 = 0.42;
/// How far everything goes down (m): deeper than a flattened hull or a turret is high.
const SINK_DEPTH_M: f32 = 2.6;
/// How far the hull heels over as it goes (rad).
const HEEL: f32 = 0.10;

/// A turret still on the ring of wreck `wreck_id`, and where it would land knocked off it.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SeatedTurret {
    pub wreck_id: u32,
    pub toss: TurretToss,
}

/// The burnt ground under a wreck.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct WreckScorch {
    pub wreck_id: u32,
}

/// Which part of a broken wreck this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrokenPart {
    Hull,
    /// A turret, a wheel, a length of track.
    Loose,
    Scorch,
}

/// A part of a crushed wreck on its way into the ground.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct BrokenWreck {
    pub part: BrokenPart,
    /// Seconds since the crush.
    pub age: f32,
    size: Vec3,
    heel: Vec3,
}

/// Share of its height a hull still has `age` seconds after it was driven over.
pub(crate) fn crumple(age: f32) -> f32 {
    let left = 1.0 - (age / CRUMPLE_SECS).clamp(0.0, 1.0);
    CRUMPLED + (1.0 - CRUMPLED) * left * left
}

/// How far down it has gone by then, 0 (on the ground) to 1 (out of sight).
pub(crate) fn sunk(age: f32) -> f32 {
    let u = ((age - SINK_FROM_SECS) / (BREAK_UP_SECS - SINK_FROM_SECS)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Hand every hull that was crushed or blown apart where the viewer sees it over to
/// [`sink_broken_wrecks`]. One that went in the fog, or before a jump in a replay, is just gone.
/// Runs before `sync_sim_wrecks_and_craters`, which clears away the rest.
#[allow(clippy::type_complexity)]
pub(crate) fn break_up_wrecks(
    mut commands: Commands,
    sim: Res<SimResource>,
    hulls: Query<(Entity, &SimTankWreckVisual)>,
    turrets: Query<(Entity, &SeatedTurret)>,
    scorches: Query<(Entity, &WreckScorch)>,
    thrown: Query<(Entity, &ThrownPart)>,
    placed: Query<(&Transform, Option<&ChildOf>)>,
) {
    let world = &sim.world;
    let viewer = crate::pov_team(sim.fog_pov);
    for (hull, &SimTankWreckVisual { wreck_id }) in &hulls {
        let broken = crush_debris::wreck_was_crushed(world, wreck_id) || world.last_crushed_wrecks.iter().any(|w| w.id == wreck_id);
        if !broken || world.wrecks.iter().any(|w| w.id == wreck_id) {
            continue;
        }
        let at = on_the_field(&placed, hull);
        let foot = at.translation;
        if !viewer.is_none_or(|v| world.is_point_revealed_to_team(v, foot.x, foot.z)) {
            continue;
        }
        let turn = wreck_id as f32 * 2.4;
        let part = |part, size| BrokenWreck { part, age: 0.0, size, heel: Vec3::new(turn.cos(), 0.0, turn.sin()) };
        commands
            .entity(hull)
            .remove::<(SimTankWreckVisual, tank_wrecks::WreckFire)>()
            .insert(part(BrokenPart::Hull, at.scale));
        for (ent, turret) in turrets.iter().filter(|(_, t)| t.wreck_id == wreck_id) {
            let from = on_the_field(&placed, ent);
            let land = turret.toss.lands_at((foot.x, foot.z));
            let rest = Transform::from_xyz(land.x, world.surface_at(land.x, land.y) + turret.toss.lift, land.y)
                .with_rotation(turret.toss.rot);
            let knocked_off = battle_fx::TurretBlowOff {
                age: 0.0,
                delay: 0.0,
                flight: 0.8,
                peak_m: 0.9,
                from,
                rest,
                axis: turret.toss.axis,
                rides: None,
            };
            commands
                .entity(ent)
                .remove::<ChildOf>()
                .remove::<SeatedTurret>()
                .insert((from, knocked_off, part(BrokenPart::Loose, from.scale), MapScopedEntity));
        }
        for (ent, _) in scorches.iter().filter(|(_, s)| s.wreck_id == wreck_id) {
            let from = on_the_field(&placed, ent);
            commands
                .entity(ent)
                .remove::<ChildOf>()
                .remove::<WreckScorch>()
                .insert((from, part(BrokenPart::Scorch, from.scale), MapScopedEntity));
        }
        for (ent, _) in thrown.iter().filter(|(_, t)| t.wreck_id == wreck_id) {
            let size = on_the_field(&placed, ent).scale;
            commands.entity(ent).remove::<ThrownPart>().insert(part(BrokenPart::Loose, size));
        }
    }
}

/// Where `ent` stands on the battlefield, out of its parents' frames.
fn on_the_field(placed: &Query<(&Transform, Option<&ChildOf>)>, ent: Entity) -> Transform {
    let (mut at, mut up) = placed.get(ent).map_or((Transform::IDENTITY, None), |(tf, p)| (*tf, p.map(|p| p.parent())));
    while let Some((tf, p)) = up.and_then(|e| placed.get(e).ok()) {
        at = *tf * at;
        up = p.map(ChildOf::parent);
    }
    at
}

/// Press the broken hulls flat, let every part of them down into the ground, and clear them away.
pub(crate) fn sink_broken_wrecks(
    mut commands: Commands,
    time: BattleTime,
    mut parts: Query<(Entity, &mut BrokenWreck, &mut Transform)>,
) {
    let dt = time.frame_secs(0.1);
    for (ent, mut wreck, mut tf) in &mut parts {
        let was = sunk(wreck.age);
        wreck.age += dt;
        if wreck.age >= BREAK_UP_SECS {
            commands.entity(ent).despawn();
            continue;
        }
        let now = sunk(wreck.age);
        if wreck.part == BrokenPart::Scorch {
            // It closes over as the ground does.
            tf.scale = wreck.size * Vec3::new(1.0 - now, 1.0, 1.0 - now).max(Vec3::splat(0.001));
            continue;
        }
        // By the difference, on top of a turret's flight.
        tf.translation.y -= SINK_DEPTH_M * (now - was);
        if wreck.part == BrokenPart::Hull {
            tf.scale = wreck.size * Vec3::new(1.0, crumple(wreck.age), 1.0);
            tf.rotation = Quat::from_axis_angle(wreck.heel, HEEL * now);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use poz2_sim::vehicles::vehicle_crush::{CrushEvent, CrushKind};
    use poz2_sim::{Faction, SquadRole, TankWreck};

    use super::*;
    use crate::battlefield_damage_tests::{ecs, wired};
    use crate::{FogPov, UnitArtKind, UnitRenderLibrary, units};

    #[test]
    fn a_crushed_hull_goes_flat_at_once_and_sinks_slowly_over_four_to_six_seconds() {
        assert!((4.0..=6.0).contains(&BREAK_UP_SECS));
        assert_eq!((crumple(0.0), sunk(0.0)), (1.0, 0.0));
        assert!((crumple(0.5) - CRUMPLED).abs() < 1.0e-6 && sunk(1.0) == 0.0, "flat before it goes down");
        assert_eq!(sunk(BREAK_UP_SECS), 1.0);
        let steps: Vec<f32> = (0..=108).map(|i| sunk(i as f32 * 0.05)).collect();
        assert!(steps.is_sorted());
        let fastest = steps.windows(2).map(|w| (w[1] - w[0]) * SINK_DEPTH_M / 0.05).fold(0.0, f32::max);
        assert!((0.4..1.2).contains(&fastest), "{fastest} m/s: slow, not dropped");
        // The tallest hull with a turret on it is about three metres.
        assert!(3.0 * CRUMPLED < SINK_DEPTH_M);
    }

    fn crushed(seen: bool) -> (World, Schedule, TankWreck) {
        let mut w = wired(Faction::Soviet, Faction::Wehrmacht);
        // One whose ammunition did not go up keeps its turret.
        let id = (1..).find(|&id| !tank_wrecks::WreckLook::of(id, None, None).cooked_off).unwrap();
        let wreck = TankWreck {
            id,
            faction: Faction::Wehrmacht,
            role: SquadRole::LightTank,
            display_name: "Ostwind".into(),
            x: 60.0,
            z: 3.0,
            yaw: 0.8,
            retail_squad: "ostwind_squad_mp".into(),
        };
        w.wrecks = vec![wreck.clone()];
        let mut ecs = ecs(w, if seen { FogPov::ObserverAll } else { FogPov::Team0Blue });
        let kind = UnitArtKind::for_retail_squad(wreck.faction.code(), wreck.role, &wreck.retail_squad, &wreck.display_name);
        let shape =
            units::TurretShape { pivot: Vec3::new(0.0, 1.6, 0.2), min: Vec3::new(-1.1, 0.0, -1.2), max: Vec3::new(1.1, 1.0, 1.2) };
        ecs.resource_mut::<UnitRenderLibrary>().turrets.insert(kind, shape);
        let mut frame = Schedule::default();
        frame.add_systems(
            (break_up_wrecks, crate::sync_sim_wrecks_and_craters, sink_broken_wrecks, battle_fx::animate_tank_destruction).chain(),
        );
        frame.run(&mut ecs);
        assert_eq!(ecs.query::<&SeatedTurret>().iter(&ecs).count(), 1);
        let w = &mut ecs.resource_mut::<SimResource>().world;
        w.wrecks.clear();
        w.tick += 1;
        w.m70.next_crush_id += 1;
        let event = CrushEvent {
            id: w.m70.next_crush_id,
            tick: w.tick,
            kind: CrushKind::Wreck,
            x: wreck.x,
            z: wreck.z,
            yaw: 0.0,
            by: 999,
            source_id: wreck.id,
            tier: poz2_map::CrushTier::Medium,
        };
        w.m70.crush_events.push(event);
        (ecs, frame, wreck)
    }

    #[test]
    fn a_wreck_driven_over_loses_its_turret_sinks_out_of_sight_and_is_cleared_away() {
        let (mut ecs, mut frame, wreck) = crushed(true);
        let step = |ecs: &mut World, frame: &mut Schedule| {
            ecs.resource_mut::<Time>().advance_by(Duration::from_millis(50));
            frame.run(ecs);
            let mut q = ecs.query::<(&BrokenWreck, &Transform)>();
            q.iter(ecs).map(|(b, tf)| (b.part, *tf)).collect::<Vec<_>>()
        };
        let hull = |parts: &[(BrokenPart, Transform)]| parts.iter().find(|p| p.0 == BrokenPart::Hull).expect("the hull").1;
        let parts = step(&mut ecs, &mut frame);
        assert_eq!(ecs.query::<&SimTankWreckVisual>().iter(&ecs).count(), 0, "no longer a wreck of the sim's");
        assert_eq!(parts.iter().map(|p| p.0).filter(|p| *p == BrokenPart::Scorch).count(), 1);
        let ground = hull(&parts).translation.y;
        let mut parts = parts;
        for _ in 0..20 {
            parts = step(&mut ecs, &mut frame);
        }
        let flat = hull(&parts);
        assert!(flat.scale.y < 0.5 && (flat.translation.y - ground).abs() < 1.0e-3, "{flat:?}");
        let turret = parts.iter().find(|p| p.0 == BrokenPart::Loose).expect("the turret").1;
        let off = Vec2::new(turret.translation.x - wreck.x, turret.translation.z - wreck.z).length();
        assert!(off > 1.5, "knocked {off} m off the hull");
        for _ in 0..80 {
            parts = step(&mut ecs, &mut frame);
        }
        assert!(ground - hull(&parts).translation.y > 2.4, "under the ground: {:?}", hull(&parts));
        for _ in 0..12 {
            parts = step(&mut ecs, &mut frame);
        }
        assert!(parts.is_empty(), "{} left", parts.len());
    }

    #[test]
    fn a_wreck_crushed_in_the_fog_is_just_gone() {
        let (mut ecs, mut frame, _) = crushed(false);
        frame.run(&mut ecs);
        assert_eq!(ecs.query::<&BrokenWreck>().iter(&ecs).count(), 0);
        assert_eq!(ecs.query::<&SimTankWreckVisual>().iter(&ecs).count(), 0);
    }
}
