use bevy::ecs::system::RunSystemOnce;
use poz2_sim::{AbilityTargetMode, Faction, SIM_TICK_HZ, SquadRole};

use super::*;
use crate::gui::bunker_card_tests::world as match_world;
use crate::gui::{KitAbilityClick, KitCard, kit_ability_click};
use crate::input::{KitAimOutcome, kit_aim_step};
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
        assert!(!site(&w, &ctrl).unwrap().valid, "{bad:?}");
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
    assert!(!site(&w, &ctrl).unwrap().valid, "off the map");
}

/// What is drawn: the ghost in green or red.
#[test]
fn the_ghost_is_drawn_green_and_red() {
    let mut w = match_world(Faction::UsForces);
    let major = officer(&mut w, "major_squad_mp", -30.0, 0.0);
    let hq = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    let (ok, bad) = (Handle::weak_from_u128(0x94_01), Handle::weak_from_u128(0x94_02));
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
