//! Tiles of a purchase that is finished for good, on the live HUD: a dim icon and one small
//! checkmark, no words, no glow. Tiles that can still be bought keep their glow, their price
//! and the lit border of the open card.
use super::bunker_card_tests::{
    badge, building_selected, bunker, hud_app_with, hud_tiles, laid_out, stand, step_secs, world,
};
use super::*;
use poz2_sim::SimWorld;

/// What one laid-out tile shows.
#[derive(Debug, PartialEq)]
struct Look {
    /// Every word on the tile except the letter of its key.
    words: Vec<String>,
    checkmarks: usize,
    padlocks: usize,
    icon: Color,
    glows: bool,
}

/// A picture of its own for every preloaded name.
fn pictures() -> UiIconBank {
    let names = preload_icon_symbols().into_iter().enumerate();
    UiIconBank { handles: names.map(|(i, n)| (n.to_string(), crate::handle_from_u128(7_000 + i as u128))).collect() }
}

/// The HUD of `ctrl` with the glow system running, and the look of the tile of `action`.
fn look(w: &SimWorld, ctrl: PlayerControlState, action: GuiAction) -> Option<Look> {
    let mut app = hud_app_with(w, ctrl, pictures);
    app.init_resource::<Time>();
    app.add_systems(Update, sync_ready_glows_and_tab_highlight.after(sync_fixed_command_card));
    app.update();
    app.update();
    let world = app.world_mut();
    // A building's tab carries the same action as its tile and has a look of its own.
    let mut buttons = world.query_filtered::<(Entity, &GuiAction, &Children), Without<BuildingTabButton>>();
    let tile = buttons
        .iter(world)
        .filter(|(_, a, _)| **a == action)
        .map(|(e, _, _)| e)
        .find(|e| laid_out(world, *e))?;
    let mut found =
        Look { words: Vec::new(), checkmarks: 0, padlocks: 0, icon: Color::NONE, glows: false };
    let mut open = vec![tile];
    while let Some(e) = open.pop() {
        let at = world.entity(e);
        if at.get::<Node>().is_some_and(|n| n.display == Display::None) {
            continue;
        }
        if at.get::<Visibility>() == Some(&Visibility::Hidden) {
            continue;
        }
        if at.contains::<ReadyGlow>() {
            found.glows = true;
        }
        if at.contains::<TileDoneBadge>() {
            found.checkmarks += 1;
        }
        if at.contains::<TileLockBadge>() {
            found.padlocks += 1;
        }
        if at.contains::<DynamicTileIcon>() {
            found.icon = at.get::<ImageNode>().expect("the tile's picture").color;
        }
        if let Some(text) = at.get::<Text>()
            && !at.contains::<TileHotkeyText>()
            && !text.0.trim().is_empty()
        {
            found.words.push(text.0.clone());
        }
        open.extend(at.get::<Children>().into_iter().flatten().copied());
    }
    Some(found)
}

fn assert_spent(w: &SimWorld, ctrl: impl Fn() -> PlayerControlState, action: GuiAction) {
    assert!(tile_can_finish(action), "{action:?} carries a checkmark");
    let shown = look(w, ctrl(), action).unwrap_or_else(|| panic!("{action:?} stays on the card"));
    let want = Look { words: Vec::new(), checkmarks: 1, padlocks: 0, icon: ICON_DIM_COLOR, glows: false };
    assert_eq!(shown, want, "{action:?}");
    assert_eq!(gui_action_affordability(w, 0, &ctrl(), action), ActionAffordability::Spent, "{action:?}");
    let (title, body) = build_better_info_tooltip(w, 0, &ctrl(), action).expect("a tooltip");
    assert!(!title.is_empty() && !body.is_empty(), "{action:?} still explains itself");
}

fn assert_on_sale(w: &SimWorld, ctrl: PlayerControlState, action: GuiAction) {
    let shown = look(w, ctrl, action).unwrap_or_else(|| panic!("{action:?} is on the card"));
    assert_eq!(shown.icon, Color::WHITE, "{action:?}");
    assert_eq!((shown.checkmarks, shown.padlocks), (0, 0), "{action:?}");
    assert_eq!(shown.glows, action_takes_ready_glow(action), "{action:?} glows while it can be bought");
    assert!(!shown.words.is_empty(), "{action:?} shows its price");
}

/// Base technologies of every army that sells them at its headquarters, bought by the real command.
#[test]
fn a_researched_base_tech_is_a_dim_tile_with_one_checkmark() {
    let mut seen = 0;
    for faction in [Faction::Soviet, Faction::UsForces, Faction::British, Faction::Okw, Faction::Wehrmacht] {
        for tech in card_row_techs(faction) {
            let mut w = world(faction);
            let hq = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().id;
            let action = GuiAction::ResearchBuildingTech(tech);
            let ctrl = || building_selected(hq);
            if gui_action_affordability(&w, 0, &ctrl(), action) != ActionAffordability::Ready
                || badge(&hud_tiles(&w, ctrl()), action).is_none()
            {
                continue;
            }
            assert_on_sale(&w, ctrl(), action);
            w.apply_commands(0, &[SimCommand::ResearchBuildingTech { tech }]);
            step_secs(&mut w, 120.0);
            assert!(w.has_building_tech(0, tech), "{tech:?} is researched");
            assert_spent(&w, ctrl, action);
            seen += 1;
        }
    }
    assert!(seen >= 3, "several base technologies went through this: {seen}");
}

/// The three upgrades of a Wehrmacht bunker: the finished one is spent, the one that can
/// still be bought beside it keeps its glow and price.
#[test]
fn a_finished_bunker_upgrade_is_spent_and_the_next_one_still_glows() {
    let mut w = world(Faction::Wehrmacht);
    let id = bunker(&mut w);
    let ctrl = || PlayerControlState { selected_defense: Some(id), ..Default::default() };
    let (medic, post) =
        (GuiAction::UpgradeBunker(BunkerUpgrade::Medic), GuiAction::UpgradeBunker(BunkerUpgrade::Command));
    assert_on_sale(&w, ctrl(), medic);
    w.apply_commands(0, &[SimCommand::UpgradeBunker { defense_id: id, upgrade: BunkerUpgrade::Medic }]);
    step_secs(&mut w, 21.0);
    assert_spent(&w, ctrl, medic);
    assert_on_sale(&w, ctrl(), post);
}

/// A base building that stands is a spent tile on the engineers' build menu.
#[test]
fn a_standing_building_is_spent_on_the_build_menu() {
    let mut w = world(Faction::Soviet);
    let engineers = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let ctrl = || {
        let mut c = PlayerControlState { build_submenu: BuildSubmenu::Primary, ..Default::default() };
        c.selected.insert(engineers);
        c
    };
    let kind = BuildingKind::Barracks;
    let action = GuiAction::BuildStructure(kind);
    assert_on_sale(&w, ctrl(), action);
    stand(&mut w, kind);
    assert_spent(&w, ctrl, action);
}

/// A squad's upgrade leaves the card once the squad carries it, as retail takes its button
/// away; the emblem on the unit card tells it from then on.
#[test]
fn a_fitted_squad_upgrade_leaves_the_card() {
    let mut fitted = 0;
    for faction in [Faction::Soviet, Faction::UsForces, Faction::British, Faction::Okw, Faction::Wehrmacht] {
        for role in [SquadRole::Pioneer, SquadRole::LineInfantry] {
            let mut w = world(faction);
            let Some(squad) = w.spawn_squad(0, role) else { continue };
            let ctrl = || {
                let mut c = PlayerControlState::default();
                c.selected.insert(squad);
                c
            };
            let before = KitCard::of(&w, 0, &ctrl());
            // The first one no research holds back.
            let open = (0..before.upgrades.len()).find_map(|i| Some((i, kit_upgrade_click(&before, i)?)));
            let Some((i, buy)) = open else { continue };
            let stem = before.upgrades[i].spec.stem.clone();
            assert_on_sale(&w, ctrl(), GuiAction::PurchaseKitUpgrade(i));
            w.apply_commands(0, &[buy]);
            step_secs(&mut w, 60.0);
            let views = w.squad_retail_upgrades(squad);
            assert!(views.iter().any(|u| u.spec.stem == stem && u.installed), "{stem} is fitted");
            let after = KitCard::of(&w, 0, &ctrl());
            assert!(after.upgrades.iter().all(|u| u.spec.stem != stem), "{stem} is still offered");
            fitted += 1;
        }
    }
    assert!(fitted >= 2, "several squads bought something: {fitted}");
}
