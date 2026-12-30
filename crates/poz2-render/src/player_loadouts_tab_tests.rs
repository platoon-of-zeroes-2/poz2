//! The Players tab: what it says, what it cannot say, and how it fits.

use poz2_sim::{Faction, SimCommand};

use super::*;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, rect_of, spawn_screen, ui_app};
use crate::observer_hud::tests::{four_v_four, press};

#[test]
fn a_card_shows_the_equipped_loadout_and_the_pick() {
    let mut sim = four_v_four();
    let cards = loadout_cards(&sim, None, ViewerMode::Spectator);
    assert_eq!(cards.each_ref().map(Vec::len), [4, 4]);
    // Seat 1, the enemy's first player, brings the Wehrmacht's three.
    let enemy = &cards[1][0];
    let ids = Faction::Wehrmacht.default_retail_commanders();
    let names = ids.map(|id| RetailCommander::by_server_id(id).unwrap().name);
    assert_eq!(enemy.commanders.map(|c| c.unwrap().name), names);
    assert_eq!((enemy.active, enemy.commander_line().as_str()), (None, "Commander not picked yet"));
    assert!((0..3).all(|slot| !enemy.is_active(slot)));
    assert_eq!(enemy.bulletins, [None; 3]);

    sim.world.apply_commands(1, &[SimCommand::SelectRetailCommander { server_id: ids[2] }]);
    let enemy = loadout_cards(&sim, None, ViewerMode::Spectator)[1][0].clone();
    assert_eq!([0, 1, 2].map(|slot| enemy.is_active(slot)), [false, false, true]);
    assert_eq!(enemy.commander_line(), format!("Commander: {}", names[2]));
}

/// In a live match an enemy's card has the three they brought and not a word about which one
/// they picked, or whether they did; an ally's says so.
#[test]
fn an_enemys_pick_of_commander_stays_secret_in_a_live_match() {
    let mut sim = four_v_four();
    let before = loadout_cards(&sim, None, ViewerMode::Player)[1].clone();
    for pid in 0..8u8 {
        let pick = sim.world.players[usize::from(pid)].faction.default_retail_commanders()[1];
        sim.world.apply_commands(pid, &[SimCommand::SelectRetailCommander { server_id: pick }]);
    }
    let cards = loadout_cards(&sim, None, ViewerMode::Player);
    assert_eq!(cards[1], before, "nothing about an enemy changed");
    for enemy in &cards[1] {
        assert_eq!((enemy.active, enemy.commander_line().as_str()), (None, ""));
        assert!(enemy.commanders.iter().all(Option::is_some), "what they brought is no secret");
        assert!((0..3).all(|slot| !enemy.is_active(slot)));
    }
    for ally in &cards[0] {
        assert!(ally.is_active(1) && ally.commander_line().starts_with("Commander: "));
    }
    for mode in [ViewerMode::Replay, ViewerMode::Spectator] {
        assert!(loadout_cards(&sim, None, mode).iter().flatten().all(|card| card.is_active(1)));
    }
}

#[test]
fn bulletins_carry_their_name_and_effect() {
    let mut sim = four_v_four();
    let picks: Vec<_> =
        poz2_sim::protocol::RETAIL_BULLETINS.iter().filter(|b| b.factions.contains(&Faction::Soviet)).take(2).collect();
    sim.world.players[0].retail_bulletins = [Some(picks[0].server_id), None, Some(picks[1].server_id)];
    let card = loadout_cards(&sim, None, ViewerMode::Player)[0][0].clone();
    let shown = card.bulletins.map(|b| b.map(|b| (b.name, b.effect)));
    assert_eq!(shown, [Some((picks[0].name, picks[0].effect)), None, Some((picks[1].name, picks[1].effect))]);
    let cards = [vec![card], Vec::new()];
    let text = |i| card_text(&cards, CardText::Bulletin(0, 0, i), ViewerMode::Player, None).0;
    assert_eq!(text(1), "No bulletin");
    assert_eq!(text(0), clip_chars(picks[0].name, 26));
}

fn loadouts_app(w: f32, h: f32, sim: SimResource) -> App {
    let mut app = ui_app(w, h);
    app.init_resource::<PlayerControlState>().init_resource::<ObserverHud>().init_resource::<ReplayNames>();
    app.init_resource::<LoadoutsTab>();
    app.insert_resource(sim);
    app.add_systems(Update, (control_loadouts_tab, paint_loadouts_tab).chain());
    spawn_screen(&mut app, |commands, _| {
        commands.queue(|world: &mut World| world.run_system_cached(spawn_loadouts_tab).unwrap());
    });
    app
}

/// In an online match each known player has a badge and a name to click; the viewer's team is
/// on the left of the bar.
#[test]
fn known_players_get_a_badge_and_a_link_to_their_card() {
    use crate::player_cards::sync_odds_bars;
    let mut sim = four_v_four();
    sim.slot_controllers =
        (0..8).map(|i| SlotController::Human { name: format!("P{i}"), connected: true }).collect();
    sim.slot_controllers[7] = SlotController::TacticalAi;
    sim.local_player_id = 1;
    let mut cards = PlayerCardRegistry::default();
    for (i, player) in sim.world.players.iter().enumerate().take(7) {
        let elo = if player.team == 0 { 1700.0 } else { 1500.0 };
        let card = PlayerCardView { mode_elo: elo, rank: 20, ..PlayerCardView::new(format!("P{i}"), "soviet", player.team) };
        cards.set_card(i as u8 + 1, PlayerCardView { party_tag: Some(1), verified: true, country_code: Some("US".into()), ..card });
    }
    let mut app = loadouts_app(1280.0, 720.0, sim);
    app.insert_resource(cards).add_systems(Update, sync_odds_bars.after(paint_loadouts_tab));
    press_key(&mut app);
    let texts = all_texts(&mut app);
    assert_eq!(texts.iter().filter(|t| t.starts_with("[P1] R20")).count(), 7, "{texts:?}");
    assert!(texts.iter().any(|t| t.starts_with("Average ELO 1500  |  24%")), "{texts:?}");
    let mut links = app.world_mut().query::<&PlayerNameLink>();
    let mut links: Vec<String> = links.iter(app.world()).map(|l| l.0.clone()).filter(|l| !l.is_empty()).collect();
    links.sort();
    assert_eq!(links, (0..7).map(|i| format!("P{i}")).collect::<Vec<_>>());
    assert_eq!(cut_texts(&mut app), Vec::<String>::new());
    assert_eq!(flat_boxes(&mut app), Vec::<String>::new());
}

fn press_key(app: &mut App) {
    press(app, &[LOADOUTS_KEY]);
    for _ in 0..4 {
        app.update();
    }
}

fn all_texts(app: &mut App) -> Vec<String> {
    app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect()
}

/// Nothing an enemy does in secret changes a single word of the tab in a live match.
#[test]
fn a_live_match_leaks_no_bank_army_or_production() {
    let mut app = loadouts_app(1920.0, 1080.0, four_v_four());
    press_key(&mut app);
    let before = all_texts(&mut app);
    assert!(before.iter().any(|t| t == "ENEMY TEAM") && before.iter().any(|t| t == "YOUR TEAM"));
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    sim.fog_pov = crate::FogPov::ObserverAll;
    let enemy = &mut sim.world.players[1];
    (enemy.resources.manpower, enemy.resources.munitions, enemy.resources.fuel) = (7_771.0, 7_772.0, 7_773.0);
    (enemy.popcap_used, enemy.command_points) = (77, 9);
    enemy.active_retail_commander = Some(enemy.faction.default_retail_commanders()[0]);
    enemy.faction_tech_research.insert(poz2_sim::FactionTech::BattlePhase1, 9.0);
    sim.world.squads.retain(|_, s| s.owner != 1);
    app.update();
    assert_eq!(all_texts(&mut app), before);
}

#[test]
fn the_tab_fits_and_highlights_the_pick_at_every_size() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
        let mut sim = four_v_four();
        for pid in 0..8u8 {
            let player = &mut sim.world.players[usize::from(pid)];
            // The wordiest bulletins there are.
            let mut rows: Vec<_> =
                poz2_sim::protocol::RETAIL_BULLETINS.iter().filter(|b| b.factions.contains(&player.faction)).collect();
            rows.sort_by_key(|b| std::cmp::Reverse(b.name.len() + b.effect.len()));
            player.retail_bulletins = [0, 1, 2].map(|i| Some(rows[i].server_id));
            let pick = player.faction.default_retail_commanders()[0];
            sim.world.apply_commands(pid, &[SimCommand::SelectRetailCommander { server_id: pick }]);
        }
        let mut app = loadouts_app(w, h, sim);
        press_key(&mut app);
        let what = format!("{w}x{h}");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
        assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{what}");
        let k = app.world().resource::<UiScale>().0;
        let window = app.world_mut().query_filtered::<Entity, With<LoadoutsWindow>>().single(app.world()).unwrap();
        let window = rect_of(app.world(), window).expect("open");
        assert!(window.min.x >= 0.0 && window.min.y >= 0.0, "{what}: {window:?}");
        assert!(window.max.x <= w / k && window.max.y <= h / k, "{what}: {window:?}");
        let mut cells = app.world_mut().query::<(&CommanderCell, &BackgroundColor)>();
        let lit = cells.iter(app.world()).filter(|(_, fill)| fill.0 == ACTIVE_BG).count();
        assert_eq!(lit, 4, "{what}: one pick a player of the own team");
    }
}

/// The AI Copilot and a lost connection are told apart under the name, for a teammate and for an
/// enemy, and there is no empty line under anybody else's.
#[test]
fn a_card_says_who_plays_for_its_player() {
    for (w, h) in [(1280.0, 720.0), (3840.0, 2160.0)] {
        let mut sim = four_v_four();
        for (i, connected) in [(1, true), (2, false), (3, false), (4, true)] {
            sim.slot_controllers[i] = SlotController::Human { name: format!("Oberfeldwebel Longname {i}"), connected };
        }
        for pid in [1, 2, 3, 4, 5] {
            sim.world.apply_commands(pid, &[SimCommand::SetAiTakeover { enabled: true }]);
        }
        let mut app = loadouts_app(w, h, sim);
        press_key(&mut app);
        let mut tags = app.world_mut().query::<(Entity, &PilotTag, &Text, &TextColor)>();
        let tags: Vec<_> = tags.iter(app.world()).map(|(e, at, t, c)| (e, at.0, at.1, t.0.clone(), c.0)).collect();
        let mut shown: Vec<_> = tags.into_iter().filter(|t| rect_of(app.world(), t.0).is_some()).collect();
        shown.sort_by_key(|t| (t.1, t.2));
        let (copilot, dropped) = (SeatPilot::Copilot, SeatPilot::DroppedAi);
        // Seats 2 and 4 are the second and third card on the left, 1 and 3 the first two on the right.
        let want = [(0, 1, dropped), (0, 2, copilot), (1, 0, copilot), (1, 1, dropped)];
        let got: Vec<_> = shown.iter().map(|t| (t.1, t.2, t.3.as_str(), t.4)).collect();
        assert_eq!(got, want.map(|(side, slot, pilot)| (side, slot, pilot.tag(), pilot.color())), "{w}x{h}");
        assert_ne!(copilot.color(), dropped.color());
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

#[test]
fn the_key_opens_and_closes_it_in_any_match() {
    let mut app = loadouts_app(1920.0, 1080.0, four_v_four());
    press_key(&mut app);
    assert!(app.world().resource::<LoadoutsTab>().open);
    press_key(&mut app);
    assert!(!app.world().resource::<LoadoutsTab>().open);
    press_key(&mut app);
    app.insert_resource(PauseMenuState { open: true, ..default() });
    app.update();
    assert!(!app.world().resource::<LoadoutsTab>().open, "the pause menu takes over");
}
