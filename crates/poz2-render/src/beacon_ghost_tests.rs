use bevy::ecs::system::RunSystemOnce;
use poz2_sim::{AbilityTargetMode, Faction, SIM_TICK_HZ, SquadRole};

use super::*;
use crate::gui::bunker_card_tests::world as match_world;
use crate::gui::{KitAbilityClick, KitCard, kit_ability_click};
use crate::input::{KitAimOutcome, kit_aim_step};
use crate::ui_button::{Button, Interaction};
use crate::{FogPov, PlacementGhostPart, ReticleCanvas, SharedAssets, SimResource, sync_placement_ghost};

fn officer(w: &mut SimWorld, sbps: &str, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.into();
    (sq.x, sq.z, sq.target_pos) = (x, z, None);
    sq.waypoints.clear();
    id
}

fn selected(id: SquadId, hover: (f32, f32)) -> PlayerControlState {
    let mut ctrl = PlayerControlState { hover_world: Some(Vec3::new(hover.0, 0.0, hover.1)), ..Default::default() };
    ctrl.selected.insert(id);
    ctrl
}

fn armed(id: SquadId, hover: (f32, f32)) -> PlayerControlState {
    let mut ctrl = selected(id, hover);
    input::arm_kit_ability(&mut ctrl, id, OFFICER_RETREAT_POINT_STEM.into(), AbilityTargetMode::GroundPoint, 0.0, 0.0);
    ctrl
}

fn site(w: &SimWorld, ctrl: &PlayerControlState) -> Option<PlacementGhostSite> {
    beacon_ghost_site(w, 0, ctrl, &UnitRenderLibrary::default())
}

/// The button arms the cursor, the ghost follows it, and a click walks the Major there to set
/// his point; the button puts it away again.
#[test]
fn the_major_places_his_retreat_point_with_a_click() {
    let mut w = match_world(Faction::UsForces);
    let major = officer(&mut w, "major_squad_mp", -30.0, 0.0);
    for _ in 0..SIM_TICK_HZ {
        w.step();
    }
    let mut ctrl = selected(major, (-10.0, 4.0));
    let press = |w: &SimWorld, ctrl: &PlayerControlState| {
        let card = KitCard::of(w, 0, ctrl);
        let i = card.abilities.iter().position(|t| is_retreat_point(&t.view.spec.stem)).expect("his button");
        kit_ability_click(w, 0, ctrl, &card, i)
    };
    let KitAbilityClick::Arm { squad_id, stem, mode, range_max, aoe_radius } = press(&w, &ctrl) else {
        panic!("{:?}", press(&w, &ctrl));
    };
    assert!(site(&w, &ctrl).is_none(), "no ghost before");
    input::arm_kit_ability(&mut ctrl, squad_id, stem, mode, range_max, aoe_radius);
    let ghost = site(&w, &ctrl).expect("a beacon under the cursor");
    assert!(ghost.valid && ghost.art == UnitArtKind::UsfRadioBeacon && (ghost.x, ghost.z) == (-10.0, 4.0));
    assert_eq!(crate::kit_aim_preview(&w, 0, &ctrl, Some((-10.0, 4.0))), None, "no blast ring over it");

    let KitAimOutcome::FireAll(cmds) = kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some((-10.0, 4.0))) else {
        panic!("a click sets it");
    };
    assert!(ctrl.arm_kit_ability.is_none() && site(&w, &ctrl).is_none(), "put away");
    w.apply_commands(0, &cmds);
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
    }
    let points = w.officer_retreat_points(0);
    assert!(points.len() == 1 && (points[0].0 + 10.0).hypot(points[0].1 - 4.0) < 2.5, "{points:?}");
    assert!(matches!(press(&w, &ctrl), KitAbilityClick::Send(_)), "a press folds the standing point");
}

#[test]
fn the_ghost_turns_red_where_the_point_cannot_stand() {
    let mut w = match_world(Faction::UsForces);
    let major = officer(&mut w, "major_squad_mp", -30.0, 0.0);
    let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    for bad in [hq, (w.playable_width, 0.0)] {
        let mut ctrl = armed(major, bad);
        let ghost = site(&w, &ctrl);
        assert_eq!(ghost.map(|g| g.valid), (bad == hq).then_some(false), "red on the building, none off the map: {bad:?}");
        let out = kit_aim_step(&w, 0, &mut ctrl, true, true, false, false, Some(bad));
        assert!(out == KitAimOutcome::Miss && ctrl.arm_kit_ability.is_some(), "still armed: {out:?}");
    }
    let here = retreat_point_commands(&w, major, -29.0, 0.5).unwrap();
    assert!(matches!(here[..], [SimCommand::ActivateSquadAbility { .. }]), "where he stands: {here:?}");
}

#[test]
fn pathfinders_see_their_radio_beacon_before_they_plant_it() {
    let mut w = match_world(Faction::UsForces);
    let id = officer(&mut w, "pathfinder_squad_mp", -30.0, 0.0);
    let mut ctrl = selected(id, (-20.0, 0.0));
    assert!(site(&w, &ctrl).is_none());
    ctrl.arm_radio_beacon = true;
    let ghost = site(&w, &ctrl).expect("a ghost");
    assert_eq!(ghost.valid, w.can_place_radio_beacon(0, id, -20.0, 0.0));
    ctrl.hover_world = Some(Vec3::new(w.playable_width, 0.0, 0.0));
    assert!(site(&w, &ctrl).is_none(), "nothing is drawn off the map");
}

/// A click on the card's button puts the beacon under the cursor, a second one puts it away.
#[test]
fn the_pathfinders_button_arms_their_beacon_and_puts_it_away() {
    use crate::gui::{GuiAction, handle_command_gui_clicks};
    let mut w = match_world(Faction::UsForces);
    let id = officer(&mut w, "pathfinder_squad_mp", -30.0, 0.0);
    for _ in 0..SIM_TICK_HZ {
        w.step();
    }
    let ctrl = selected(id, (-20.0, 0.0));
    let card = KitCard::of(&w, 0, &ctrl);
    let legacy = KitAbilityClick::Legacy(GuiAction::ArmRadioBeacon);
    let slot = (0..card.abilities.len()).find(|&i| kit_ability_click(&w, 0, &ctrl, &card, i) == legacy);
    let button = slot.map_or(GuiAction::ArmRadioBeacon, GuiAction::ActivateKitAbility);
    let mut app = crate::gui::bunker_card_tests::hud_app(&w, ctrl);
    app.add_message::<crate::audio::GameSfx>()
        .init_resource::<Time>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_systems(Update, handle_command_gui_clicks);
    let world = app.world_mut();
    let mut tiles = world.query_filtered::<(Entity, &GuiAction), With<Button>>();
    let tile = tiles.iter(world).find(|(_, a)| **a == button).expect("the button").0;
    for armed in [true, false, true] {
        app.world_mut().entity_mut(tile).insert(Interaction::Pressed);
        app.update();
        let ctrl = app.world().resource::<PlayerControlState>();
        assert_eq!(ctrl.arm_radio_beacon, armed);
        assert_eq!(site(&w, ctrl).is_some(), armed, "the ghost comes and goes with it");
        app.world_mut().entity_mut(tile).insert(Interaction::None);
        app.update();
    }
}

/// The whole input system: the ghost is where the cursor points, a right click and Esc put it
/// away without an order, and a left click sends the Pathfinders to plant it there.
#[test]
fn a_left_click_plants_the_radio_beacon_and_a_right_click_or_esc_cancels() {
    use crate::qol_tests::{input_app, step};
    let aimed = |at: (f32, f32)| {
        let mut w = match_world(Faction::UsForces);
        let id = officer(&mut w, "pathfinder_squad_mp", -30.0, 0.0);
        let mut ctrl = selected(id, at);
        ctrl.arm_radio_beacon = true;
        input_app(w, ctrl, at)
    };
    let press = |app: &mut App, button: MouseButton| {
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
        app.update();
    };
    let armed = |app: &App| app.world().resource::<PlayerControlState>().arm_radio_beacon;
    let beacons = |app: &App| app.world().resource::<SimResource>().world.radio_beacons.len();

    let mut app = aimed((-20.0, 4.0));
    assert!(armed(&app));
    let ctrl = app.world().resource::<PlayerControlState>();
    let ghost = site(&app.world().resource::<SimResource>().world, ctrl).expect("the ghost");
    assert!((ghost.x + 20.0).hypot(ghost.z - 4.0) < 1.0 && ghost.valid, "under the cursor: {}, {}", ghost.x, ghost.z);
    press(&mut app, MouseButton::Left);
    assert!(!armed(&app), "one click, one beacon");
    step(&mut app, 30 * SIM_TICK_HZ as usize);
    assert_eq!(beacons(&app), 1, "the Pathfinders planted it");
    let beacon = &app.world().resource::<SimResource>().world.radio_beacons[0];
    assert!((beacon.x + 20.0).hypot(beacon.z - 4.0) < 1.5, "where the ghost stood");

    let mut app = aimed((-20.0, 4.0));
    press(&mut app, MouseButton::Right);
    assert!(!armed(&app));
    step(&mut app, 10 * SIM_TICK_HZ as usize);
    assert_eq!(beacons(&app), 0);

    let mut ctrl = PlayerControlState { arm_radio_beacon: true, ..Default::default() };
    assert!(input::escape_cancels_targeting(&ctrl), "Esc backs out before it opens the menu");
    input::cancel_escape_targeting(&mut ctrl);
    assert!(!ctrl.arm_radio_beacon);
}

/// On blocked ground the click is refused and the beacon stays in hand.
#[test]
fn a_blocked_radio_beacon_stays_under_the_cursor() {
    let mut w = match_world(Faction::UsForces);
    let id = officer(&mut w, "pathfinder_squad_mp", -30.0, 0.0);
    let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    let mut ctrl = selected(id, hq);
    ctrl.arm_radio_beacon = true;
    assert!(!site(&w, &ctrl).unwrap().valid);
    assert_eq!(radio_beacon_click(&w, 0, &mut ctrl, true, false, Some(hq)), RadioBeaconClick::Blocked);
    assert!(ctrl.arm_radio_beacon);
    assert_eq!(radio_beacon_click(&w, 0, &mut ctrl, false, false, Some(hq)), RadioBeaconClick::Aiming);
    let open = (-20.0, 4.0);
    let plant = SimCommand::PlaceRadioBeacon { squad_id: id, x: open.0, z: open.1 };
    assert_eq!(radio_beacon_click(&w, 0, &mut ctrl, true, false, Some(open)), RadioBeaconClick::Plant(plant));
    assert!(!ctrl.arm_radio_beacon);
}

/// The radio beacon shows how far it reaches, in the colour of the ground under it; the
/// Major's point has no such reach.
#[test]
fn the_radio_beacons_reach_is_drawn_green_or_red() {
    let mut w = match_world(Faction::UsForces);
    let id = officer(&mut w, "pathfinder_squad_mp", -30.0, 0.0);
    let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    let drawn = |ctrl: &PlayerControlState| {
        let mut ink = ReticleCanvas::default();
        draw_beacon_rings(&mut ink, &w, ctrl, &site(&w, ctrl).unwrap());
        (ink.quads(ReticleSprite::RingGreen), ink.quads(ReticleSprite::RingRed))
    };
    for (at, green) in [((-20.0, 4.0), true), (hq, false)] {
        let mut ctrl = selected(id, at);
        ctrl.arm_radio_beacon = true;
        let (ok, bad) = drawn(&ctrl);
        assert_eq!((ok > 0, bad > 0), (green, !green), "{at:?}");
        // The Major's ring alone has far less of it.
        let (point, _) = drawn(&armed(id, (-20.0, 4.0)));
        assert!(ok.max(bad) > 2 * point, "{at:?}: {ok} {bad}, the point's {point}");
    }
}

/// What is drawn: the ghost in green or red.
#[test]
fn the_ghost_is_drawn_green_and_red() {
    let mut w = match_world(Faction::UsForces);
    let major = officer(&mut w, "major_squad_mp", -30.0, 0.0);
    let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    let (ok, bad) = (crate::handle_from_u128(0x94_01), crate::handle_from_u128(0x94_02));
    let mut world = World::new();
    world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, FogPov::Team0Blue));
    let mut shared = SharedAssets::default();
    (shared.mat_placement_ok, shared.mat_placement_bad) = (ok.clone(), bad.clone());
    world.insert_resource(shared);
    world.insert_resource(UnitRenderLibrary::default());
    world.insert_resource(Assets::<Mesh>::default());
    world.insert_resource(ReticleCanvas::default());
    for (at, want) in [((-10.0, 0.0), &ok), (hq, &bad), ((-12.0, 0.0), &ok)] {
        world.insert_resource(armed(major, at));
        world.run_system_once(sync_placement_ghost).unwrap();
        let mut parts = world.query_filtered::<&MeshMaterial3d<StandardMaterial>, With<PlacementGhostPart>>();
        let mats: Vec<_> = parts.iter(&world).map(|m| m.0.clone()).collect();
        assert!(!mats.is_empty() && mats.iter().all(|m| m == want), "at {at:?}");
    }
    world.insert_resource(PlayerControlState::default());
    world.run_system_once(sync_placement_ghost).unwrap();
    let mut parts = world.query::<&PlacementGhostPart>();
    assert_eq!(parts.iter(&world).count(), 0, "gone with the aim");
    let _ = world.resource::<SimResource>();
}
