//! The focus of a group (#131), through the real key, click and layout systems.
use super::*;
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{spawn_screen, ui_app};
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use poz2_sim::Faction;

/// Player 0's HUD, Compact or Classic, with `ids` selected, taking key presses.
fn group_app(w: poz2_sim::SimWorld, ids: &[SquadId], compact: bool) -> App {
    let faction = w.players[0].faction;
    let mut app = ui_app(1920.0, 1080.0);
    app.insert_resource(crate::qol_tests::sim_resource(w))
        .insert_resource(crate::qol_tests::select(ids))
        .init_resource::<crate::keybinds::KeybindConfig>()
        .init_resource::<CommanderModalState>()
        .add_message::<GameSfx>()
        .add_systems(
            Update,
            (
                handle_command_gui_clicks,
                handle_selection_strip_clicks,
                crate::input::handle_player_rts_input,
                sync_command_card_context,
                sync_selection_strip,
            )
                .chain(),
        );
    spawn_screen(&mut app, |cmds, icons| {
        spawn_coh2_bottom_and_commander_hud(cmds, icons, faction);
        if compact {
            cmds.queue(crate::hud_layout::arrange_compact);
        }
    });
    app
}

fn two_of_a_kind() -> (poz2_sim::SimWorld, SquadId, SquadId) {
    let mut w = crate::gui::bunker_card_tests::world(Faction::Wehrmacht);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert_eq!(w.squads[&a].retail_squad, w.squads[&b].retail_squad);
    w.step();
    (w, a, b)
}

fn key(app: &mut App, code: KeyCode, state: ButtonState) {
    let window =
        app.world_mut().query_filtered::<Entity, With<bevy::window::PrimaryWindow>>().single(app.world()).unwrap();
    app.world_mut().write_message(KeyboardInput {
        text: None,
        key_code: code,
        logical_key: Key::Dead(None),
        state,
        repeat: false,
        window,
    });
    app.update();
}

fn tap(app: &mut App, code: KeyCode) {
    key(app, code, ButtonState::Pressed);
    key(app, code, ButtonState::Released);
}

fn ctrl(app: &App) -> &PlayerControlState {
    app.world().resource::<PlayerControlState>()
}

/// `(squad, framed in gold)` of every portrait laid out on the strip.
fn strip(app: &mut App) -> Vec<(SquadId, bool)> {
    let world = app.world_mut();
    let mut q = world.query::<(&SelectionStripCell, &ComputedNode, &BorderColor)>();
    let mut out: Vec<(usize, SquadId, bool)> = q
        .iter(world)
        .filter(|(_, n, _)| !n.is_empty())
        .filter_map(|(c, _, b)| Some((c.slot, c.squad?, b.top == HUD_GOLD_BRIGHT)))
        .collect();
    out.sort_unstable();
    out.into_iter().map(|(_, id, gold)| (id, gold)).collect()
}

fn press(app: &mut App, id: SquadId) {
    let world = app.world_mut();
    let cell = world
        .query::<(Entity, &SelectionStripCell)>()
        .iter(world)
        .find(|(_, c)| c.squad == Some(id))
        .map(|(e, _)| e)
        .expect("a portrait of the squad");
    for state in [Interaction::Pressed, Interaction::Pressed, Interaction::None] {
        // The layout has no mouse here, so the state it would set is set for it.
        app.world_mut().get_mut::<Interaction>(cell).unwrap().set_if_neq(state);
        app.world_mut().run_schedule(Update);
    }
}

/// The first Tab leaves the squad the card shows already; it goes round, back with Shift, and
/// the group stays selected.
#[test]
fn tab_steps_from_the_squad_shown_to_the_next_of_its_kind() {
    let (w, a, b) = two_of_a_kind();
    let mut app = group_app(w, &[a, b], false);
    app.update();
    assert_eq!(strip(&mut app), [(a, true), (b, false)], "the card is about the first");
    for want in [b, a, b] {
        tap(&mut app, KeyCode::Tab);
        assert_eq!(ctrl(&app).focused_squad(), Some(want));
        assert_eq!(strip(&mut app), [(a, want == a), (b, want == b)]);
        let world = &app.world().resource::<SimResource>().world;
        assert_eq!(card_squad(world, ctrl(&app)).map(|s| s.id), Some(want));
        assert_eq!(KitCard::of(world, 0, ctrl(&app)).squad, Some(want), "its abilities and upgrades");
        assert_eq!(ctrl(&app).selected.len(), 2, "the group stays");
    }
    key(&mut app, KeyCode::ShiftLeft, ButtonState::Pressed);
    tap(&mut app, KeyCode::Tab);
    assert_eq!(ctrl(&app).focused_squad(), Some(a), "Shift goes back");
}

/// Three squads show which way round Tab goes, and a chord the player gave to something else is
/// left alone.
#[test]
fn shift_tab_goes_back_unless_the_chord_is_taken() {
    let (mut w, a, b) = two_of_a_kind();
    let c = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut app = group_app(w, &[a, b, c], false);
    key(&mut app, KeyCode::ShiftLeft, ButtonState::Pressed);
    tap(&mut app, KeyCode::Tab);
    assert_eq!(ctrl(&app).focused_squad(), Some(c), "back from the first is the last");
    let chord = crate::keybinds::KeyChord { key: "Tab".into(), ctrl: false, shift: true, alt: false };
    app.world_mut().resource_mut::<crate::keybinds::KeybindConfig>().rebind(crate::keybinds::KeyAction::ToggleTacticalMap, chord);
    tap(&mut app, KeyCode::Tab);
    assert_eq!(ctrl(&app).focused_squad(), Some(c));
}

/// A kit ability and an upgrade go to the squad with the focus, and what throws by a plain order
/// does too, with the aiming line from the same squad.
#[test]
fn orders_of_one_squad_go_to_the_focused_one() {
    let (mut w, a, b) = two_of_a_kind();
    w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
    w.step();
    let mut app = group_app(w, &[a, b], false);
    tap(&mut app, KeyCode::Tab);
    app.world_mut().resource_scope(|world, ctrl: Mut<PlayerControlState>| {
        let w = &world.resource::<SimResource>().world;
        let card = KitCard::of(w, 0, &ctrl);
        let bought = (0..card.upgrades.len()).find_map(|i| kit_upgrade_click(&card, i)).expect("an upgrade on offer");
        assert_eq!(bought.squad_id(), Some(b));
        for mode in [PlacementMode::Grenade, PlacementMode::AtGrenade] {
            assert_eq!(crate::input::throwing_squad(w, &ctrl, mode).map(|s| s.id), Some(b), "{mode:?}");
        }
        assert_eq!(crate::input::defense_builder_for(w, &ctrl.focus_order(), FieldDefenseKind::Sandbags), Some(b));
    });
}

/// An armed ability belongs to the squad that armed it, so moving the focus puts it away.
#[test]
fn moving_the_focus_disarms_the_ability_of_the_other_squad() {
    let (w, a, b) = two_of_a_kind();
    let mut app = group_app(w, &[a, b], false);
    let mode = poz2_sim::AbilityTargetMode::GroundPoint;
    crate::input::arm_kit_ability(&mut app.world_mut().resource_mut(), a, "some_grenade".into(), mode, 20.0, 3.0);
    app.world_mut().resource_mut::<PlayerControlState>().focus_on(a);
    assert!(ctrl(&app).arm_kit_ability.is_some(), "it has the focus already");
    app.world_mut().resource_mut::<PlayerControlState>().focus_on(b);
    assert!(ctrl(&app).arm_kit_ability.is_none());
}

/// A press on a portrait gives its squad the focus, held down or not; one on the squad that has
/// it selects that squad alone, and the strip goes.
#[test]
fn a_portrait_focuses_its_squad_and_then_isolates_it() {
    let (w, a, b) = two_of_a_kind();
    let mut app = group_app(w, &[a, b], false);
    press(&mut app, b);
    assert_eq!((ctrl(&app).focused_squad(), ctrl(&app).selected.len()), (Some(b), 2));
    press(&mut app, b);
    assert_eq!(ctrl(&app).selected, HashSet::from([b]));
    app.update();
    assert!(strip(&mut app).is_empty(), "one squad needs no strip");
}

/// The focus does not outlive its squad, and one picked for an old group does not come back.
#[test]
fn the_focus_is_repaired_when_the_squad_dies_or_the_group_changes() {
    let (mut w, a, b) = two_of_a_kind();
    let c = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut app = group_app(w, &[a, b, c], false);
    tap(&mut app, KeyCode::Tab);
    assert_eq!(ctrl(&app).focused_squad(), Some(b));
    app.world_mut().resource_mut::<SimResource>().world.squads.remove(&b);
    app.update();
    assert_eq!(strip(&mut app), [(a, true), (c, false)]);
    tap(&mut app, KeyCode::Tab);
    assert_eq!(ctrl(&app).focused_squad(), Some(c));
    app.world_mut().resource_mut::<PlayerControlState>().selected = HashSet::from([a]);
    app.update();
    app.world_mut().resource_mut::<PlayerControlState>().selected = HashSet::from([a, c]);
    app.update();
    assert_eq!(ctrl(&app).focused_squad(), Some(a), "a new group starts at its first squad");
}

/// More squads than there is room for: the strip shows those round the focus.
#[test]
fn a_big_group_shows_the_part_round_the_focus() {
    let mut ctrl = crate::qol_tests::select(&(1..=20).collect::<Vec<_>>());
    assert_eq!(strip_squads(&ctrl, 5), [1, 2, 3, 4, 5]);
    ctrl.subselection_focus = Some(10);
    assert_eq!(strip_squads(&ctrl, 5), [8, 9, 10, 11, 12]);
    ctrl.subselection_focus = Some(20);
    assert_eq!(strip_squads(&ctrl, 5), [16, 17, 18, 19, 20]);
    assert_eq!(strip_squads(&ctrl, 99).len(), MAX_CELLS);
    assert!(strip_squads(&crate::qol_tests::select(&[4]), 5).is_empty());
}

/// Every portrait stands inside the unit card, below the title, in both HUD layouts and at every
/// HUD scale.
#[test]
fn the_strip_stays_on_the_unit_card_at_every_hud_scale() {
    use crate::hud_scale::{HudScale, ui_scale_for};
    let (mut w, ..) = two_of_a_kind();
    let ids: Vec<SquadId> = (0..14).map(|_| w.spawn_squad(0, SquadRole::LineInfantry).unwrap()).collect();
    for compact in [false, true] {
        let mut app = group_app(w.clone(), &ids, compact);
        for scale in HudScale::ALL {
            app.insert_resource(UiScale(ui_scale_for(Vec2::new(1920.0, 1080.0), scale, true)));
            for _ in 0..4 {
                app.update();
            }
            let world = app.world_mut();
            let rect = |n: &ComputedNode, at: &UiGlobalTransform| Rect::from_center_size(at.translation, n.size());
            let mut cards = world.query::<(&crate::hud_layout::HudPart, &ComputedNode, &UiGlobalTransform)>();
            let card = cards
                .iter(world)
                .find(|(part, ..)| **part == crate::hud_layout::HudPart::MainBar)
                .map(|(_, n, at)| rect(n, at))
                .expect("the unit card");
            let title = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<SelectedUnitTitleText>>()
                .single(world)
                .map(|(n, at)| rect(n, at))
                .unwrap();
            let mut cells = world.query::<(&SelectionStripCell, &ComputedNode, &UiGlobalTransform)>();
            let shown: Vec<Rect> =
                cells.iter(world).filter(|(_, n, _)| !n.is_empty()).map(|(_, n, at)| rect(n, at)).collect();
            assert!(shown.len() >= 4, "{scale:?} compact {compact}: {} portraits", shown.len());
            for r in shown {
                assert!(
                    card.contains(r.min) && card.contains(r.max) && r.min.y >= title.max.y - 1.0,
                    "{scale:?} compact {compact}: {r:?} in {card:?}, title {title:?}"
                );
            }
        }
    }
}

/// Issue #172: with Shift a click on a portrait leaves its squad out, and the focus goes to one
/// that is still selected.
#[test]
fn shift_click_on_a_portrait_leaves_its_squad_out() {
    let (mut w, a, b) = two_of_a_kind();
    let c = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut app = group_app(w, &[a, b, c], false);
    app.update();
    key(&mut app, KeyCode::ShiftLeft, ButtonState::Pressed);
    press(&mut app, a);
    assert_eq!(crate::input::sorted_selection(&ctrl(&app).selected), [b, c]);
    assert_eq!(ctrl(&app).focused_squad(), Some(b));
    key(&mut app, KeyCode::ShiftLeft, ButtonState::Released);
    app.update();
    assert_eq!(strip(&mut app), [(b, true), (c, false)]);
}

/// Shift and a click on a squad's card at the edge of the screen: in, out, and no double click.
#[test]
fn shift_click_on_a_squad_card_adds_it_or_takes_it_out() {
    let (w, a, b) = two_of_a_kind();
    let mut app = group_app(w, &[], false);
    let hq = app.world().resource::<SimResource>().world.buildings.iter().find(|b| b.owner == 0).unwrap().id;
    let card = |id| (Button, Node { width: Val::Px(44.0), height: Val::Px(60.0), ..default() }, GuiAction::SelectSquad(id));
    let cards = [a, b].map(|id| app.world_mut().spawn(card(id)).id());
    app.world_mut().resource_mut::<PlayerControlState>().selected_building = Some(hq);
    app.update();
    let click = |app: &mut App, on: Entity| {
        for state in [Interaction::Pressed, Interaction::None] {
            app.world_mut().get_mut::<Interaction>(on).unwrap().set_if_neq(state);
            app.world_mut().run_schedule(Update);
        }
        crate::input::sorted_selection(&ctrl(app).selected)
    };
    key(&mut app, KeyCode::ShiftRight, ButtonState::Pressed);
    assert_eq!(click(&mut app, cards[0]), [a]);
    assert_eq!(ctrl(&app).selected_building, None, "squads and a building are not selected together");
    assert_eq!(click(&mut app, cards[1]), [a, b]);
    assert_eq!(click(&mut app, cards[1]), [a], "the second click takes it out again");
    assert_eq!(click(&mut app, cards[1]), [a, b]);
    assert_eq!(click(&mut app, cards[0]), [b]);
    key(&mut app, KeyCode::ShiftRight, ButtonState::Released);
    assert_eq!(click(&mut app, cards[0]), [a], "without Shift it is the selection");
}
