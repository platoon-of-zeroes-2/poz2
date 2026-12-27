//! The two build buttons show what the sim lets a squad put up: Riflemen field defenses only
//! from the commander that carries them, Rear Echelons defenses and no production buildings.
use super::bunker_card_tests::{badge, commander, hud_tiles, world};
use super::*;

const BASE: GuiAction = GuiAction::OpenPrimaryBuild;
const DEFENSES: GuiAction = GuiAction::OpenSecondaryBuild;

fn selected(id: SquadId, build_submenu: BuildSubmenu) -> PlayerControlState {
    let mut c = PlayerControlState { build_submenu, ..Default::default() };
    c.selected.insert(id);
    c
}

fn tiles(w: &poz2_sim::SimWorld, id: SquadId) -> Vec<(GuiAction, String, Option<usize>)> {
    hud_tiles(w, selected(id, BuildSubmenu::None))
}

#[test]
fn riflemen_have_no_field_defenses_button_until_their_commander_unlocks_them() {
    let mut w = world(Faction::UsForces);
    let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(!w.squad_can_build_defenses(rifles));
    let shown = tiles(&w, rifles);
    assert!(badge(&shown, DEFENSES).is_none() && badge(&shown, BASE).is_none(), "{shown:?}");
    assert!(!opens_field_defenses(&w, rifles), "nor does [B] open an empty menu");

    commander(&mut w, "riflemen_defensive_buildings");
    bunker_card_tests::step_secs(&mut w, 2.0);
    assert!(w.squad_can_build_defenses(rifles));
    let shown = tiles(&w, rifles);
    assert!(badge(&shown, DEFENSES).is_some() && badge(&shown, BASE).is_none(), "{shown:?}");
    let menu = hud_tiles(&w, selected(rifles, BuildSubmenu::Secondary));
    for kind in [FieldDefenseKind::Sandbags, FieldDefenseKind::LandMine] {
        assert!(badge(&menu, GuiAction::BuildDefense(kind)).is_some(), "{kind:?} in {menu:?}");
    }
}

#[test]
fn rear_echelons_have_field_defenses_and_no_production_buildings() {
    let mut w = world(Faction::UsForces);
    let echelon = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let shown = tiles(&w, echelon);
    assert!(badge(&shown, DEFENSES).is_some() && badge(&shown, BASE).is_none(), "{shown:?}");
    assert!(opens_field_defenses(&w, echelon) && !opens_production_buildings(&w, echelon));
}

#[test]
fn the_build_buttons_of_every_army_follow_the_sim() {
    for faction in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
        let mut w = world(faction);
        for role in [SquadRole::Pioneer, SquadRole::LineInfantry, SquadRole::MachineGun] {
            let id = w.spawn_squad(0, role).unwrap();
            let shown = tiles(&w, id);
            assert_eq!(badge(&shown, BASE).is_some(), w.squad_can_build_base_structures(id), "{faction:?} {role:?}");
            assert_eq!(badge(&shown, DEFENSES).is_some(), w.squad_can_build_defenses(id), "{faction:?} {role:?}");
        }
    }
}
