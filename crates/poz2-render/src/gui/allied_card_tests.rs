//! A teammate's unit on the unit card: whose it is, and what it has done.

use poz2_net::SlotController;
use poz2_sim::{SimCommand, SquadId, SquadRole};

use super::*;
use crate::minimap::MinimapInteractive;
use crate::observer_hud::tests::four_v_four;
use crate::ui_chrome_tests::{cut_texts, rect_of, spawn_screen, ui_app, with};

/// A 4v4 with a veteran squad of every seat. Seats 0 to 3 are people, the rest computers.
fn veterans(local: u8) -> (SimResource, Vec<SquadId>) {
    let mut sim = four_v_four();
    sim.local_player_id = local;
    for (i, name) in ["Anna", "Boris", "Clara", "Dmitri"].into_iter().enumerate() {
        sim.slot_controllers[i] = SlotController::Human { name: name.into(), connected: true };
    }
    let squads = (0..8u8)
        .map(|pid| {
            sim.world.players[usize::from(pid)].popcap_max = 200;
            let id = sim.world.spawn_squad(pid, SquadRole::LineInfantry).unwrap();
            let sq = sim.world.squads.get_mut(&id).unwrap();
            (sq.infantry_kills, sq.vehicle_kills, sq.building_kills) = (14, 2, 1);
            (sq.vet_level, sq.vet_xp) = (1, sq.vet_xp.max(1.0));
            // Close together, so that each side sees the other's.
            (sq.x, sq.z, sq.target_pos) = (3.0 * f32::from(pid), 0.0, None);
            sq.waypoints.clear();
            id
        })
        .collect();
    sim.world.step();
    (sim, squads)
}

/// The match HUD at `w` by `h` with the systems that fill the unit card.
fn card(w: f32, h: f32, sim: SimResource, ctrl: PlayerControlState) -> App {
    let mut app = ui_app(w, h);
    let mut images = app.world_mut().resource_mut::<Assets<Image>>();
    let minimap = crate::minimap::init_minimap_state(sim.world.map(), None, 256, &mut images);
    app.insert_resource(sim).insert_resource(ctrl).init_resource::<CommanderModalState>().add_systems(
        Update,
        (
            update_resource_and_portrait_hud,
            sync_command_card_context,
            update_selected_vet_xp_bar,
            sync_enemy_inspect_tint.after(update_resource_and_portrait_hud),
        ),
    );
    spawn_screen(&mut app, |commands, icons| {
        crate::spawn_hud(commands, icons);
        crate::minimap::spawn_minimap_and_tacmap(commands, &minimap, None, None);
        spawn_coh2_bottom_and_commander_hud(commands, icons, Faction::Soviet);
    });
    app
}

fn text<T: Component>(app: &mut App) -> String {
    let text = with::<T>(app)[0];
    app.world().get::<Text>(text).unwrap().0.clone()
}

fn inspect(id: SquadId) -> PlayerControlState {
    PlayerControlState { inspected_ally: Some(id), ..default() }
}

/// The kill counter read 0 and its tooltips were empty for every squad but the player's own.
#[test]
fn an_inspected_allied_squad_shows_what_it_has_done() {
    // Seat 2 is seat 0's teammate, seat 3 seat 1's: both sides read it the same way.
    for (local, ally) in [(0u8, 2usize), (1, 3)] {
        let (sim, squads) = veterans(local);
        let progress = sim.world.squad_vet_progress(squads[ally]).expect("line infantry earns veterancy");
        let bar = vet_xp_bar_view(Some(progress)).unwrap();
        let ctrl = inspect(squads[ally]);
        let tip = |action| build_better_info_tooltip(&sim.world, local, &ctrl, action).expect("a tooltip");
        let (title, body) = tip(GuiAction::HoverKillCount);
        assert!(title.contains("17"), "{title}");
        for line in ["Infantry Killed: 14", "Vehicles Destroyed: 2", "Buildings Destroyed: 1"] {
            assert!(body.contains(line), "{line} in {body}");
        }
        let (title, body) = tip(GuiAction::HoverVetStars);
        assert!(title.contains("Veterancy Rank 1/"), "{title}");
        assert_eq!(body, sim.world.squads[&squads[ally]].better_info_vet_line());

        let mut app = card(1920.0, 1080.0, sim, ctrl);
        assert_eq!(text::<PortraitKillCountText>(&mut app), "17");
        assert_eq!(text::<SelectedVetXpBarLabel>(&mut app), bar.label);
        let frame = with::<SelectedVetXpBarFrame>(&mut app)[0];
        assert!(rect_of(app.world(), frame).is_some(), "the experience bar shows");
        let row = with::<PortraitVetKillRow>(&mut app)[0];
        assert!(rect_of(app.world(), row).is_some(), "the stars and the counter show");
    }
}

/// What an enemy squad has done is its owner's to know, also for a stale or forged click.
#[test]
fn an_enemys_kills_stay_hidden() {
    let (sim, squads) = veterans(0);
    for ctrl in [PlayerControlState { inspected_enemy: Some(squads[1]), ..default() }, inspect(squads[1])] {
        for action in [GuiAction::HoverKillCount, GuiAction::HoverVetStars] {
            assert_eq!(build_better_info_tooltip(&sim.world, 0, &ctrl, action), None, "{action:?}");
        }
    }
    let mut app = card(1920.0, 1080.0, sim, PlayerControlState { inspected_enemy: Some(squads[1]), ..default() });
    assert_eq!(text::<PortraitKillCountText>(&mut app), "0");
    let frame = with::<SelectedVetXpBarFrame>(&mut app)[0];
    assert!(rect_of(app.world(), frame).is_none());
    assert_eq!(text::<SelectedFactionHeaderText>(&mut app), ENEMY_INSPECT_HEADER);
}

/// The card names the teammate, over the unit and in its description, in the colour of their
/// army, and says so when somebody else plays it.
#[test]
fn the_card_of_an_allied_squad_names_its_owner() {
    let (mut sim, squads) = veterans(0);
    sim.ais = (0..8).map(|p| poz2_sim::TacticalAiController::new_with_level(p, poz2_sim::AiLevel(17))).collect();
    sim.world.apply_commands(2, &[SimCommand::SetAiTakeover { enabled: true }]);
    sim.world.step();
    let mut app = card(1920.0, 1080.0, sim, inspect(squads[2]));
    let header = |app: &mut App| text::<SelectedFactionHeaderText>(app);
    assert_eq!(header(&mut app), "Clara (AI Copilot)");
    let color = crate::observer_hud::seat_color(app.world().resource::<SimResource>(), 2);
    let entity = with::<SelectedFactionHeaderText>(&mut app)[0];
    assert_eq!(app.world().get::<TextColor>(entity).unwrap().0, color);
    let desc = text::<SelectedUnitDescText>(&mut app);
    assert!(desc.contains("unit of Clara (AI Copilot)"), "{desc}");
    let unit = app.world().resource::<SimResource>().world.squads[&squads[2]].display_name.clone();
    assert_eq!(text::<SelectedUnitTitleText>(&mut app), unit);

    // A computer teammate: its number and how good it is.
    app.insert_resource(inspect(squads[4]));
    app.update();
    app.update();
    assert_eq!(header(&mut app), "CPU 5");
    let desc = text::<SelectedUnitDescText>(&mut app);
    assert!(desc.contains("unit of CPU 5 (AI level 17)"), "{desc}");

    // One's own again.
    let mut own = PlayerControlState::default();
    own.selected.insert(squads[0]);
    app.insert_resource(own);
    app.update();
    app.update();
    assert_eq!(header(&mut app), faction_commander_title(Faction::Soviet));
}

/// The longest names with the longest tag stay on the card, clear of the minimap, on every
/// screen.
#[test]
fn a_long_owners_name_fits_the_card() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let (mut sim, squads) = veterans(0);
        sim.slot_controllers[2] = SlotController::Human { name: "Oberfeldwebel Longname-Player".into(), connected: false };
        sim.world.apply_commands(2, &[SimCommand::SetAiTakeover { enabled: true }]);
        sim.world.step();
        let mut app = card(w, h, sim, inspect(squads[2]));
        let header = with::<SelectedFactionHeaderText>(&mut app)[0];
        assert!(app.world().get::<Text>(header).unwrap().0.ends_with("(Dropped - AI)"));
        let rect = rect_of(app.world(), header).expect("the header");
        for map in with::<MinimapInteractive>(&mut app) {
            if let Some(map) = rect_of(app.world(), map) {
                assert!(rect.intersect(map).is_empty(), "{w}x{h}: {rect:?} on {map:?}");
            }
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

/// A teammate's building names them the same way.
#[test]
fn the_card_of_an_allied_building_names_its_owner() {
    let (sim, _) = veterans(0);
    let hq = sim.world.buildings.iter().find(|b| b.owner == 2).expect("seat 2 has a base").id;
    let mut app = card(1920.0, 1080.0, sim, PlayerControlState { inspected_allied_building: Some(hq), ..default() });
    assert_eq!(text::<SelectedFactionHeaderText>(&mut app), "Clara");
    let all = [text::<SelectedUnitTitleText>(&mut app), text::<SelectedUnitDescText>(&mut app)].join("\n");
    assert!(all.contains("Clara"), "{all}");
    for old in ["Player ", "ALLY", "Allied "] {
        assert!(!all.contains(old), "{all}");
    }
}
