//! The ground the off-map guns watch: Anti-Tank Overwatch and Zeroing Artillery.
//!
//! JD: the call gave no sign of how far its guns reach, neither while it was aimed nor while
//! they fired. The circle at the cursor now has the radius the sim's guns look over
//! ([`overwatch_slot_radius`], read by [`crate::gui::doctrine_reticle`]), and the same circle
//! stays on the ground from the order until the guns stop looking.
//!
//! The caller's side and observers see its edge in the caller's colour, with nothing laid over
//! the fight inside. Their enemy, who sees the red smoke of the call anyway, gets a plain red
//! ring: stay out.

use bevy::prelude::*;
use poz2_sim::overwatch_zones::{WatchedGround, retail_overwatch};
use poz2_sim::{PlayerId, SimWorld};

use crate::battle_fx::loiter_sweep_radius;
use crate::ice_surface::SurfaceHeight;
use crate::reticle::{ReticleCanvas, ReticleSprite, ReticleTone};
use crate::{SimResource, draw_terrain_circle, player_color_rgb8, pov_team};

/// The radius (m) the guns of commander slot `slot` will watch, when it calls guns that watch
/// a circle.
pub(crate) fn overwatch_slot_radius(world: &SimWorld, pid: PlayerId, slot: u8) -> Option<f32> {
    let card = world.active_retail_commander(pid)?.doctrine().get(slot as usize).copied()?;
    card.abilities.iter().find_map(|ability| match retail_overwatch(ability, 0)?.ground {
        WatchedGround::Circle(radius) => Some(radius),
        _ => None,
    })
}

/// One circle of watched ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WatchedCircle {
    player: PlayerId,
    team: u8,
    at: Vec2,
    radius: f32,
    /// The guns are laid and fire at what they see; before, they are still being laid.
    ready: bool,
    /// The viewer is the enemy they wait for.
    hostile: bool,
}

/// The circles on the ground now, as `viewer` (`None`: an observer) sees them.
pub(crate) fn watched_circles(world: &SimWorld, viewer: Option<u8>) -> Vec<WatchedCircle> {
    let mut circles: Vec<WatchedCircle> = Vec::new();
    for zone in world.overwatch_zones.iter().filter(|z| z.left > 0.0 && z.sector.is_none()) {
        let Some(radius) = zone.radius() else { continue };
        let circle = WatchedCircle {
            player: zone.player,
            team: zone.team,
            at: Vec2::new(zone.x, zone.z),
            radius,
            ready: zone.ready_in <= 0.0,
            hostile: viewer.is_some_and(|team| team != zone.team),
        };
        // A call with several kinds of gun posts one zone each on the same ground.
        if !circles.iter().any(|c| (c.player, c.at, c.radius) == (circle.player, circle.at, circle.radius)) {
            circles.push(circle);
        }
    }
    circles
}

/// Draw the watched circles, from the order to the last second of the watch.
pub(crate) fn draw_overwatch_circles(
    time: Res<Time>,
    sim: Res<SimResource>,
    mut gizmos: Gizmos,
    mut ink: ResMut<ReticleCanvas>,
) {
    let world = &sim.world;
    if world.overwatch_zones.is_empty() {
        return;
    }
    let viewer = pov_team(sim.fog_pov);
    let ground = |x: f32, z: f32| world.surface_at(x, z);
    let t = time.elapsed_secs();
    for c in watched_circles(world, viewer) {
        let pulse = if c.ready { 0.65 + 0.3 * (t * 2.4).sin().abs() } else { 0.45 };
        if c.hostile {
            ink.rim(ReticleSprite::RingRed, &ground, c.at, c.radius - 1.6, c.radius, pulse);
            continue;
        }
        let [r, g, b] = player_color_rgb8(c.player, c.team, sim.local_player_id, viewer.unwrap_or(c.team));
        let edge = Color::srgb_u8(r, g, b).with_alpha(if c.ready { 0.9 } else { 0.5 });
        draw_terrain_circle(&mut gizmos, world, c.at.x, c.at.y, c.radius, 0.35, 96, edge);
        ink.barrage_ring(&ground, c.at, c.radius, ReticleTone::Strike, pulse);
        // A sweep from the middle to the edge: the guns are looking.
        let sweep = loiter_sweep_radius(c.radius, t);
        if c.ready && sweep > 2.0 {
            ink.rim(ReticleSprite::RingRed, &ground, c.at, sweep - 1.0, sweep, 0.3 * (1.0 - sweep / c.radius));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FogPov;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::gizmos::config::{DefaultGizmoConfigGroup, GizmoConfig, GizmoConfigStore};
    use bevy::gizmos::gizmos::GizmoStorage;
    use poz2_sim::overwatch_zones::OverwatchZone;

    /// Guns of player 0 over a 50 m circle, `ready_in` seconds from firing.
    fn guns(ready_in: f32, left: f32) -> OverwatchZone {
        let salvo = poz2_sim::indirect::retail_barrages::RetailSalvoGroup::default();
        serde_json::from_value(serde_json::json!({
            "player": 0, "team": 0, "name": "Anti-Tank Overwatch", "x": 10.0, "z": -5.0,
            "ground": { "Circle": 50.0 }, "sector": null, "targets": 2,
            "ready_in": ready_in, "left": left, "next_in": 0.0, "wait": 2.0, "interval": 2.0,
            "interval_min": 0.5, "interval_multiplier": 0.85, "reset_delay": 2.0, "idle": 0.0,
            "salvo": salvo, "fired_at": {},
        }))
        .expect("a zone")
    }

    fn drawn(w: &SimWorld, pov: FogPov) -> ReticleCanvas {
        let mut world = World::new();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(w.clone(), pov));
        world.init_resource::<Time>();
        world.init_resource::<ReticleCanvas>();
        let mut store = GizmoConfigStore::default();
        store.insert(GizmoConfig::default(), DefaultGizmoConfigGroup);
        world.insert_resource(store);
        world.insert_resource(GizmoStorage::<DefaultGizmoConfigGroup, ()>::default());
        world.run_system_once(draw_overwatch_circles).unwrap();
        world.remove_resource::<ReticleCanvas>().unwrap()
    }

    /// How far from (10, -5) the sprites of a canvas reach, metres.
    fn reach(ink: &ReticleCanvas, sprite: ReticleSprite) -> f32 {
        let far = |p: &[f32; 3]| Vec2::new(p[0] - 10.0, p[2] + 5.0).length();
        ink.batches.get(&sprite).map_or(0.0, |b| b.positions.iter().map(far).fold(0.0, f32::max))
    }

    #[test]
    fn the_circle_at_the_cursor_is_the_ground_the_guns_will_watch() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        let slot_of = |key: &str| {
            poz2_sim::RETAIL_COMMANDERS.iter().find_map(|c| {
                let slot = c.doctrine().iter().position(|row| row.abilities.contains(&key))?;
                Some((c.server_id, slot as u8))
            })
        };
        for (key, radius) in [("anti_tank_overwatch", 50.0), ("zeroing_artillery", 30.0)] {
            let (commander, slot) = slot_of(key).expect(key);
            w.players[0].active_retail_commander = Some(commander);
            assert_eq!(overwatch_slot_radius(&w, 0, slot), Some(radius), "{key}");
            assert_eq!(crate::gui::doctrine_reticle(&w, 0, slot).0, radius, "{key} at the cursor");
        }
    }

    #[test]
    fn the_circle_stays_from_the_order_until_the_guns_stop_looking() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        assert!(watched_circles(&w, Some(0)).is_empty());
        w.overwatch_zones = vec![guns(4.0, 30.0)];
        let laid = watched_circles(&w, Some(0));
        assert_eq!((laid.len(), laid[0].ready, laid[0].radius), (1, false, 50.0));
        w.overwatch_zones = vec![guns(0.0, 30.0)];
        assert!(watched_circles(&w, Some(0))[0].ready);
        w.overwatch_zones = vec![guns(0.0, 0.0)];
        assert!(watched_circles(&w, Some(0)).is_empty(), "the watch is over");
    }

    #[test]
    fn friends_and_observers_see_the_covered_ground_and_the_enemy_a_red_ring() {
        let mut w = crate::m20_replay_tests::flat_world(5);
        w.overwatch_zones = vec![guns(0.0, 30.0)];
        for pov in [FogPov::Team0Blue, FogPov::ObserverAll] {
            let ink = drawn(&w, pov);
            assert_eq!(ink.quads(ReticleSprite::AoeDisc), 0, "no haze over the fight for {pov:?}");
            assert!((reach(&ink, ReticleSprite::ArrowRed) - 50.0).abs() < 2.0, "the barrage rim at 50 m");
        }
        let foe = drawn(&w, FogPov::Team1Red);
        assert_eq!(reach(&foe, ReticleSprite::AoeDisc), 0.0, "no fill for the enemy");
        assert!((reach(&foe, ReticleSprite::RingRed) - 50.0).abs() < 0.1, "his warning is as wide as the guns reach");
    }
}
