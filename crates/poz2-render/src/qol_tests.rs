//! The client side of the quality-of-life options: Auto-Reinforce and Auto-Repair controls,
//! the host rule in the lobby, one-click garrison orders, the offline pause, the unit bar
//! and the tooltips.
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowResolution};
use poz2_sim::{MatchRules, OrderKind, SimCommand, SimWorld, SquadId, SquadRole};

use crate::SimResource;
use crate::gui::GuiAction;
use crate::input::PlayerControlState;
use crate::lobby::{
    GameOptions, MatchRuleField, NetMode, OptionsRow, cycle_match_rule, match_rule_value_text,
};
use crate::ui_button::{Button, Interaction};
use crate::qol::*;

pub(crate) fn world() -> SimWorld {
    let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 87);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w
}

pub(crate) fn squad(w: &mut SimWorld, pid: u8, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = (x, z);
    sq.target_pos = None;
    sq.waypoints.clear();
    id
}

pub(crate) fn select(ids: &[SquadId]) -> PlayerControlState {
    let mut ctrl = PlayerControlState::default();
    ctrl.selected.extend(ids.iter().copied());
    ctrl
}

pub(crate) fn sim_resource(world: SimWorld) -> SimResource {
    SimResource {
        world,
        ais: Vec::new(),
        ai1_model_bridge: None,
        paused: false,
        speed_mult: 1.0,
        accumulator: 0.0,
        fog_pov: crate::FogPov::Team0Blue,
        show_gizmos: false,
        use_splat_ground: false,
        active_net: NetMode::Offline,
        local_player_id: 0,
        slot_controllers: Vec::new(),
        pending_net_cmds: Vec::new(),
    }
}

// ---- Options and the host rule ----------------------------------------------------------

#[test]
fn an_older_options_file_gets_the_helpers_on_and_keeps_its_own_choices() {
    let old: GameOptions = serde_json::from_str(r#"{"auto_vault": true, "hud_scale": 1.1}"#).unwrap();
    assert!(old.auto_vault && old.auto_reinforce_default && old.auto_repair_default);
    assert!(old.smart_short_reverse && old.offline_tactical_pause && old.expanded_tooltips);
    assert_eq!(old.unit_bar_position, UnitBarPosition::TopRight);
}

#[test]
fn every_new_option_flips_and_is_saved() {
    let rows = [
        OptionsRow::AutoReinforce,
        OptionsRow::AutoRepair,
        OptionsRow::SmartReverse,
        OptionsRow::OfflineTacticalPause,
        OptionsRow::ExpandedTooltips,
        OptionsRow::UnitBarPosition,
    ];
    let mut o = GameOptions::default();
    for row in rows {
        assert!(OptionsRow::ALL.contains(&row) && row.is_toggle(), "{row:?}");
        let before = o.value_text(row);
        o.toggle(row);
        assert_ne!(o.value_text(row), before, "{row:?}");
    }
    let back: GameOptions = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
    assert_eq!(back, o);
    assert!(!back.auto_reinforce_default);
    assert_eq!(back.unit_bar_position, UnitBarPosition::Bottom);
}

/// Each layout keeps a place of its own for the unit bar, and both offer both.
#[test]
fn playtest_fix_the_unit_bar_moves_in_either_layout() {
    use crate::hud_layout::HudLayout;
    let mut o = GameOptions { hud_layout: HudLayout::Compact, ..Default::default() };
    assert_eq!(o.unit_bar(), UnitBarPosition::Bottom, "between the corners until asked");
    o.toggle(OptionsRow::UnitBarPosition);
    assert_eq!(o.unit_bar(), UnitBarPosition::TopRight);
    assert_eq!(o.value_text(OptionsRow::UnitBarPosition), UnitBarPosition::TopRight.label());
    o.toggle(OptionsRow::UnitBarPosition);
    assert_eq!((o.unit_bar(), o.unit_bar_position), (UnitBarPosition::Bottom, UnitBarPosition::TopRight));
    // The Classic bottom bar stands against the command card, not on the event feed.
    assert_eq!(UnitBarPosition::Bottom.node().justify_content, JustifyContent::FlexEnd);
}

#[test]
fn the_host_rule_is_on_by_default_and_named_when_off() {
    let field = MatchRuleField::QolHelpers;
    assert!(MatchRuleField::ALL.contains(&field));
    let mut rules = MatchRules::default();
    assert_eq!(match_rule_value_text(&rules, field), "On");
    cycle_match_rule(&mut rules, field);
    assert!(!rules.qol_helpers_allowed);
    assert_eq!(match_rule_value_text(&rules, field), "Off");

    let mut lobby = crate::lobby::LobbyState::new(Vec::new(), "maps/test.sgb", true);
    assert!(!lobby.match_rules_summary().contains("Auto-Reinforce"));
    assert!(lobby.cycle_match_rule(field));
    assert!(lobby.match_rules_summary().contains("No Auto-Reinforce / Auto-Repair"));
    assert!(!lobby.active_match_rules().qol_helpers_allowed);
}

#[test]
fn the_players_default_is_sent_once_and_never_against_the_host() {
    let mut w = world();
    let sync = |w: &SimWorld, want, last| helper_sync_command(w, 0, Helper::Reinforce, want, last);
    assert_eq!(sync(&w, false, None), None, "a match starts with the helpers off");
    let on = SimCommand::SetAutoReinforceDefault { enabled: true };
    assert_eq!(sync(&w, true, None), Some(on.clone()));
    w.tick = 100;
    assert_eq!(sync(&w, true, Some((true, 90))), None, "still on its way");
    assert!(sync(&w, true, Some((true, 60))).is_some(), "lost: sent again");
    assert!(sync(&w, true, Some((true, 500))).is_some(), "an older match's answer");
    w.apply_commands(0, &[on]);
    assert_eq!(sync(&w, true, None), None);
    assert_eq!(
        sync(&w, false, None),
        Some(SimCommand::SetAutoReinforceDefault { enabled: false })
    );
    assert_eq!(
        helper_sync_command(&w, 0, Helper::Repair, true, None),
        Some(SimCommand::SetAutoRepairDefault { enabled: true })
    );
    w.rules.qol_helpers_allowed = false;
    assert_eq!(sync(&w, true, None), None);
}

#[test]
fn a_match_picks_the_options_up_at_its_start() {
    let mut app = App::new();
    app.insert_resource(sim_resource(world()))
        .insert_resource(GameOptions { auto_repair_default: false, ..default() })
        .add_systems(Update, sync_helper_defaults);
    app.update();
    let sim = app.world().resource::<SimResource>();
    assert!(sim.world.auto_reinforce_default(0) && !sim.world.auto_reinforce_default(1));
    assert!(!sim.world.auto_repair_default(0));
}

// ---- The Reinforce and Repair tiles -----------------------------------------------------

#[test]
fn a_right_click_on_reinforce_switches_the_selected_squads() {
    let mut w = world();
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
    let b = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 8.0);
    let tank = squad(&mut w, 0, SquadRole::LightTank, -40.0, 20.0);
    let ctrl = select(&[a, b, tank]);
    let click = |w: &SimWorld| helper_right_click(w, 0, &ctrl, Helper::Reinforce);
    let line = |w: &SimWorld| helper_tooltip_line(w, 0, &ctrl, Helper::Reinforce).unwrap();
    let set = |squad_id, enabled| SimCommand::SetAutoReinforce { squad_id, enabled };

    assert!(line(&w).contains("OFF"));
    assert_eq!(click(&w), vec![set(a, true), set(b, true)], "the tank has no use for it");
    w.apply_commands(0, &[set(a, true)]);
    assert_eq!(click(&w), vec![set(b, true)], "a mixed selection turns the rest on");
    w.apply_commands(0, &[set(b, true)]);
    assert!(line(&w).contains("ON"));
    assert_eq!(click(&w), vec![set(a, false), set(b, false)]);
    assert!(helper_right_click(&w, 0, &select(&[tank]), Helper::Reinforce).is_empty());
    assert!(helper_right_click(&w, 1, &ctrl, Helper::Reinforce).is_empty(), "not their squads");
}

#[test]
fn a_queued_model_is_still_taken_back_first() {
    let mut w = world();
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
    w.squads.get_mut(&a).unwrap().reinforce_queue = 1;
    let ctrl = select(&[a]);
    let cancel = vec![SimCommand::CancelReinforce { squad_id: a }];
    assert_eq!(helper_right_click(&w, 0, &ctrl, Helper::Reinforce), cancel);
    // Running by itself it would only queue the model again, so the click turns it off.
    w.apply_commands(0, &[SimCommand::SetAutoReinforce { squad_id: a, enabled: true }]);
    assert_eq!(
        helper_right_click(&w, 0, &ctrl, Helper::Reinforce),
        vec![SimCommand::SetAutoReinforce { squad_id: a, enabled: false }]
    );
    w.rules.qol_helpers_allowed = false;
    assert_eq!(helper_right_click(&w, 0, &ctrl, Helper::Reinforce), cancel, "hand orders stay");
}

#[test]
fn with_the_helpers_forbidden_the_tiles_say_so_and_send_nothing() {
    let mut w = world();
    let eng = squad(&mut w, 0, SquadRole::Pioneer, -40.0, 0.0);
    let ctrl = select(&[eng]);
    assert_eq!(
        helper_right_click(&w, 0, &ctrl, Helper::Repair),
        vec![SimCommand::SetAutoRepair { squad_id: eng, enabled: true }]
    );
    w.rules.qol_helpers_allowed = false;
    for helper in [Helper::Reinforce, Helper::Repair] {
        assert!(helper_right_click(&w, 0, &ctrl, helper).is_empty());
        let line = helper_tooltip_line(&w, 0, &ctrl, helper).unwrap();
        assert!(line.contains("turned off by the host"), "{line}");
    }
}

#[test]
fn tiles_and_roster_cards_wear_a_tag_while_a_helper_is_on() {
    let mut w = world();
    let eng = squad(&mut w, 0, SquadRole::Pioneer, -40.0, 0.0);
    let mut app = App::new();
    app.insert_resource(sim_resource(w))
        .insert_resource(select(&[eng]))
        .add_systems(Update, (spawn_helper_tags, update_helper_tags).chain());
    let tile = app.world_mut().spawn((Button, GuiAction::Reinforce)).id();
    let stop = app.world_mut().spawn((Button, GuiAction::Stop)).id();
    let card = app
        .world_mut()
        .spawn((Button, crate::gui::RosterEntryUi { squad_id: eng }, GuiAction::SelectSquad(eng)))
        .id();
    app.update();
    let shown = |app: &App, on: Entity| -> Option<String> {
        let kids = app.world().get::<Children>(on)?;
        assert_eq!(kids.len(), 1, "one tag, however many frames pass");
        let node = app.world().get::<Node>(kids[0]).unwrap();
        (node.display != Display::None).then(|| app.world().get::<Text>(kids[0]).unwrap().0.clone())
    };
    assert_eq!(shown(&app, tile), None);
    let on = [
        SimCommand::SetAutoReinforceDefault { enabled: true },
        SimCommand::SetAutoRepairDefault { enabled: true },
    ];
    app.world_mut().resource_mut::<SimResource>().world.apply_commands(0, &on);
    app.update();
    assert_eq!(shown(&app, tile).as_deref(), Some("AUTO"));
    assert_eq!(shown(&app, card).as_deref(), Some("AR"));
    assert!(app.world().get::<Children>(stop).is_none());
    app.world_mut().resource_mut::<SimResource>().world.rules.qol_helpers_allowed = false;
    app.update();
    assert_eq!((shown(&app, tile), shown(&app, card)), (None, None));
}

// ---- One-click garrison orders ----------------------------------------------------------

const HOUSE: u32 = 5;

/// A squad of player 0 holding a house at the origin, and the house selected.
fn garrison() -> (SimWorld, SquadId, PlayerControlState) {
    let mut w = world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    w.world_buildings.push(poz2_sim::WorldBuilding {
        id: HOUSE,
        radius: 6.0,
        hp: 1200.0,
        max_hp: 1200.0,
        num_squad_slots: 2,
        occupants: vec![id],
        ..Default::default()
    });
    w.squads.get_mut(&id).unwrap().garrisoned_in = Some(HOUSE);
    (w, id, PlayerControlState { selected_house: Some(HOUSE), ..Default::default() })
}

#[test]
fn an_occupied_house_hands_its_order_to_the_squad_inside() {
    let (mut w, id, mut ctrl) = garrison();
    let foe = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
    w.squads.get_mut(&foe).unwrap().garrisoned_in = Some(HOUSE);
    assert_eq!(selected_garrison(&w, 0, &ctrl), vec![id], "only the player's own squads");
    assert!(take_command_of_garrison(&w, 0, &mut ctrl));
    assert!(ctrl.selected.contains(&id) && ctrl.selected.len() == 1);
    assert_eq!(ctrl.selected_house, None);

    // Nothing to take over: an empty house, or squads already selected.
    w.squads.get_mut(&id).unwrap().garrisoned_in = None;
    w.world_buildings[0].occupants.clear();
    let mut empty = PlayerControlState { selected_house: Some(HOUSE), ..Default::default() };
    assert!(!take_command_of_garrison(&w, 0, &mut empty));
    assert_eq!(empty.selected_house, Some(HOUSE), "the house stays selected");
    let mut busy = select(&[id]);
    assert!(!take_command_of_garrison(&w, 0, &mut busy));
}

/// The whole input system on a 1280x720 window, looking straight down at `(at.0, at.1)`.
pub(crate) fn input_app(world: SimWorld, ctrl: PlayerControlState, at: (f32, f32)) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            close_when_requested: false,
            ..default()
        },
        TransformPlugin,
        crate::engine_helpers::tests::CameraPlugin,
        ImagePlugin::default(),
    ))
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<ButtonInput<MouseButton>>()
    .insert_resource(sim_resource(world))
    .insert_resource(ctrl)
    .insert_resource(crate::keybinds::KeybindConfig::default())
    .add_message::<crate::audio::GameSfx>()
    .add_systems(Update, crate::input::handle_player_rts_input);
    let mut window = Window {
        resolution: WindowResolution::new(1280, 720).with_scale_factor_override(1.0),
        ..default()
    };
    window.set_cursor_position(Some(Vec2::new(640.0, 360.0)));
    app.world_mut().spawn((window, PrimaryWindow));
    let rts = crate::camera::RtsCamera {
        focus: Vec3::new(at.0, 0.0, at.1),
        distance: 40.0,
        yaw: 0.0,
        pitch: 1.2,
        bounds_half_x: 120.0,
        bounds_half_z: 120.0,
        base_elevation: 0.0,
    };
    let place = rts.compute_transform();
    app.world_mut().spawn((
        Camera::default(),
        Projection::Perspective(PerspectiveProjection::default()),
        place,
        rts,
    ));
    // Let the camera learn the window's size.
    app.update();
    app.update();
    app
}

pub(crate) fn step(app: &mut App, ticks: usize) {
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    for _ in 0..ticks {
        sim.world.step();
    }
}

/// A right click at the middle of the window, the pointer sliding `slip` px before it is let go.
fn right_click(app: &mut App, slip: f32) {
    let mid = Vec2::new(640.0, 360.0);
    let point = |app: &mut App, at: Vec2| {
        let mut windows = app.world_mut().query_filtered::<&mut Window, With<PrimaryWindow>>();
        windows.single_mut(app.world_mut()).unwrap().set_cursor_position(Some(at));
    };
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Right);
    app.update();
    point(app, mid + Vec2::X * slip);
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.release(MouseButton::Right);
    app.update();
    point(app, mid);
}

fn squads(app: &App) -> &std::collections::BTreeMap<SquadId, poz2_sim::Squad> {
    &app.world().resource::<SimResource>().world.squads
}

#[test]
fn a_right_click_on_an_enemy_is_an_attack_though_the_hand_slips_or_a_gun_lies_there() {
    for (slip, dropped) in [(0.0, false), (25.0, false), (0.0, true)] {
        let mut w = world();
        let own = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
        let foe = squad(&mut w, 1, SquadRole::LightTank, 14.0, 0.0);
        w.step();
        if dropped {
            w.dropped_weapons.push(poz2_sim::DroppedWeapon {
                id: 1,
                role: SquadRole::MachineGun,
                faction: poz2_sim::Faction::Wehrmacht,
                x: 15.5,
                z: 0.0,
                hp: 120.0,
                max_hp: 120.0,
                yaw: 0.0,
                display_name: "MG42".into(),
                weapon: None,
                retail_squad: String::new(),
            });
        }
        let at = (w.squads[&foe].x, w.squads[&foe].z);
        let mut app = input_app(w, select(&[own]), at);
        right_click(&mut app, slip);
        let sq = &squads(&app)[&own];
        assert_eq!(sq.order, OrderKind::AttackSquad(foe), "slip {slip}, dropped {dropped}");
    }
}

#[test]
fn a_mixed_group_right_clicked_on_a_hurt_tank_sends_the_ones_who_can_to_mend_it() {
    let mut w = world();
    let engineers = squad(&mut w, 0, SquadRole::Pioneer, 0.0, 0.0);
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 5.0);
    let tank = squad(&mut w, 0, SquadRole::LightTank, 14.0, 0.0);
    let hull = w.squads.get_mut(&tank).unwrap();
    hull.current_model_hp *= 0.4;
    let left = hull.current_model_hp;
    hull.model_hps.fill(left);
    let hurt = w.squads[&tank].total_hp();
    let mut app = input_app(w, select(&[engineers, rifles, tank]), (14.0, 0.0));
    right_click(&mut app, 0.0);
    assert_eq!(squads(&app)[&engineers].order, OrderKind::RepairVehicle(tank));
    assert_ne!(squads(&app)[&rifles].order, OrderKind::RepairVehicle(tank));
    step(&mut app, 120);
    assert!(squads(&app)[&tank].total_hp() > hurt, "it is being mended");
}

#[test]
fn a_right_click_with_the_house_selected_sends_the_garrison_out() {
    let (w, id, ctrl) = garrison();
    let mut app = input_app(w, ctrl, (30.0, 10.0));
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Right);
    app.update();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.clear();
    mouse.release(MouseButton::Right);
    app.update();
    step(&mut app, 1);
    assert_eq!(app.world().resource::<SimResource>().world.squads[&id].garrisoned_in, None);
    step(&mut app, 160);
    let sq = &app.world().resource::<SimResource>().world.squads[&id];
    assert!((sq.x - 30.0).hypot(sq.z - 10.0) < 6.0, "it walked to the click: {} {}", sq.x, sq.z);
}

#[test]
fn the_retreat_key_with_the_house_selected_brings_the_garrison_home() {
    let (w, id, ctrl) = garrison();
    let mut app = input_app(w, ctrl, (30.0, 10.0));
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyR);
    app.update();
    let sq = &app.world().resource::<SimResource>().world.squads[&id];
    assert!(sq.retreating);
    assert_eq!(sq.garrisoned_in, None);
}

// ---- Offline tactical pause -------------------------------------------------------------

#[test]
fn only_a_match_without_other_players_takes_orders_while_paused() {
    //                                  rule   option single replay
    assert!(orders_allowed_while_paused(false, true, true, false));
    assert!(!orders_allowed_while_paused(false, false, true, false), "option off");
    assert!(!orders_allowed_while_paused(false, true, false, false), "never with other players");
    assert!(!orders_allowed_while_paused(false, true, true, true), "nor in a replay");
    assert!(orders_allowed_while_paused(true, false, false, false), "the lobby's rule stands");
}

#[test]
fn a_paused_offline_match_takes_orders_and_runs_them_on_resume() {
    let mut w = world();
    let id = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
    let mut sim = sim_resource(w);
    sim.paused = true;
    let mut app = App::new();
    app.insert_resource(ButtonInput::<KeyCode>::default())
        .insert_resource(sim)
        .insert_resource(PlayerControlState::default())
        .insert_resource(GameOptions::default())
        .insert_resource(crate::gui::PauseMenuState::default())
        .insert_resource(crate::keybinds::KeybindConfig::default())
        .insert_resource(crate::gui::OptionsModalState::default())
        .add_message::<crate::audio::GameSfx>()
        .add_message::<bevy::app::AppExit>()
        .add_systems(Update, crate::gui::handle_pause_menu);
    let frozen = |app: &App| app.world().resource::<crate::gui::PauseMenuState>().input_frozen;
    app.update();
    assert!(!frozen(&app));
    app.world_mut().resource_mut::<GameOptions>().offline_tactical_pause = false;
    app.update();
    assert!(frozen(&app));
    app.world_mut().resource_mut::<GameOptions>().offline_tactical_pause = true;
    app.world_mut().resource_mut::<crate::gui::PauseMenuState>().open = true;
    app.update();
    assert!(frozen(&app), "the pause menu itself takes no orders");
    crate::input::set_pause_locks_orders(true);

    let mut sim = app.world_mut().resource_mut::<SimResource>();
    let go = |x| SimCommand::Move { squad_id: id, x, z: 0.0, facing: None };
    sim.issue_local_commands(&[go(-20.0), SimCommand::Queued(Box::new(go(0.0)))]);
    assert_eq!(sim.world.squads[&id].order_queue.len(), 1, "the second order waits its turn");
    assert_eq!(sim.world.squads[&id].x, -40.0, "nobody moves while paused");
    for _ in 0..200 {
        sim.world.step();
    }
    assert!((sim.world.squads[&id].x).abs() < 4.0, "{}", sim.world.squads[&id].x);
}

// ---- Unit bar and tooltips --------------------------------------------------------------

#[test]
fn the_unit_bar_follows_the_option() {
    let mut app = App::new();
    app.insert_resource(GameOptions::default()).add_systems(Update, place_unit_bar);
    let bar = app.world_mut().spawn((UnitBarRoot, UnitBarPosition::TopRight.node())).id();
    app.update();
    let node = |app: &App| app.world().get::<Node>(bar).unwrap().clone();
    assert_eq!((node(&app).top, node(&app).bottom), (Val::Px(20.0), Val::Auto));
    app.world_mut().resource_mut::<GameOptions>().unit_bar_position = UnitBarPosition::Bottom;
    app.update();
    let bottom = node(&app);
    assert_eq!(bottom.top, Val::Auto);
    assert_eq!(bottom.bottom, Val::Px(crate::gui::COMMAND_DECK_TOP_PX + 4.0), "clear of the deck");
    app.world_mut().resource_mut::<GameOptions>().unit_bar_position = UnitBarPosition::TopRight;
    app.update();
    assert_eq!(node(&app), UnitBarPosition::TopRight.node());
}

#[test]
fn large_roster_cards_grow_as_a_whole_and_shrink_back() {
    let mut app = App::new();
    app.insert_resource(GameOptions::default()).add_systems(Update, size_roster_cards);
    let px = |w: f32, h: f32| Node { width: Val::Px(w), height: Val::Px(h), ..default() };
    let count = app.world_mut().spawn((px(10.0, 8.0), TextFont { font_size: FontSize::Px(10.0), ..default() })).id();
    let card = app.world_mut().spawn((GuiAction::SelectSquad(1), px(44.0, 76.0))).add_child(count).id();
    let other = app.world_mut().spawn((GuiAction::Stop, px(57.0, 57.0))).id();
    let widths = |app: &App| {
        let w = |e| match app.world().get::<Node>(e).unwrap().width {
            Val::Px(p) => p.round(),
            v => panic!("{v:?}"),
        };
        (w(card), w(count), w(other), crate::engine_helpers::font_px(app.world().get::<TextFont>(count).unwrap()).round())
    };
    app.update();
    assert_eq!(widths(&app), (44.0, 10.0, 57.0, 10.0));
    app.world_mut().resource_mut::<GameOptions>().large_roster_cards = true;
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(widths(&app), (59.0, 14.0, 57.0, 14.0), "once, not every frame, and no other tile");
    app.world_mut().resource_mut::<GameOptions>().large_roster_cards = false;
    app.update();
    assert_eq!(widths(&app), (44.0, 10.0, 57.0, 10.0));
}

#[test]
fn a_double_click_on_a_card_takes_every_squad_of_its_kind() {
    use crate::gui::handle_command_gui_clicks;
    let mut w = world();
    let line = [(-40.0, 0.0), (60.0, 30.0)].map(|(x, z)| squad(&mut w, 0, SquadRole::LineInfantry, x, z));
    squad(&mut w, 0, SquadRole::MachineGun, -30.0, 0.0);
    squad(&mut w, 1, SquadRole::LineInfantry, -30.0, 9.0);
    let mut app = crate::gui::bunker_card_tests::hud_app(&w, PlayerControlState::default());
    app.add_message::<crate::audio::GameSfx>()
        .init_resource::<Time>()
        .init_resource::<ButtonInput<MouseButton>>()
        .add_systems(Update, handle_command_gui_clicks);
    let card = app.world_mut().spawn((Button, Node::default(), GuiAction::SelectSquad(line[0]))).id();
    let mut taken = Vec::new();
    for _ in 0..2 {
        app.world_mut().entity_mut(card).insert(Interaction::Pressed);
        app.update();
        let mut ids: Vec<_> = app.world().resource::<PlayerControlState>().selected.iter().copied().collect();
        ids.sort_unstable();
        taken.push(ids);
        app.world_mut().entity_mut(card).insert(Interaction::None);
        app.update();
    }
    assert_eq!(taken, [vec![line[0]], line.to_vec()]);
}

#[test]
fn expanded_tooltips_give_numbers_and_compact_ones_none() {
    let mut w = world();
    let tank = squad(&mut w, 0, SquadRole::LightTank, -40.0, 0.0);
    let unit = w.stats.get_for_faction(w.players[0].faction, SquadRole::LightTank).clone();
    let full = stat_block_for(true, &unit);
    for want in ["Arm", "Pen", "Dmg", "DPS per weapon"] {
        assert!(full.contains(want), "{want}: {full}");
    }
    assert!(full.starts_with("\n\n") && !full.ends_with('\n'));
    assert_eq!(stat_block_for(false, &unit), "");
    let sq = &w.squads[&tank];
    let (title, body) = roster_card_tooltip_for(true, &w, sq).unwrap();
    assert!(title.contains(&sq.display_name) && body.contains("Arm"), "{title}: {body}");
    assert_eq!(roster_card_tooltip_for(false, &w, sq), None);
}

#[test]
fn a_repair_order_by_hand_is_untouched() {
    let mut w = world();
    let eng = squad(&mut w, 0, SquadRole::Pioneer, -40.0, 0.0);
    let tank = squad(&mut w, 0, SquadRole::LightTank, -30.0, 0.0);
    w.squads.get_mut(&tank).unwrap().current_model_hp = 50.0;
    w.rules.qol_helpers_allowed = false;
    w.apply_commands(0, &[SimCommand::RepairVehicle { squad_id: eng, target_squad_id: tank }]);
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
}
