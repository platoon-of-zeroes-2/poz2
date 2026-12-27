//! Command card orders the players missed: the way out of a building (PT-05) and the
//! forward retreat switch (PT-09).

use super::bunker_card_tests::world;
use super::*;

#[test]
fn a_squad_in_a_building_always_shows_the_way_out() {
    for faction in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
        for role in [SquadRole::LineInfantry, SquadRole::Pioneer, SquadRole::MachineGun] {
            let mut w = world(faction);
            let id = w.spawn_squad(0, role).expect("it spawns");
            let mut ctrl = PlayerControlState::default();
            ctrl.selected.insert(id);
            let exits = |w: &poz2_sim::SimWorld| {
                fixed_card_plan(w, 0, &ctrl, &KitCard::of(w, 0, &ctrl))
                    .iter()
                    .flatten()
                    .filter(|s| s.action == GuiAction::Ungarrison && s.enabled)
                    .count()
            };
            assert_eq!(exits(&w), 0, "{faction:?} {role:?} in the open");
            w.squads.get_mut(&id).unwrap().garrisoned_in = Some(3);
            assert_eq!(exits(&w), 1, "{faction:?} {role:?} inside");
        }
    }
}

#[test]
fn the_retreat_point_tile_becomes_its_switch() {
    let mut w = world(Faction::Okw);
    let ctrl = PlayerControlState::default();
    let tile = GuiAction::ResearchBuildingTech(BuildingTech::OkwRetreatPoint);
    assert_eq!(forward_retreat_switch(&w, 0, &ctrl, tile), None, "nothing to switch yet");
    w.players[0].building_techs.insert(BuildingTech::OkwRetreatPoint);
    for on in [true, false] {
        w.apply_commands(0, &[SimCommand::SetForwardRetreat { enabled: on }]);
        assert_eq!(forward_retreat_switch(&w, 0, &ctrl, tile), Some(on));
        assert!(!tile_done(&w, 0, &ctrl, tile), "a switch, not a finished research");
        assert_eq!(gui_action_affordability(&w, 0, &ctrl, tile), ActionAffordability::Ready);
        let word = if on { "ON" } else { "OFF" };
        assert_eq!(forward_retreat_badge(on).0, word);
        let (title, _) = build_better_info_tooltip(&w, 0, &ctrl, tile).expect("a tooltip");
        assert!(title.contains("Forward Retreat") && title.ends_with(&format!("({word})")), "{title}");
    }
    let other = GuiAction::ResearchBuildingTech(BuildingTech::UsfActivatePlatoon);
    assert_eq!(forward_retreat_switch(&w, 0, &ctrl, other), None);
}
