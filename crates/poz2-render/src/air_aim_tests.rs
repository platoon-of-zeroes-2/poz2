//! #130: a called-in plane goes where it was aimed, from the battlefield, the minimap and the
//! tactical map; and the ground it is meant for shows its border, not a colour.

use std::collections::HashSet;

use bevy::ecs::system::RunSystemOnce;
use bevy::input::ButtonInput;
use bevy::reflect::PartialReflect;
use bevy::ui::RelativeCursorPosition;
use bevy::window::PrimaryWindow;
use poz2_sim::{Faction, MatchSetup, RETAIL_COMMANDERS, RetailCommander, SimCommand};

use super::*;
use crate::minimap::{MinimapInteractive, MinimapState, TacticalMapSurface, handle_minimap_interactions, init_minimap_state};
use crate::qol_tests::input_app;
use crate::reticle::{ReticleCanvas, ReticleSprite};
use crate::ui_button::Interaction;
use crate::{SimResource, TacticalDecal, aircraft_tests, battle_fx};

/// Open ground with nobody on it, `commander` chosen by player 0 and paid for.
fn called(commander: &RetailCommander) -> SimWorld {
    let setup = MatchSetup { seed: 130, players: vec![(0, commander.faction), (1, Faction::Wehrmacht)] };
    let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), poz2_sim::ArmyStatsDb::defaults(), &setup);
    w.squads.clear();
    w.set_player_retail_commanders(0, [Some(commander.server_id), None, None]);
    w.players[0].command_points = 40;
    w.players[0].resources.munitions = 9000.0;
    w.players[0].resources.manpower = 9000.0;
    w.players[0].resources.fuel = 9000.0;
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: commander.server_id }]);
    assert!(w.active_retail_commander(0).is_some(), "{}", commander.name);
    w
}

fn armed(slot: u8) -> PlayerControlState {
    PlayerControlState { mode: PlacementMode::RetailCommanderAbility(slot), ..default() }
}

/// Whether slot `slot` sends anything that flies over the ground it is aimed at.
fn flies(w: &SimWorld, slot: u8) -> bool {
    let row = w.active_retail_commander(0).unwrap().doctrine()[slot as usize];
    is_air_attack(row.rgd_path)
        || w.ability_is_directional_air_strike(0, slot).is_some()
        || w.ability_is_directional_recon(0, slot)
        || input::is_smoke_run_slot(w, 0, slot)
        || matches!(row.effect(), DoctrineEffect::Recon { .. })
}

/// The commander with the ability `stem`, and its slot.
fn holder(stem: &str) -> (&'static RetailCommander, u8) {
    RETAIL_COMMANDERS
        .iter()
        .find_map(|c| Some((c, c.doctrine().iter().position(|row| row.key() == stem)? as u8)))
        .unwrap_or_else(|| panic!("nobody has {stem}"))
}

/// What fills an area, sharp or soft.
const FILLS: [ReticleSprite; 4] =
    [ReticleSprite::AoeDisc, ReticleSprite::RingRed, ReticleSprite::RingGreen, ReticleSprite::TerritoryGlow];

/// The largest triangle (m²) that is solid colour: the ticks and chevrons are thin marks on clear
/// quads.
fn largest_patch(ink: &ReticleCanvas) -> f32 {
    let Some(solid) = ink.batches.get(&ReticleSprite::DotWhite) else { return 0.0 };
    let area = |corners: &[u32; 3]| {
        let [a, b, c] = corners.map(|i| Vec3::from(solid.positions[i as usize]).xz());
        (b - a).perp_dot(c - a).abs() * 0.5
    };
    solid.indices.as_chunks::<3>().0.iter().map(area).fold(0.0, f32::max)
}

/// The overlay of one frame with `ctrl` armed and the pointer at `at`, and the painted decals.
fn overlay(app: &mut App, w: SimWorld, ctrl: PlayerControlState) -> (ReticleCanvas, usize) {
    app.insert_resource(aircraft_sim(w)).insert_resource(ctrl).insert_resource(ReticleCanvas::default());
    app.update();
    let world = app.world_mut();
    let mut decals = world.query_filtered::<&Visibility, With<TacticalDecal>>();
    let painted = decals.iter(world).filter(|v| **v == Visibility::Visible).count();
    (std::mem::take(&mut *world.resource_mut::<ReticleCanvas>()), painted)
}

fn aircraft_sim(world: SimWorld) -> SimResource {
    crate::qol_tests::sim_resource(world)
}

fn overlay_app() -> App {
    use bevy::gizmos::{AppGizmoBuilder, GizmoAsset, config::DefaultGizmoConfigGroup};
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<GizmoAsset>()
        .init_gizmo_group::<DefaultGizmoConfigGroup>()
        .init_resource::<crate::lobby::GameOptions>()
        .init_resource::<crate::SimPoseInterpolation>()
        .add_systems(Update, crate::draw_tactical_gizmos);
    app
}

/// Every plane of every commander, aimed at and dragged over the ground: a border of dashes and
/// no colour on what is inside. The recon circle used to be a dark green disc 150 m wide, the
/// loiters and strikes blue ones.
#[test]
fn no_aircraft_of_any_commander_colours_the_ground_it_is_aimed_at() {
    let mut app = overlay_app();
    let (mut aimed, mut seen) = (0, HashSet::new());
    for commander in RETAIL_COMMANDERS {
        let w = called(commander);
        for slot in (0..commander.doctrine().len() as u8).filter(|&slot| flies(&w, slot)) {
            let key = commander.doctrine()[slot as usize].key();
            if !seen.insert(key) {
                continue;
            }
            let at = Vec3::new(10.0, 0.0, -6.0);
            for drag in [false, true] {
                let mut ctrl = PlayerControlState { hover_world: Some(at), ..armed(slot) };
                if drag {
                    (ctrl.air_strike_drag_start, ctrl.air_strike_drag_end) = (Some((-30.0, 5.0)), Some((at.x, at.z)));
                    (ctrl.smoke_run_drag_start, ctrl.smoke_run_drag_end) = (Some((-30.0, 5.0)), Some((at.x, at.z)));
                }
                let aim = called_aim(&w, 0, &ctrl).unwrap_or_else(|| panic!("{key}: nothing on the maps"));
                assert!(!aim.borders.is_empty(), "{key}");
                let (ink, painted) = overlay(&mut app, w.clone(), ctrl);
                assert_eq!(painted, 0, "{key}: painted ground");
                for fill in FILLS {
                    assert_eq!(ink.quads(fill), 0, "{key}, drag {drag}: {fill:?}");
                }
                let sizes: Vec<_> = ink.batches.iter().map(|(s, b)| (s, b.positions.len() / 4)).collect();
                assert!(largest_patch(&ink) < 2.0, "{key}: a patch of {} m² in {sizes:?}", largest_patch(&ink));
                assert!(ink.quads(ReticleSprite::DotWhite) > 8, "{key}: a border to see");
            }
            aimed += 1;
        }
    }
    eprintln!("{aimed} abilities: {seen:?}");
    assert!(aimed > 15, "{aimed}");
}

/// The same for the planes and flares of a squad's own abilities, in and out of its reach.
#[test]
fn no_aircraft_a_squad_calls_colours_the_ground() {
    let w = called(&RETAIL_COMMANDERS[0]);
    let lane = crate::recon_lane(&w, 0, (0.0, 0.0), Some((20.0, 0.0)), 30.0);
    for in_range in [false, true] {
        for shape in [
            KitAimShape::Ground { x: 5.0, z: 5.0, radius: 40.0, tint: KitAimTint::Plane, in_range },
            KitAimShape::Recon { lane, nose: Some((20.0, 0.0)), in_range },
        ] {
            let what = format!("{shape:?}");
            let p = KitAimPreview { squad_xz: (0.0, 0.0), range_max: 60.0, shape };
            let mut world = overlay_app();
            world.insert_resource(aircraft_sim(w.clone())).init_resource::<ReticleCanvas>();
            world
                .world_mut()
                .run_system_once(move |mut gizmos: Gizmos, mut ink: ResMut<ReticleCanvas>, sim: Res<SimResource>| {
                    crate::draw_kit_aim(&mut gizmos, &mut ink, &sim.world, &p);
                })
                .unwrap();
            let ink = world.world().resource::<ReticleCanvas>();
            for fill in FILLS {
                assert_eq!(ink.quads(fill), 0, "{what}: {fill:?}");
            }
            assert!(ink.quads(ReticleSprite::DotWhite) > 8, "{what}");
        }
    }
}

/// Planes over their target: a ring of dashes where they circle, nothing in it.
#[test]
fn a_patrol_in_the_air_leaves_the_ground_uncoloured() {
    for key in ["il-2_sturmovik_attack", "stuka_close_air_support", "straffing_run", "stuka_strafe"] {
        let mut w = aircraft_tests::with_targets();
        w.execute_doctrine(0, aircraft_tests::card(key), 0.0, 0.0);
        let mut world = aircraft_tests::client(w);
        let (mut rings, mut radius) = (0, 0.0);
        for _ in 0..poz2_sim::SIM_TICK_HZ * 12 {
            world.resource_mut::<SimResource>().world.step();
            world.insert_resource(ReticleCanvas::default());
            world.run_system_once(battle_fx::sync_loiter_strikes).unwrap();
            let ink = world.resource::<ReticleCanvas>();
            assert!(ink.batches.iter().all(|(s, b)| *s == ReticleSprite::DotWhite || b.positions.is_empty()), "{key}");
            assert!(largest_patch(ink) < 2.0, "{key}");
            let Some(strike) = world.resource::<SimResource>().world.active_loiter_strikes().first().cloned() else { continue };
            (rings, radius) = (rings + 1, strike.radius);
            for p in ink.batches[&ReticleSprite::DotWhite].positions.iter() {
                let from_middle = (p[0] - strike.center_x).hypot(p[2] - strike.center_z);
                assert!((from_middle - strike.radius).abs() < DASH_WIDTH_M, "{key}: {from_middle} m of {radius}");
            }
        }
        assert!(rings > 0 && radius > 5.0, "{key}: the ring is drawn");
    }
}

/// Dashes cover their share of the line, evenly, and never leave it.
#[test]
fn dashes_lie_on_their_line() {
    let ring = Border::Ring { at: Vec2::new(4.0, -7.0), radius: 30.0 };
    let (line, closed) = ring.lines().remove(0);
    let cut = dashes(&line, closed, DASH_M, DASH_GAP_M, 1.0);
    let len = |d: &Vec<Vec2>| d.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
    let (short, long) = cut.iter().map(len).fold((f32::MAX, 0.0f32), |(lo, hi), l| (lo.min(l), hi.max(l)));
    assert!(short > DASH_M * 0.9 && long < DASH_M * 1.1, "{short}..{long}");
    assert!(cut.iter().flatten().all(|p| (p.distance(Vec2::new(4.0, -7.0)) - 30.0).abs() < 0.05));
    let gap = cut[0].last().unwrap().distance(cut[1][0]);
    let seam = cut.last().unwrap().last().unwrap().distance(cut[0][0]);
    assert!(gap > DASH_GAP_M * 0.9 && (gap - seam).abs() < 0.05, "no seam: {gap}, {seam}");
    // A lane has a dash in every corner.
    let corners = [Vec2::ZERO, Vec2::new(50.0, 0.0), Vec2::new(50.0, 20.0), Vec2::new(0.0, 20.0)];
    let cut: Vec<_> = Border::Lane(corners).lines().iter().map(|(l, c)| dashes(l, *c, 4.0, 3.0, 1.0)).collect();
    for (side, corner) in cut.iter().zip(corners) {
        assert!(side[0][0].distance(corner) < 1e-3);
    }
}

// ---- where the plane goes ----------------------------------------------------------------

const MAP: Vec2 = Vec2::new(150.0, 560.0);
const MAP_SIDE: f32 = 240.0;

/// The real mouse over the battlefield with the bezel minimap in its corner, or with the tactical
/// map in the minimap's place.
struct Desk(App, bool);

impl Desk {
    fn new(w: SimWorld, slot: u8) -> Self {
        let map = w.map().clone();
        let mut app = input_app(w, armed(slot), (0.0, 0.0));
        let mut images = Assets::<Image>::default();
        let state = init_minimap_state(&map, None, 512, &mut images);
        app.insert_resource(state)
            .init_resource::<UiScale>()
            .add_systems(Update, handle_minimap_interactions.before(input::handle_player_rts_input));
        app.world_mut().spawn((
            Interaction::None,
            ComputedNode::default(),
            bevy::ui::UiGlobalTransform::default(),
            RelativeCursorPosition::default(),
            MinimapInteractive,
        ));
        let mut desk = Self(app, false);
        desk.lay_out();
        desk
    }

    fn with_tactical_map(w: SimWorld, slot: u8) -> Self {
        let mut desk = Self::new(w, slot);
        let world = desk.0.world_mut();
        let map = world.query_filtered::<Entity, With<MinimapInteractive>>().single(world).unwrap();
        world.entity_mut(map).insert(TacticalMapSurface);
        desk.1 = true;
        desk
    }

    fn lay_out(&mut self) {
        // The size of a node is the layout's to give.
        let world = self.0.world_mut();
        let mut nodes = world.query_filtered::<&mut ComputedNode, With<MinimapInteractive>>();
        let bevy::reflect::ReflectMut::Struct(node) = nodes.single_mut(world).unwrap().into_inner().reflect_mut() else {
            unreachable!()
        };
        *node.field_mut("size").and_then(|f| f.try_downcast_mut::<Vec2>()).expect("its size") = Vec2::splat(MAP_SIDE);
    }

    /// The pointer at window point `at`, the minimap's own state following.
    fn point(&mut self, at: Vec2) {
        let world = self.0.world_mut();
        world.query_filtered::<&mut Window, With<PrimaryWindow>>().single_mut(world).unwrap().set_cursor_position(Some(at));
        let uv = (at - MAP) / MAP_SIDE + 0.5;
        let over = uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all();
        world.resource_mut::<PlayerControlState>().ui_pointer_busy = false;
        let mut q = world.query_filtered::<(&mut Interaction, &mut RelativeCursorPosition), With<MinimapInteractive>>();
        let (mut inter, mut rel) = q.single_mut(world).unwrap();
        *inter = if over { Interaction::Hovered } else { Interaction::None };
        *rel = RelativeCursorPosition { normalized: Some(uv - 0.5), ..default() };
    }

    /// The window point of `(x, z)` on the minimap.
    fn on_map(&self, x: f32, z: f32) -> Vec2 {
        MAP + (self.0.world().resource::<MinimapState>().map_uv(self.1, x, z) - 0.5) * MAP_SIDE
    }

    /// The window point of `(x, z)` on the battlefield.
    fn on_field(&mut self, x: f32, z: f32) -> Vec2 {
        let world = self.0.world_mut();
        let (camera, at) = world.query::<(&Camera, &GlobalTransform)>().single(world).unwrap();
        camera.world_to_viewport(at, Vec3::new(x, 0.0, z)).expect("in view")
    }

    fn frame(&mut self) {
        self.0.update();
        self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
    }

    /// Down at the first of `path`, up at the last.
    fn stroke(&mut self, path: &[Vec2]) {
        self.point(path[0]);
        self.frame();
        self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        for at in path {
            self.point(*at);
            self.frame();
        }
        self.0.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(MouseButton::Left);
        self.frame();
        self.frame();
    }

    fn camera(&mut self) -> Vec2 {
        let world = self.0.world_mut();
        world.query::<&crate::camera::RtsCamera>().single(world).unwrap().focus.xz()
    }

    fn waits(&self) -> bool {
        input::click_is_armed(self.0.world().resource::<PlayerControlState>())
    }

    /// The line of the recon plane that was sent, `(over, heading)`: how far each of `pts` lies
    /// from it.
    fn plane_misses(&self, pts: &[(f32, f32)]) -> Vec<f32> {
        let w = &self.0.world().resource::<SimResource>().world;
        let plane = w.active_aircraft.first().expect("a plane is on its way");
        let (a, b) = (Vec2::new(plane.start_x, plane.start_z), Vec2::new(plane.end_x, plane.end_z));
        let along = (b - a).normalize();
        pts.iter().map(|p| (Vec2::from(*p) - a).perp_dot(along).abs()).collect()
    }

    fn heading(&self) -> f32 {
        self.0.world().resource::<SimResource>().world.active_aircraft[0].yaw
    }
}

fn sweep() -> (SimWorld, u8) {
    let c = RETAIL_COMMANDERS
        .iter()
        .find(|c| c.doctrine().iter().any(|r| poz2_sim::commanders::recon_flights::is_directional_recon_card(r)))
        .expect("somebody has a recon sweep");
    let slot = c.doctrine().iter().position(|r| poz2_sim::commanders::recon_flights::is_directional_recon_card(r));
    (called(c), slot.unwrap() as u8)
}

/// Dragged or clicked twice, on the battlefield and on the minimap, the plane flies over both
/// ends of the arrow, the way it points. On the minimap no ability could be aimed at all: the
/// click moved the camera and the ability stayed armed.
#[test]
fn a_recon_plane_flies_over_both_ends_of_its_arrow() {
    let (tail, nose) = ((-12.0, 4.0), (9.0, -8.0));
    let want = Vec2::new(nose.0 - tail.0, nose.1 - tail.1).normalize();
    for minimap in [false, true] {
        for drag in [false, true] {
            let (w, slot) = sweep();
            let mut desk = Desk::new(w, slot);
            let was = desk.camera();
            let [a, b] = [tail, nose].map(|p| if minimap { desk.on_map(p.0, p.1) } else { desk.on_field(p.0, p.1) });
            if drag {
                desk.stroke(&[a, a.lerp(b, 0.5), b]);
            } else {
                desk.stroke(&[a]);
                assert!(desk.waits(), "the second click gives the bearing");
                desk.stroke(&[b]);
            }
            let what = format!("minimap {minimap}, drag {drag}");
            let miss = desk.plane_misses(&[tail, nose]);
            assert!(miss.iter().all(|m| *m < 1.0), "{what}: {miss:?} m off");
            let yaw = desk.heading();
            assert!(want.dot(Vec2::new(yaw.sin(), yaw.cos())) > 0.99, "{what}: the wrong way");
            assert!(!desk.waits(), "{what}: it is off");
            assert_eq!(desk.camera(), was, "{what}: the camera stays");
        }
    }
}

/// A recon patrol circles the very point that was clicked, on either.
#[test]
fn a_recon_patrol_circles_the_point_clicked() {
    let (commander, slot) = holder("il-2_recon");
    for minimap in [false, true] {
        let mut desk = Desk::new(called(commander), slot);
        let (at, was) = ((14.0, -9.0), desk.camera());
        let px = if minimap { desk.on_map(at.0, at.1) } else { desk.on_field(at.0, at.1) };
        desk.stroke(&[px]);
        let w = &desk.0.world().resource::<SimResource>().world;
        let plane = w.active_aircraft.first().unwrap_or_else(|| panic!("minimap {minimap}: no plane"));
        let orbit = w.recon_flight(plane.id).and_then(|f| f.orbit).expect("it stays");
        assert!((orbit.x - at.0).hypot(orbit.z - at.1) < 1.0, "minimap {minimap}: {orbit:?}");
        assert_eq!(desk.camera(), was);
    }
}

/// A drag let go over the HUD, or past the edge of the minimap, is sent as it was drawn. It was
/// thrown away, and the ability waited with its first point for the next click anywhere.
#[test]
fn an_arrow_let_go_over_the_hud_is_still_sent() {
    let (tail, nose) = ((-10.0, 0.0), (10.0, 6.0));
    let (w, slot) = sweep();
    let mut desk = Desk::new(w, slot);
    let path = [desk.on_field(tail.0, tail.1), desk.on_field(nose.0, nose.1), MAP];
    desk.stroke(&path);
    assert!(!desk.waits());
    let miss = desk.plane_misses(&[tail, nose]);
    assert!(miss.iter().all(|m| *m < 1.0), "{miss:?}");

    let (w, slot) = sweep();
    let mut desk = Desk::new(w, slot);
    let path = [desk.on_map(tail.0, tail.1), desk.on_map(nose.0, nose.1), MAP + Vec2::new(400.0, -200.0)];
    desk.stroke(&path);
    assert!(!desk.waits());
    let miss = desk.plane_misses(&[tail, nose]);
    assert!(miss.iter().all(|m| *m < 1.0), "off the minimap: {miss:?}");
}

/// The tactical map lays the arrow as the battlefield does. Let go beside the map, by a drag or by
/// the second of two clicks, it points where it last did on the map, and not at the battlefield
/// that happens to lie there.
#[test]
fn an_arrow_of_a_map_ends_on_that_map() {
    let (tail, nose) = ((-12.0, 4.0), (9.0, -8.0));
    let want = Vec2::new(nose.0 - tail.0, nose.1 - tail.1).normalize();
    for tactical in [false, true] {
        for (drag, off) in [(true, false), (true, true), (false, false), (false, true)] {
            let (w, slot) = sweep();
            let mut desk = if tactical { Desk::with_tactical_map(w, slot) } else { Desk::new(w, slot) };
            let [a, b] = [tail, nose].map(|p| desk.on_map(p.0, p.1));
            let beside = desk.on_field(-30.0, 20.0);
            let mut last = if drag { vec![a, a.lerp(b, 0.5), b] } else { vec![b] };
            // The pointer is a while on its way over the battlefield.
            last.extend(off.then_some([beside, beside + 3.0]).into_iter().flatten());
            if !drag {
                desk.stroke(&[a]);
            }
            desk.stroke(&last);
            let what = format!("tactical {tactical}, drag {drag}, off the map {off}");
            assert!(!desk.waits(), "{what}: it is off");
            let miss = desk.plane_misses(&[tail, nose]);
            assert!(miss.iter().all(|m| *m < 1.0), "{what}: {miss:?} m off");
            let yaw = desk.heading();
            assert!(want.dot(Vec2::new(yaw.sin(), yaw.cos())) > 0.99, "{what}: the wrong way");
        }
    }
}

/// The hand shakes a pixel while it clicks, which is metres on the minimap: still one click, not
/// an arrow of some chance bearing.
#[test]
fn a_shaking_hand_on_the_minimap_gives_no_bearing() {
    let (w, slot) = sweep();
    let mut desk = Desk::new(w, slot);
    let a = desk.on_map(0.0, 0.0);
    desk.stroke(&[a, a + Vec2::new(1.5, 1.0)]);
    assert!(desk.waits(), "the nose is still to come");
    assert!(desk.0.world().resource::<SimResource>().world.active_aircraft.is_empty());
}

/// With nothing armed, or a building to place, a click on the minimap looks there.
#[test]
fn the_minimap_still_moves_the_camera() {
    for build in [false, true] {
        let (w, slot) = sweep();
        let mut desk = Desk::new(w, slot);
        desk.0.world_mut().resource_mut::<PlayerControlState>().mode =
            if build { PlacementMode::BuildDefense(poz2_sim::FieldDefenseKind::Sandbags) } else { PlacementMode::Normal };
        let at = desk.on_map(30.0, -20.0);
        desk.stroke(&[at]);
        assert!(desk.camera().distance(Vec2::new(30.0, -20.0)) < 1.0, "build {build}: {}", desk.camera());
    }
}
